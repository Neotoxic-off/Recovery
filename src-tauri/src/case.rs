//! A scan kept on disk, to be opened again or resumed later.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use recovery_core::{
    Content, Depth, Format, FoundFile, Gap, Origin, ReadAt, create_unique, fingerprint,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::disk_map::DiskMap;
use crate::location::{is_local, is_same_share};

const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Target {
    Drive {
        letter: char,
    },
    /// A shadow copy Windows made of a drive.
    Snapshot {
        letter: char,
        number: u32,
    },
    Image {
        path: PathBuf,
    },
}

/// What is scanned, and how the interface names it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subject {
    pub target: Target,
    pub name: String,
    pub details: String,
}

#[derive(Serialize, Deserialize)]
pub struct Case {
    version: u32,
    pub subject: Subject,
    /// The connected drive the image was made from, if any.
    pub image_of: Option<char>,
    pub size: u64,
    /// Tells whether the drive is still the one that was scanned.
    pub fingerprint: String,
    pub depth: Depth,
    /// Where the search of free space stopped, once it has begun.
    pub position: Option<u64>,
    pub is_finished: bool,
    pub map: DiskMap,
    pub gaps: Vec<Gap>,
    /// Deleted photos and videos left out: Windows compressed or encrypted them.
    #[serde(default)]
    pub skipped: u64,
    #[serde(serialize_with = "save_files", deserialize_with = "load_files")]
    pub files: Vec<FoundFile>,
}

/// A file with its place on the disk, which the interface never needs.
#[derive(Serialize)]
struct SavedFile<'a> {
    #[serde(flatten)]
    file: &'a FoundFile,
    content: &'a Content,
}

#[derive(Deserialize)]
struct LoadedFile {
    #[serde(flatten)]
    file: FoundFile,
    content: Content,
}

impl Case {
    pub fn new(subject: Subject, source: &dyn ReadAt, depth: Depth) -> io::Result<Self> {
        Ok(Self {
            version: VERSION,
            subject,
            image_of: None,
            size: source.size(),
            fingerprint: fingerprint(source)?,
            depth,
            position: None,
            is_finished: false,
            map: DiskMap::new(source.size()),
            gaps: Vec::new(),
            skipped: 0,
            files: Vec::new(),
        })
    }

    /// The drive where nothing may be written: its deleted files would be lost.
    pub fn drive(&self) -> Option<char> {
        match self.subject.target {
            Target::Drive { letter } | Target::Snapshot { letter, .. } => Some(letter),
            Target::Image { .. } => self.image_of,
        }
    }

    pub fn is_resumable(&self) -> bool {
        !self.is_finished && self.position.is_some()
    }

    /// Whether losing the scan would cost hours. A quick scan or a comparison is
    /// soon done again, and must not replace the save of a long one.
    pub fn is_worth_keeping(&self) -> bool {
        let is_comparison = matches!(self.subject.target, Target::Snapshot { .. });
        let is_deep = self.depth == Depth::Deep && !is_comparison;
        self.position.is_some() || (self.is_finished && is_deep)
    }

    /// Whether this scan, read from `path`, names an image on a network it does not
    /// come from: Windows would send the credentials of the user there.
    pub fn names_remote_image(&self, path: &Path) -> bool {
        let Target::Image { path: image } = &self.subject.target else { return false };
        !is_local(image) && !is_same_share(image, path)
    }

    /// Drops files the resumed search will find again.
    pub fn rewind(&mut self) {
        let position = self.position;
        self.files.retain(|file| {
            file.origin == Origin::Filesystem || file.content.first_offset() < position
        });
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        // A crash while writing must not cost the previous save.
        let folder = path.parent().unwrap_or(Path::new(""));
        let (output, partial) = create_unique(folder, "scan.recovery.partial")?;
        let saved = self.write(output).and_then(|()| fs::rename(&partial, path));
        if saved.is_err() {
            fs::remove_file(partial)?;
        }
        saved
    }

    fn write(&self, output: File) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer(&mut output, self)?;
        output.flush()
    }

    /// Deletes the scan saved at `path`, and what a crash left while saving it.
    pub fn forget(path: &Path) -> io::Result<()> {
        for entry in path.parent().map(fs::read_dir).transpose()?.into_iter().flatten() {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("scan.recovery") && name.ends_with(".partial") {
                fs::remove_file(entry.path())?;
            }
        }
        match fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let case: Self = serde_json::from_reader(BufReader::new(File::open(path)?))?;
        if case.version != VERSION {
            let message = "this scan was saved by another version of Recovery";
            return Err(io::Error::new(ErrorKind::InvalidData, message));
        }
        if !case.map.fits(case.size) {
            return Err(io::Error::new(ErrorKind::InvalidData, "this saved scan is damaged"));
        }
        Ok(case)
    }

    pub fn matches(&self, source: &dyn ReadAt) -> io::Result<bool> {
        Ok(source.size() == self.size && fingerprint(source)? == self.fingerprint)
    }
}

fn save_files<S: Serializer>(files: &[FoundFile], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(files.iter().map(|file| SavedFile { file, content: &file.content }))
}

fn load_files<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<FoundFile>, D::Error> {
    let files = Vec::<LoadedFile>::deserialize(deserializer)?;
    Ok(files
        .into_iter()
        .map(|LoadedFile { mut file, content }| {
            file.content = content;
            file.mime = Format::from_name(&file.name).map_or("", |format| format.mime);
            file
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use recovery_core::{Condition, Extent, Flaw, Kind, Metadata, Source, Verdict};

    fn file(origin: Origin, offset: u64) -> FoundFile {
        FoundFile {
            name: "été.jpg".to_owned(),
            folder: "Photos".to_owned(),
            kind: Kind::Image,
            size: 100,
            modified: Some(-5),
            modified_is_local: false,
            metadata: Metadata { place: Some([48.5, -2.25]), ..Metadata::default() },
            condition: Condition::Partial,
            flaw: Some(Flaw::Incomplete),
            verdict: Some(Verdict::Damaged { intact_percent: Some(38) }),
            origin,
            mime: "image/jpeg",
            content: Content::Extents(vec![Extent { offset: Some(offset), length: 100 }]),
        }
    }

    fn case(source: &Source) -> io::Result<Case> {
        let target = Target::Drive { letter: 'E' };
        let subject = Subject { target, name: "Card".to_owned(), details: String::new() };
        let mut case = Case::new(subject, source, Depth::Deep)?;
        case.files = vec![file(Origin::Filesystem, 900), file(Origin::Signature, 500)];
        case.position = Some(500);
        Ok(case)
    }

    #[test]
    fn a_loaded_case_is_the_one_saved() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let image = folder.path().join("disk.img");
        fs::write(&image, [7; 2000])?;
        let source = Source::open_image(&image)?;
        let path = folder.path().join("scan.recovery");
        case(&source)?.save(&path)?;

        let loaded = Case::load(&path)?;

        assert_eq!(format!("{:?}", loaded.files), format!("{:?}", case(&source)?.files));
        assert_eq!(loaded.map.states(), case(&source)?.map.states());
        assert!(loaded.is_resumable() && loaded.matches(&source)?);
        fs::write(&image, [8; 2000])?;
        assert!(!loaded.matches(&Source::open_image(&image)?)?);
        Ok(())
    }

    #[test]
    fn rewind_keeps_listed_files_and_drops_what_will_be_found_again() -> io::Result<()> {
        let image = tempfile::NamedTempFile::new()?;
        let mut case = case(&Source::open_image(image.path())?)?;
        case.rewind();
        let origins: Vec<Origin> = case.files.iter().map(|file| file.origin).collect();
        assert_eq!(origins, [Origin::Filesystem]);
        Ok(())
    }

    #[test]
    fn damaged_saves_are_refused() -> io::Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        fs::write(file.path(), "{\"version\":1")?;
        assert!(Case::load(file.path()).is_err());
        Ok(())
    }

    #[test]
    fn a_disk_map_that_does_not_fit_is_refused() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let image = folder.path().join("disk.img");
        fs::write(&image, [7; 2])?;
        let path = folder.path().join("scan.recovery");
        case(&Source::open_image(&image)?)?.save(&path)?;
        assert!(Case::load(&path).is_ok());
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        for (field, value) in [("cell_length", 0.into()), ("cells", serde_json::json!([]))] {
            let mut damaged = saved.clone();
            damaged["map"][field] = value;
            fs::write(&path, damaged.to_string())?;
            assert!(Case::load(&path).is_err_and(|error| error.kind() == ErrorKind::InvalidData));
        }
        Ok(())
    }

    #[test]
    fn a_save_without_the_newer_fields_still_loads() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("scan.recovery");
        let image = tempfile::NamedTempFile::new()?;
        let mut case = case(&Source::open_image(image.path())?)?;
        case.subject.target = Target::Image { path: image.path().into() };
        case.image_of = Some('E');
        case.skipped = 3;
        case.save(&path)?;
        let loaded = Case::load(&path)?;
        assert_eq!((loaded.drive(), loaded.skipped), (Some('E'), 3));

        let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        if let Some(fields) = saved.as_object_mut() {
            fields.retain(|name, _| name != "image_of" && name != "skipped");
        }
        fs::write(&path, saved.to_string())?;

        let loaded = Case::load(&path)?;
        assert_eq!((loaded.drive(), loaded.skipped), (None, 0));
        Ok(())
    }

    #[test]
    fn saving_leaves_the_other_files_of_the_folder_alone() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let own_files = ["scan.partial", "scan.recovery.partial"];
        for name in own_files {
            fs::write(folder.path().join(name), "mine")?;
        }
        let case = case(&Source::open_image(&folder.path().join("scan.partial"))?)?;

        case.save(&folder.path().join("scan.recovery"))?;
        assert!(case.save(&folder.path().join("missing/scan.recovery")).is_err());
        fs::create_dir(folder.path().join("taken"))?;
        assert!(case.save(&folder.path().join("taken")).is_err());

        for name in own_files {
            assert_eq!(fs::read(folder.path().join(name))?, b"mine");
        }
        assert_eq!(fs::read_dir(folder.path())?.count(), 4);
        Ok(())
    }

    #[test]
    fn only_long_scans_are_worth_keeping() -> io::Result<()> {
        let image = tempfile::NamedTempFile::new()?;
        let mut case = case(&Source::open_image(image.path())?)?;
        let snapshot = Target::Snapshot { letter: 'E', number: 1 };
        let drive = Target::Drive { letter: 'E' };
        let cases = [
            (&drive, Depth::Deep, Some(0), false, true),
            (&drive, Depth::Quick, Some(0), false, true),
            (&drive, Depth::Deep, None, true, true),
            (&drive, Depth::Deep, None, false, false),
            (&drive, Depth::Quick, None, true, false),
            (&snapshot, Depth::Deep, None, true, false),
        ];
        for (target, depth, position, is_finished, expected) in cases {
            case.subject.target = target.clone();
            (case.depth, case.position, case.is_finished) = (depth, position, is_finished);
            assert_eq!(case.is_worth_keeping(), expected, "{target:?} {depth:?} {position:?}");
        }
        Ok(())
    }

    #[test]
    fn an_image_on_another_network_share_is_remote() -> io::Result<()> {
        let image = tempfile::NamedTempFile::new()?;
        let mut case = case(&Source::open_image(image.path())?)?;
        let saved = Path::new(r"\\nas\scans\scan.recovery");
        assert!(!case.names_remote_image(saved));
        for (path, expected) in [
            (r"C:\disk.img", false),
            (r"\\NAS\scans\disk.img", false),
            (r"\\evil\scans\disk.img", true),
            (r"\??\UNC\evil\scans\disk.img", true),
        ] {
            case.subject.target = Target::Image { path: path.into() };
            assert_eq!(case.names_remote_image(saved), expected, "{path}");
        }
        Ok(())
    }

    #[test]
    fn forget_deletes_the_save_and_accepts_that_there_is_none() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("last-scan.recovery");
        fs::write(&path, "scan")?;
        Case::forget(&path)?;
        assert!(!path.exists());
        Case::forget(&path)
    }
}
