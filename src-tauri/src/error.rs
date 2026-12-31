use std::io::{self, ErrorKind};
use std::sync::PoisonError;

use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    AccessDenied,
    Busy,
    Cancelled,
    DiskFull,
    /// A saved scan no longer matches its drive.
    Changed,
    SameDrive,
    /// A saved scan names an image on a network it was not opened from.
    RemoteImage,
    Other,
}

/// A failure the interface can explain: it words the message from `code`.
#[derive(Debug, Serialize)]
pub struct CommandError {
    pub code: ErrorCode,
    pub detail: String,
}

pub type CommandResult<T> = Result<T, CommandError>;

impl CommandError {
    pub fn new(code: ErrorCode, detail: &impl ToString) -> Self {
        Self { code, detail: detail.to_string() }
    }
}

impl From<io::Error> for CommandError {
    fn from(error: io::Error) -> Self {
        let code = match error.kind() {
            ErrorKind::PermissionDenied => ErrorCode::AccessDenied,
            ErrorKind::Interrupted => ErrorCode::Cancelled,
            ErrorKind::StorageFull => ErrorCode::DiskFull,
            _ => ErrorCode::Other,
        };
        Self::new(code, &error)
    }
}

impl From<tauri::Error> for CommandError {
    fn from(error: tauri::Error) -> Self {
        Self::new(ErrorCode::Other, &error)
    }
}

impl<T> From<PoisonError<T>> for CommandError {
    fn from(error: PoisonError<T>) -> Self {
        Self::new(ErrorCode::Other, &error)
    }
}
