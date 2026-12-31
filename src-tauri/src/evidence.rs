//! A signed record of a recovery, which anyone can check against the files later.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use recovery_core::{CopyKind, Failure, FoundFile, Report, Source, create_unique, digest, hex};
use serde::{Deserialize, Serialize};

use crate::case::{Case, Subject};
use crate::location::is_on_drive;
use crate::system;

const FILE_NAME: &str = "recovery-evidence.json";
const ALGORITHM: &str = "Ed25519";
const KEY_NAME: &str = "signing.key";
/// Administrators and SYSTEM, whatever the language of Windows.
const KEY_ACCESS: [&str; 4] = ["/inheritance:r", "/grant:r", "*S-1-5-32-544:F", "*S-1-5-18:F"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Statement<'a> {
    tool: &'static str,
    tool_version: &'static str,
    /// Milliseconds since 1970, by the clock of this computer.
    recovered_at: u128,
    source: &'a Subject,
    source_size: u64,
    source_fingerprint: &'a str,
    files: Vec<Entry<'a>>,
    failures: &'a [Failure],
    interruption: Option<String>,
}

#[derive(Serialize)]
struct Entry<'a> {
    #[serde(flatten)]
    file: &'a FoundFile,
    copy: CopyKind,
    /// Relative to the statement.
    path: &'a Path,
    sha256: &'a str,
    /// Start and end on the source; empty for a file held in the NTFS table.
    places: Vec<(u64, u64)>,
    unreadable: Vec<(u64, u64)>,
}

/// The part of a statement needed to check it.
#[derive(Deserialize)]
struct Checklist {
    files: Vec<Expected>,
}

#[derive(Deserialize)]
struct Expected {
    path: PathBuf,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seal {
    algorithm: String,
    public_key: String,
    signature: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SignedBy {
    ThisComputer,
    AnotherComputer,
    /// The statement was changed, or never signed.
    Nobody,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub signer: SignedBy,
    pub public_key: String,
    pub intact: usize,
    pub changed: Vec<PathBuf>,
    pub missing: Vec<PathBuf>,
}

/// Writes the statement and its signature in `folder`; returns its path.
pub fn write(folder: &Path, case: &Case, report: &Report, key: &SigningKey) -> io::Result<PathBuf> {
    let pairs = |ranges: &[std::ops::Range<u64>]| {
        ranges.iter().map(|range| (range.start, range.end)).collect()
    };
    let entries = report.recovered.iter().map(|recovered| Entry {
        file: &recovered.file,
        copy: recovered.copy,
        path: recovered.path.strip_prefix(folder).unwrap_or(&recovered.path),
        sha256: &recovered.sha256,
        places: pairs(&recovered.file.content.places(recovered.file.size)),
        unreadable: pairs(&recovered.unreadable),
    });
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let statement = serde_json::to_vec_pretty(&Statement {
        tool: "Recovery",
        tool_version: env!("CARGO_PKG_VERSION"),
        recovered_at: now.as_millis(),
        source: &case.subject,
        source_size: case.size,
        source_fingerprint: &case.fingerprint,
        files: entries.collect(),
        failures: &report.failures,
        interruption: report.interruption.as_ref().map(ToString::to_string),
    })?;
    let seal = Seal {
        algorithm: ALGORITHM.to_owned(),
        public_key: hex(key.verifying_key().as_bytes()),
        signature: hex(&key.sign(&statement).to_bytes()),
    };
    let (mut output, path) = create_unique(folder, FILE_NAME)?;
    output.write_all(&statement)?;
    File::create_new(seal_path(&path))?.write_all(&serde_json::to_vec_pretty(&seal)?)?;
    Ok(path)
}

/// Checks the signature of the statement at `path`, then the files it lists.
pub fn check(path: &Path, own_key: Option<&SigningKey>) -> io::Result<Check> {
    let statement = fs::read(path)?;
    let public_key = signer_of(&statement, &seal_path(path))?;
    let own = own_key.map(SigningKey::verifying_key);
    let mut check = Check {
        signer: match public_key {
            Some(key) if Some(key) == own => SignedBy::ThisComputer,
            Some(_) => SignedBy::AnotherComputer,
            None => SignedBy::Nobody,
        },
        public_key: public_key.map(|key| hex(key.as_bytes())).unwrap_or_default(),
        intact: 0,
        changed: Vec::new(),
        missing: Vec::new(),
    };
    let folder = path.parent().unwrap_or(Path::new(""));
    for Expected { path, sha256 } in serde_json::from_slice::<Checklist>(&statement)?.files {
        // An unsigned statement could name any file of this computer.
        if !path.components().all(|part| matches!(part, Component::Normal(_))) {
            return Err(io::Error::new(ErrorKind::InvalidData, "a listed file is out of place"));
        }
        match Source::open_image(&folder.join(&path)) {
            Err(error) if error.kind() == ErrorKind::NotFound => check.missing.push(path),
            Err(error) => return Err(error),
            Ok(file) if digest(&file)? == sha256 => check.intact += 1,
            Ok(_) => check.changed.push(path),
        }
    }
    Ok(check)
}

fn seal_path(statement: &Path) -> PathBuf {
    let mut path = statement.as_os_str().to_owned();
    path.push(".sig");
    path.into()
}

fn signer_of(statement: &[u8], seal: &Path) -> io::Result<Option<VerifyingKey>> {
    let seal: Seal = match fs::read(seal) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let key = from_hex(&seal.public_key).and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok());
    let signature = from_hex(&seal.signature).map(|bytes| Signature::from_bytes(&bytes));
    let (Some(key), Some(signature)) = (key, signature) else { return Ok(None) };
    let is_valid = key.verify_strict(statement, &signature).is_ok();
    Ok(is_valid.then_some(key))
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if !text.is_ascii() || text.len() != N * 2 {
        return None;
    }
    let mut bytes = [0; N];
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

/// The key of this computer, if it was ever made.
pub fn known_key(folder: &Path) -> io::Result<Option<SigningKey>> {
    match fs::read(folder.join(KEY_NAME)) {
        Ok(bytes) => {
            let bytes =
                bytes.try_into().map_err(|_| io::Error::other("the signing key is damaged"))?;
            Ok(Some(SigningKey::from_bytes(&bytes)))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The key of this computer, made on first use. Nothing is written to the scanned
/// drive: a key that would be stored there serves once and is forgotten.
pub fn signing_key(folder: &Path, scanned: Option<char>) -> io::Result<SigningKey> {
    if let Some(key) = known_key(folder)? {
        return Ok(key);
    }
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    let existing = folder.ancestors().find(|folder| folder.exists()).unwrap_or(folder);
    if !is_on_drive(existing, scanned)? {
        fs::create_dir_all(folder)?;
        store_key(&folder.join(KEY_NAME), &bytes)?;
    }
    Ok(SigningKey::from_bytes(&bytes))
}

/// A key that cannot be protected is not kept, nor used.
fn store_key(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    // Debug builds run without administrator rights: they would lose their own key.
    let restricted = if cfg!(debug_assertions) { Ok(()) } else { restrict(path) };
    let stored = restricted.and_then(|()| file.write_all(bytes));
    if stored.is_err() {
        drop(file);
        fs::remove_file(path)?;
    }
    stored
}

/// Leaves the file to administrators and to Windows itself.
fn restrict(path: &Path) -> io::Result<()> {
    let arguments = std::iter::once(path.as_os_str()).chain(KEY_ACCESS.map(OsStr::new));
    system::run("icacls.exe", arguments).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::Target;
    use recovery_core::{Depth, ScanEvent, recover, scan};
    use std::error::Error;

    type TestResult = Result<(), Box<dyn Error>>;

    /// Recovers the two files of the NTFS fixture with a signed statement.
    fn recovered(folder: &Path, key: &SigningKey) -> io::Result<PathBuf> {
        let image =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/core/tests/fixtures/ntfs.img");
        let source = Source::open_image(&image)?;
        let target = Target::Image { path: image };
        let subject = Subject { target, name: "ntfs.img".to_owned(), details: String::new() };
        let mut case = Case::new(subject, &source, Depth::Quick)?;
        scan(&source, Depth::Quick, &mut |event| {
            if let ScanEvent::Found(file) = event {
                case.files.push(file);
            }
        })?;
        let report = recover(&source, &case.files, folder, &mut |_| {});
        write(folder, &case, &report, key)
    }

    #[test]
    fn untouched_evidence_passes_and_names_its_signer() -> TestResult {
        let folder = tempfile::tempdir()?;
        let key = signing_key(folder.path(), None)?;
        let path = recovered(folder.path(), &key)?;
        assert_eq!(signing_key(folder.path(), None)?, key);

        let own = check(&path, Some(&key))?;
        assert_eq!((own.signer, own.intact), (SignedBy::ThisComputer, 2));
        assert!(own.changed.is_empty() && own.missing.is_empty());
        let other = check(&path, Some(&SigningKey::from_bytes(&[1; 32])))?;
        assert_eq!(other.signer, SignedBy::AnotherComputer);
        assert_eq!(other.public_key, hex(key.verifying_key().as_bytes()));
        assert_eq!(check(&path, None)?.signer, SignedBy::AnotherComputer);
        Ok(())
    }

    #[test]
    fn changed_and_missing_files_are_named() -> TestResult {
        let folder = tempfile::tempdir()?;
        let key = signing_key(folder.path(), None)?;
        let path = recovered(folder.path(), &key)?;
        let clip = Path::new("Photos").join("clip.mp4");
        fs::write(folder.path().join(&clip), "other")?;
        assert_eq!(check(&path, Some(&key))?.changed, std::slice::from_ref(&clip));
        fs::remove_file(folder.path().join(&clip))?;
        assert_eq!(check(&path, Some(&key))?.missing, [clip]);
        Ok(())
    }

    #[test]
    fn an_edited_or_unsigned_statement_has_no_signer() -> TestResult {
        let folder = tempfile::tempdir()?;
        let key = signing_key(folder.path(), None)?;
        let path = recovered(folder.path(), &key)?;
        let edited = fs::read_to_string(&path)?.replace("ntfs.img", "else.img");
        fs::write(&path, edited)?;
        assert_eq!(check(&path, Some(&key))?.signer, SignedBy::Nobody);
        fs::remove_file(seal_path(&path))?;
        assert_eq!(check(&path, Some(&key))?.signer, SignedBy::Nobody);
        Ok(())
    }

    #[test]
    fn a_statement_cannot_reach_files_outside_its_folder() -> TestResult {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join(FILE_NAME);
        for target in [r"..\\secret", r"C:\\Windows\\win.ini", r"\\\\server\\share"] {
            fs::write(&path, format!(r#"{{"files":[{{"path":"{target}","sha256":""}}]}}"#))?;
            assert!(check(&path, Some(&SigningKey::from_bytes(&[1; 32]))).is_err(), "{target}");
        }
        Ok(())
    }

    #[test]
    fn a_new_key_is_never_stored_on_the_scanned_drive() -> TestResult {
        let folder = tempfile::tempdir()?;
        let scanned = folder.path().to_string_lossy().chars().next();
        let missing = folder.path().join("app");
        signing_key(&missing, scanned)?;
        assert!(!missing.exists() && known_key(&missing)?.is_none());

        let key = signing_key(&missing, Some('?'))?;
        assert_eq!(signing_key(&missing, scanned)?, key);
        Ok(())
    }

    #[test]
    fn a_restricted_file_is_left_to_administrators_and_windows() -> TestResult {
        let folder = tempfile::tempdir()?;
        let (path, access) = (folder.path().join(KEY_NAME), folder.path().join("access"));
        fs::write(&path, "key")?;

        restrict(&path)?;

        system::run("icacls.exe", [path.as_os_str(), OsStr::new("/save"), access.as_os_str()])?;
        let access = String::from_utf8_lossy(&fs::read(access)?).replace('\0', "");
        assert!(access.contains("D:P"), "{access}");
        assert!(access.contains("(A;;FA;;;BA)") && access.contains("(A;;FA;;;SY)"), "{access}");
        assert_eq!(access.matches("(A;").count(), 2, "{access}");
        assert!(restrict(&folder.path().join("missing")).is_err());
        Ok(())
    }
}
