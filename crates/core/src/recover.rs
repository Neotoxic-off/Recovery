use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::bytes::index;
use crate::content::{Content, ContentReader};
use crate::formats::{Family, Format, HEAD_LENGTH, Kind, Metadata, Verdict, preview, repair};
use crate::scan::{Condition, FoundFile};
use crate::source::{ReadAt, Source, is_device_lost};

const COPY_LENGTH: u64 = 1024 * 1024;
const MAX_NAME_LENGTH: usize = 200;
const RESERVED_NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
const REPORT_NAME: &str = "recovery-report.csv";

/// How a recovered file relates to what is on the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CopyKind {
    /// The bytes of the source, unchanged.
    Original,
    /// The small picture a damaged photo had inside.
    Preview,
    /// The pictures of a cut video, with an index made for them.
    Rebuilt,
}

#[derive(Clone, Debug)]
pub struct RecoveredFile {
    pub copy: CopyKind,
    pub file: FoundFile,
    pub path: PathBuf,
    /// Lowercase hexadecimal digest of the content written.
    pub sha256: String,
    /// Places the disk could not read: the copy, and its digest, have zeros there.
    pub unreadable: Vec<Range<u64>>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub recovered: Vec<RecoveredFile>,
    pub failures: Vec<Failure>,
    /// Why the remaining files were not tried: cancellation, a full
    /// disk, or a lost source or destination.
    pub interruption: Option<io::Error>,
}

/// Copies `files` under `destination`, keeping their folders. Never overwrites:
/// a name already taken gets a number. `progress` receives the bytes copied.
pub fn recover(
    input: &dyn ReadAt,
    files: &[FoundFile],
    destination: &Path,
    progress: &mut dyn FnMut(u64),
) -> Report {
    let mut report = Report::default();
    for file in files {
        match recover_file(input, file, destination, progress) {
            Ok(recovered) => {
                let is_damaged_photo =
                    file.kind == Kind::Image && recovered.file.condition == Condition::Partial;
                report.recovered.push(recovered);
                if !is_damaged_photo {
                    continue;
                }
                match extract_preview(input, file, destination) {
                    Ok(preview) => report.recovered.extend(preview),
                    Err(error) => report.failures.push(Failure {
                        name: format!("Preview of {}", file.name),
                        reason: error.to_string(),
                    }),
                }
            }
            // Without its folder, no destination: every other file would fail as well.
            Err(error) if stops_everything(&error) || !destination.is_dir() => {
                report.interruption = Some(error);
                break;
            }
            Err(error) => {
                let failure = Failure { name: file.name.clone(), reason: error.to_string() };
                report.failures.push(failure);
            }
        }
    }
    report
}

/// Writes the report next to the recovered files and returns its path.
///
/// # Errors
/// Fails when the destination cannot be written.
pub fn save_report(destination: &Path, text: &str) -> io::Result<PathBuf> {
    let (mut output, path) = create_unique(destination, REPORT_NAME)?;
    output.write_all(text.as_bytes())?;
    Ok(path)
}

fn stops_everything(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::StorageFull) || is_device_lost(error)
}

/// The error to report after a failed copy, whose file is removed.
fn discard(path: &Path, cause: io::Error) -> io::Error {
    match fs::remove_file(path) {
        // A lost destination fails here too, which must not hide why the copy failed.
        Err(removal) if !stops_everything(&cause) => removal,
        _ => cause,
    }
}

/// Places the disk could not read among the bytes `wanted` of `content`.
fn unreadable_places(input: &dyn ReadAt, content: &Content, wanted: Range<u64>) -> Vec<Range<u64>> {
    content.places_of(wanted).iter().flat_map(|place| input.unreadable_in(place)).collect()
}

fn recover_file(
    input: &dyn ReadAt,
    file: &FoundFile,
    destination: &Path,
    progress: &mut dyn FnMut(u64),
) -> io::Result<RecoveredFile> {
    let (output, path) = create_copy(destination, file, &file.name)?;
    let copied = copy(input, file, &output, progress);
    drop(output);
    match copied {
        Ok(sha256) => {
            let unreadable = unreadable_places(input, &file.content, 0..file.size);
            let mut file = file.clone();
            // The copy is read, not the source: a failing disk is spared.
            file.set_verdict(verify(&Source::open_image(&path)?, &file)?);
            Ok(RecoveredFile { copy: CopyKind::Original, file, path, sha256, unreadable })
        }
        Err(error) => Err(discard(&path, error)),
    }
}

fn create_copy(destination: &Path, file: &FoundFile, name: &str) -> io::Result<(File, PathBuf)> {
    let mut folder = destination.to_path_buf();
    fs::create_dir_all(&folder)?;
    for part in file.folder.split('\\').filter(|part| !part.is_empty()) {
        folder.push(safe_name(part));
        enter(&folder)?;
    }
    create_unique(&folder, &safe_name(name))
}

/// Creates `folder` if needed. A link already there could lead back to the scanned drive.
fn enter(folder: &Path) -> io::Result<()> {
    match fs::create_dir(folder) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    if fs::symlink_metadata(folder)?.is_symlink() {
        let message = format!("{} is a link to another folder", folder.display());
        return Err(io::Error::other(message));
    }
    Ok(())
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn extract_preview(
    input: &dyn ReadAt,
    file: &FoundFile,
    destination: &Path,
) -> io::Result<Option<RecoveredFile>> {
    let photo = ContentReader::new(input, &file.content, file.size);
    let Some(place) = preview::find(&photo)? else { return Ok(None) };
    let mut bytes = vec![0; index(place.end - place.start)];
    photo.read_at(place.start, &mut bytes)?;
    let name = format!("{} (preview).jpg", stem(&file.name));
    let (mut output, path) = create_copy(destination, file, &name)?;
    output.write_all(&bytes)?;
    let preview = derived(CopyKind::Preview, file, path)?;
    Ok(Some(RecoveredFile {
        unreadable: unreadable_places(input, &file.content, place),
        ..preview
    }))
}

/// Rebuilds the video `file`, whose recording was cut, on the model of
/// `reference`, a healthy video of the same camera. `progress` receives the
/// position reached.
///
/// # Errors
/// Fails with `InvalidData` when nothing can be rebuilt, and when reading or
/// writing fails; nothing is left behind.
pub fn repair_video(
    input: &dyn ReadAt,
    file: &FoundFile,
    reference: &dyn ReadAt,
    destination: &Path,
    progress: &mut dyn FnMut(u64),
) -> io::Result<RecoveredFile> {
    let broken = ContentReader::new(input, &file.content, file.size);
    let extension = file.name.rsplit_once('.').map_or("mp4", |(_, extension)| extension);
    let name = format!("{} (rebuilt).{extension}", stem(&file.name));
    let (mut output, path) = create_copy(destination, file, &name)?;
    let rebuilt = repair::rebuild(&broken, reference, &mut output, progress);
    drop(output);
    match rebuilt {
        Ok(()) => {
            let unreadable = unreadable_places(input, &file.content, 0..file.size);
            Ok(RecoveredFile { unreadable, ..derived(CopyKind::Rebuilt, file, path)? })
        }
        Err(error) => {
            fs::remove_file(&path)?;
            Err(error)
        }
    }
}

/// Describes the file at `path`, made from a part of `original`.
fn derived(copy: CopyKind, original: &FoundFile, path: PathBuf) -> io::Result<RecoveredFile> {
    let content = Source::open_image(&path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut file = FoundFile {
        mime: Format::from_name(&name).map_or(original.mime, |format| format.mime),
        name,
        size: content.size(),
        metadata: Metadata::default(),
        condition: Condition::Good,
        flaw: None,
        ..original.clone()
    };
    file.set_verdict(verify(&content, &file)?);
    Ok(RecoveredFile { copy, file, path, sha256: digest(&content)?, unreadable: Vec::new() })
}

/// Returns the digest of the copied content.
fn copy(
    input: &dyn ReadAt,
    file: &FoundFile,
    mut output: &File,
    progress: &mut dyn FnMut(u64),
) -> io::Result<String> {
    let reader = ContentReader::new(input, &file.content, file.size);
    let mut hasher = Sha256::new();
    let mut position = 0;
    let mut buffer = Vec::new();
    while position < reader.size() {
        let length = COPY_LENGTH.min(reader.size() - position);
        buffer.resize(index(length), 0);
        reader.read_at(position, &mut buffer)?;
        output.write_all(&buffer)?;
        hasher.update(&buffer);
        position += length;
        progress(length);
    }
    if let Some(milliseconds) = file.modified.and_then(|time| u64::try_from(time).ok()) {
        output.set_modified(UNIX_EPOCH + Duration::from_millis(milliseconds))?;
    }
    Ok(hex(&hasher.finalize()))
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a string cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// SHA-256 of a whole source, in lowercase hexadecimal.
///
/// # Errors
/// Fails when the source cannot be read, or with `Interrupted` on cancellation.
pub fn digest(input: &dyn ReadAt) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = Vec::new();
    let mut position = 0;
    while position < input.size() {
        buffer.resize(index(COPY_LENGTH.min(input.size() - position)), 0);
        input.read_at(position, &mut buffer)?;
        hasher.update(&buffer);
        position += buffer.len() as u64;
    }
    Ok(hex(&hasher.finalize()))
}

/// Tells volumes apart by the digest of their boot sector, which holds a serial number.
///
/// # Errors
/// Fails when the source cannot be read.
pub fn fingerprint(input: &dyn ReadAt) -> io::Result<String> {
    let mut boot = [0; 512];
    input.read_at(0, &mut boot)?;
    // Windows updates these while a FAT32 or exFAT volume is in use.
    for changing in [65, 106, 107, 112] {
        boot[changing] = 0;
    }
    Ok(hex(&Sha256::digest(boot)))
}

/// Reads all of `content`, the content of `file`, to tell whether it is sound.
///
/// # Errors
/// Fails when the content cannot be read, or with `Interrupted` on cancellation.
pub fn verify(content: &dyn ReadAt, file: &FoundFile) -> io::Result<Verdict> {
    let mut head = [0; HEAD_LENGTH];
    content.read_at(0, &mut head)?;
    let is_known = Format::from_name(&file.name).is_some_and(|format| format.family.is_some());
    match Family::detect(&head) {
        Some(family) => family.verify(content),
        None if is_known => Ok(Verdict::Damaged { intact_percent: Some(0) }),
        None => Ok(Verdict::Unchecked),
    }
}

/// Creates `name` in `folder`, numbered when the name is taken.
///
/// # Errors
/// Fails when the folder cannot be written.
pub fn create_unique(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let mut path = folder.join(name);
    let mut number = 1;
    loop {
        match File::create_new(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                path = folder.join(format!("{stem} ({number}).{extension}"));
                number += 1;
            }
            result => return result.map(|file| (file, path)),
        }
    }
}

/// Names come from a possibly corrupt disk: nothing may escape the destination.
fn safe_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|letter| match letter {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            letter if letter.is_control() => '_',
            letter => letter,
        })
        .collect();
    let trimmed = replaced.trim_end_matches(['.', ' ']);
    let excess = trimmed.chars().count().saturating_sub(MAX_NAME_LENGTH);
    // Cutting the start keeps the extension.
    let shortened: String = trimmed.chars().skip(excess).collect();
    // Windows ignores the spaces before the extension.
    let stem = shortened.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    if stem.is_empty() || is_port(&stem) || RESERVED_NAMES.contains(&stem.as_str()) {
        return format!("_{shortened}");
    }
    shortened
}

/// Windows also takes the superscript digits it knows for port numbers.
fn is_port(stem: &str) -> bool {
    let number = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    number.is_some_and(|number| {
        let mut letters = number.chars();
        matches!(letters.next(), Some('0'..='9' | '¹' | '²' | '³')) && letters.next().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn a_link_in_the_destination_is_not_followed() -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let (inside, outside) = (folder.path().join("inside"), folder.path().join("outside"));
        enter(&inside)?;
        enter(&inside)?;
        fs::create_dir(&outside)?;
        let link = inside.join("link");
        let mut link_command = Command::new("cmd");
        link_command.args(["/C", "mklink", "/J"]).args([&link, &outside]);
        assert!(link_command.output()?.status.success());

        assert!(enter(&link).is_err());
        assert!(enter(&inside.join("missing/folder")).is_err());
        Ok(())
    }

    #[test]
    fn safe_name_neutralises_dangerous_names() {
        let cases = [
            ("plage été.jpg", "plage été.jpg"),
            ("..", "_"),
            (r"..\..\evil.jpg", "_.._.._evil.jpg"),
            ("a:b?.jpg", "a_b_.jpg"),
            ("nul.jpg", "_nul.jpg"),
            ("COM1", "_COM1"),
            ("com².jpg", "_com².jpg"),
            ("LPT¹", "_LPT¹"),
            ("COM³ .jpg", "_COM³ .jpg"),
            ("COMB.jpg", "COMB.jpg"),
            ("COM12.jpg", "COM12.jpg"),
            ("conin$", "_conin$"),
            ("CONOUT$.jpg", "_CONOUT$.jpg"),
            ("CON .jpg", "_CON .jpg"),
            ("trailing. ", "trailing"),
            ("", "_"),
        ];
        for (name, expected) in cases {
            assert_eq!(safe_name(name), expected);
        }
    }

    #[test]
    fn safe_name_keeps_the_extension_of_long_names() {
        let safe = safe_name(&format!("{}.jpg", "é".repeat(400)));
        assert_eq!(safe.chars().count(), MAX_NAME_LENGTH);
        assert!(safe.to_lowercase().ends_with("é.jpg"));
    }
}
