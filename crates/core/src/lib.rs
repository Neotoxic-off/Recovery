//! Finds deleted photos and videos on a volume and copies them elsewhere.
//! The source is only ever opened for reading.

mod allocation;
mod bytes;
mod cluster_heap;
mod content;
mod diagnose;
mod exfat;
mod fat32;
mod formats;
mod image;
mod ntfs;
mod numbering;
mod recover;
mod scan;
mod source;
mod thumbnails;

pub use content::{Content, ContentReader, Extent};
pub use diagnose::{Diagnosis, diagnose};
pub use formats::{Format, Kind, Metadata, Verdict};
pub use image::{DiskImage, create_image};
pub use numbering::Gap;
pub use recover::{
    CopyKind, Failure, RecoveredFile, Report, create_unique, digest, fingerprint, hex, recover,
    repair_video, save_report, verify,
};
pub use scan::{
    Condition, Depth, Flaw, FoundFile, Origin, ScanEvent, ScanSummary, Stage, compare, resume, scan,
};
pub use source::{Cancellable, ReadAt, Source};
