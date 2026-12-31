//! What the interface receives. `src/backend.ts` declares the same types.

use std::path::PathBuf;

use recovery_core::{Content, CopyKind, Failure, FoundFile, Gap, RecoveredFile, Stage};
use serde::Serialize;

use crate::case::{Case, Subject};
use crate::error::CommandError;
use crate::stats::Stats;

#[derive(Serialize)]
pub struct FileView {
    id: usize,
    /// Place on the disk, or `None` for a file held in the NTFS table.
    position: Option<u64>,
    fragments: usize,
    #[serde(flatten)]
    file: FoundFile,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveredView {
    #[serde(flatten)]
    view: FileView,
    copy: CopyKind,
    path: PathBuf,
    sha256: String,
    unreadable_bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Figures {
    pub source_size: u64,
    pub stats: Stats,
    /// State of each cell of the disk map.
    pub cells: Vec<u8>,
}

/// Progress and totals only: files are listed once the scan ends.
#[derive(Clone, Serialize)]
pub struct ScanUpdate {
    pub stage: Stage,
    pub done: u64,
    pub total: u64,
    #[serde(flatten)]
    pub figures: Figures,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub scan: u32,
    pub subject: Subject,
    /// Whether a stopped search can go on from where it was.
    pub is_resumable: bool,
    #[serde(flatten)]
    pub figures: Figures,
    pub gaps: Vec<Gap>,
    pub skipped: u64,
    /// Where nothing may be saved.
    pub drive: Option<char>,
    pub files: Vec<FileView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageView {
    pub path: PathBuf,
    pub sha256: String,
    pub unreadable_bytes: u64,
    /// Where the drive stopped answering: the image has nothing from there on.
    pub missing_from: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySummary {
    pub files: Vec<RecoveredView>,
    pub failures: Vec<Failure>,
    pub interruption: Option<CommandError>,
}

impl FileView {
    pub fn new(id: usize, file: &FoundFile) -> Self {
        let fragments = match &file.content {
            Content::Resident(_) => 1,
            Content::Extents(extents) | Content::Compressed { extents, .. } => extents.len(),
        };
        Self { id, position: file.content.first_offset(), fragments, file: file.clone() }
    }
}

impl RecoveredView {
    pub fn new(id: usize, recovered: &RecoveredFile) -> Self {
        Self {
            view: FileView::new(id, &recovered.file),
            copy: recovered.copy,
            path: recovered.path.clone(),
            sha256: recovered.sha256.clone(),
            unreadable_bytes: recovered
                .unreadable
                .iter()
                .map(|place| place.end - place.start)
                .sum(),
        }
    }
}

impl Figures {
    pub fn new(case: &Case) -> Self {
        Self { source_size: case.size, stats: Stats::new(&case.files), cells: case.map.states() }
    }
}
