use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, TryLockError};

use recovery_core::{RecoveredFile, Source};

use crate::case::{Case, Target};
use crate::drives::Drive;
use crate::error::{CommandError, CommandResult, ErrorCode};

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
    /// The drive each image made since the app started is a copy of.
    pub images: Mutex<HashMap<PathBuf, char>>,
    pub cancelled: AtomicBool,
    /// Held during a scan or a recovery: they never overlap.
    pub busy: Mutex<()>,
}

impl Workspace {
    pub fn remember_image(&self, image: &Path, letter: char) -> CommandResult<()> {
        self.images.lock()?.insert(image.canonicalize()?, letter);
        Ok(())
    }

    /// The drive a target is an image of, when this app made it.
    pub fn imaged_drive(&self, target: &Target) -> CommandResult<Option<char>> {
        let Target::Image { path } = target else { return Ok(None) };
        Ok(self.images.lock()?.get(&path.canonicalize()?).copied())
    }

    /// Reserves the disk for one task. A task that panicked no longer holds it.
    pub fn claim(&self) -> CommandResult<MutexGuard<'_, ()>> {
        match self.busy.try_lock() {
            Ok(guard) => Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => {
                Err(CommandError::new(ErrorCode::Busy, &"another task is running"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_running_task_keeps_the_disk() -> Result<(), String> {
        let workspace = Workspace::default();
        let task = std::thread::scope(|scope| {
            let task = scope.spawn(|| {
                let _guard = workspace.claim();
                panic!("a task that fails");
            });
            task.join()
        });
        assert!(task.is_err() && workspace.busy.is_poisoned());

        let _guard = workspace.claim().map_err(|error| error.detail)?;

        assert!(matches!(workspace.claim(), Err(error) if matches!(error.code, ErrorCode::Busy)));
        Ok(())
    }
}
