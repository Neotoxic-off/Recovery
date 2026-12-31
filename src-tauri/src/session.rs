use std::path::{Component, Path, Prefix};
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex, RwLock};

use recovery_core::{RecoveredFile, Source};

use crate::case::Case;
use crate::drives::Drive;

/// The latest scan. A file's identifier is its position in the files of the case.
pub struct Session {
    pub id: u32,
    pub source: Arc<Source>,
    pub case: Case,
}

#[derive(Default)]
pub struct Workspace {
    pub drives: Mutex<Vec<Drive>>,
    pub session: RwLock<Option<Session>>,
    pub last_session: AtomicU32,
    /// Every file recovered since the app started, by identifier.
    pub recovered: Mutex<Vec<RecoveredFile>>,
    pub cancelled: AtomicBool,
    /// Held during a scan or a recovery: they never overlap.
    pub busy: Mutex<()>,
}

/// The drive a folder really lives on, through any link or substituted drive.
pub fn drive_of(folder: &Path) -> std::io::Result<Option<char>> {
    let path = folder.canonicalize()?;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Ok(None);
    };
    Ok(match prefix.kind() {
        Prefix::VerbatimDisk(letter) | Prefix::Disk(letter) => {
            Some(char::from(letter.to_ascii_uppercase()))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_of_resolves_relative_folders() -> std::io::Result<()> {
        let current = std::env::current_dir()?;
        let expected =
            current.to_string_lossy().chars().next().map(|letter| letter.to_ascii_uppercase());
        assert_eq!(drive_of(Path::new("."))?, expected);
        Ok(())
    }

    #[test]
    fn drive_of_a_missing_folder_fails() {
        assert!(drive_of(Path::new("missing-folder")).is_err());
    }
}
