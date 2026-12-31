//! A scan kept on disk, to be opened again or resumed later.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use recovery_core::{Content, Depth, Format, FoundFile, Gap, Origin, ReadAt, fingerprint};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::disk_map::DiskMap;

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
    pub size: u64,
    /// Tells whether the drive is still the one that was scanned.
    pub fingerprint: String,
    pub depth: Depth,
    /// Where the search of free space stopped, once it has begun.
    pub position: Option<u64>,
    pub is_finished: bool,
    pub map: DiskMap,
    pub gaps: Vec<Gap>,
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

impl Subject {
    /// The drive where nothing may be written.
    pub fn drive(&self) -> Option<char> {
        match self.target {
            Target::Drive { letter } | Target::Snapshot { letter, .. } => Some(letter),
            Target::Image { .. } => None,
        }
    }
}

impl Case {
    pub fn new(subject: Subject, source: &dyn ReadAt, depth: Depth) -> io::Result<Self> {
        Ok(Self {
            version: VERSION,
            subject,
            size: source.size(),
            fingerprint: fingerprint(source)?,
            depth,
            position: None,
            is_finished: false,
            map: DiskMap::new(source.size()),
            gaps: Vec::new(),
            files: Vec::new(),
        })
    }

    pub fn is_resumable(&self) -> bool {
        !self.is_finished && self.position.is_some()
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
        let partial = path.with_extension("partial");
        let mut output = BufWriter::new(File::create(&partial)?);
        serde_json::to_writer(&mut output, self)?;
        output.flush()?;
        drop(output);
        fs::rename(partial, path)
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let case: Self = serde_json::from_reader(BufReader::new(File::open(path)?))?;
        if case.version != VERSION {
            let message = "this scan was saved by another version of Recovery";
            return Err(io::Error::new(ErrorKind::InvalidData, message));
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
}
