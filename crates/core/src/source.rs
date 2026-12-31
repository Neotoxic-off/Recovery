use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::os::windows::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::bytes::index;

/// Raw devices only accept whole sectors; 4096 covers both 512-byte and 4K disks.
const BLOCK: u64 = 4096;
const SECTOR: u64 = 512;

/// Windows codes meaning the whole device is gone, not that one sector is bad.
const DEVICE_LOST_CODES: [i32; 6] = [
    6,    // ERROR_INVALID_HANDLE
    21,   // ERROR_NOT_READY
    55,   // ERROR_DEV_NOT_EXIST
    433,  // ERROR_NO_SUCH_DEVICE
    1006, // ERROR_FILE_INVALID
    1167, // ERROR_DEVICE_NOT_CONNECTED
];

/// Whether the whole device behind `error` is gone.
pub fn is_device_lost(error: &io::Error) -> bool {
    error.raw_os_error().is_some_and(|code| DEVICE_LOST_CODES.contains(&code))
}

pub trait ReadAt: Sync {
    fn size(&self) -> u64;
    /// Fills `buffer` from `offset`; bytes past the end or on bad sectors are zero.
    ///
    /// # Errors
    /// Fails when the device is no longer readable at all.
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()>;

    /// The parts of `range` replaced by zeros because the disk could not read them.
    fn unreadable_in(&self, _range: &Range<u64>) -> Vec<Range<u64>> {
        Vec::new()
    }
}

/// A volume or disk image, opened read-only.
pub struct Source {
    file: File,
    size: u64,
    /// Bad blocks met so far: start and end.
    unreadable: Mutex<BTreeMap<u64, u64>>,
}

impl Source {
    /// # Errors
    /// Fails when Windows denies access, usually for lack of administrator rights.
    pub fn open_drive(letter: char, size: u64) -> io::Result<Self> {
        let file = File::open(format!(r"\\.\{letter}:"))?;
        Ok(Self::new(file, size / SECTOR * SECTOR))
    }

    /// # Errors
    /// Fails when the image cannot be opened.
    pub fn open_image(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Self::new(file, size))
    }

    /// A Windows shadow copy: the drive as it was when the copy was made.
    ///
    /// # Errors
    /// Fails when Windows denies access or the copy was deleted.
    pub fn open_snapshot(number: u32, size: u64) -> io::Result<Self> {
        let path = format!(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy{number}");
        Ok(Self::new(File::open(path)?, size / SECTOR * SECTOR))
    }

    fn new(file: File, size: u64) -> Self {
        Self { file, size, unreadable: Mutex::default() }
    }

    fn read_device(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        let Err(error) = self.read_fully(offset, buffer) else {
            return Ok(());
        };
        if is_device_lost(&error) || error.kind() == ErrorKind::PermissionDenied {
            return Err(error);
        }
        if buffer.len() as u64 <= BLOCK {
            buffer.fill(0);
            let mut unreadable = self.unreadable.lock().unwrap_or_else(PoisonError::into_inner);
            unreadable.insert(offset, offset + buffer.len() as u64);
            return Ok(());
        }
        // Halving isolates the bad block in few reads of a slow, failing disk.
        let middle = (buffer.len() as u64 / 2).next_multiple_of(BLOCK);
        let (left, right) = buffer.split_at_mut(index(middle));
        self.read_device(offset, left)?;
        self.read_device(offset + middle, right)
    }

    fn read_fully(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        let mut filled = 0;
        while filled < buffer.len() {
            let count = self.file.seek_read(&mut buffer[filled..], offset + filled as u64)?;
            if count == 0 {
                buffer[filled..].fill(0);
                break;
            }
            filled += count;
        }
        Ok(())
    }
}

impl ReadAt for Source {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        let available = index(self.size.saturating_sub(offset)).min(buffer.len());
        let (wanted, beyond) = buffer.split_at_mut(available);
        beyond.fill(0);
        if wanted.is_empty() {
            return Ok(());
        }
        let start = offset / BLOCK * BLOCK;
        let end = (offset + available as u64).next_multiple_of(BLOCK).min(self.size);
        if start == offset && end - start == available as u64 {
            return self.read_device(start, wanted);
        }
        let mut aligned = vec![0; index(end - start)];
        self.read_device(start, &mut aligned)?;
        let skip = index(offset - start);
        wanted.copy_from_slice(&aligned[skip..skip + available]);
        Ok(())
    }

    fn unreadable_in(&self, range: &Range<u64>) -> Vec<Range<u64>> {
        let unreadable = self.unreadable.lock().unwrap_or_else(PoisonError::into_inner);
        let first = range.start / BLOCK * BLOCK;
        let mut merged: Vec<Range<u64>> = Vec::new();
        for (start, end) in unreadable.range(first..range.end.max(first)) {
            let (start, end) = (range.start.max(*start), range.end.min(*end));
            match merged.last_mut() {
                Some(last) if last.end == start => last.end = end,
                _ if start < end => merged.push(start..end),
                _ => {}
            }
        }
        merged
    }
}

/// Makes every read fail with `Interrupted` once the flag is set.
pub struct Cancellable<'a> {
    pub input: &'a dyn ReadAt,
    pub cancelled: &'a AtomicBool,
}

impl ReadAt for Cancellable<'_> {
    fn size(&self) -> u64 {
        self.input.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(ErrorKind::Interrupted.into());
        }
        self.input.read_at(offset, buffer)
    }

    fn unreadable_in(&self, range: &Range<u64>) -> Vec<Range<u64>> {
        self.input.unreadable_in(range)
    }
}

/// The input from `start` on, so that parsers see a file beginning at zero.
pub struct Tail<'a> {
    pub input: &'a dyn ReadAt,
    pub start: u64,
}

impl ReadAt for Tail<'_> {
    fn size(&self) -> u64 {
        self.input.size().saturating_sub(self.start)
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        self.input.read_at(self.start + offset, buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn unaligned_reads_match_and_pad_past_the_end_with_zeros() -> io::Result<()> {
        let content: Vec<u8> = (0..10_000_u32).map(|value| value.to_le_bytes()[0]).collect();
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(&content)?;
        let source = Source::open_image(file.path())?;

        let mut middle = [0; 5000];
        source.read_at(4095, &mut middle)?;
        assert_eq!(middle[..], content[4095..9095]);

        let mut tail = [1; 8];
        source.read_at(9996, &mut tail)?;
        assert_eq!(tail[..4], content[9996..]);
        assert_eq!(tail[4..], [0; 4]);
        Ok(())
    }

    #[test]
    fn unreadable_blocks_are_merged_and_cut_to_the_range() -> io::Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        let source = Source::open_image(file.path())?;
        let blocks = BTreeMap::from([(4096, 8192), (8192, 12_288), (40_960, 45_056)]);
        *source.unreadable.lock().unwrap_or_else(PoisonError::into_inner) = blocks;
        assert_eq!(source.unreadable_in(&(5000..41_000)), [5000..12_288, 40_960..41_000]);
        assert_eq!(source.unreadable_in(&(12_288..40_960)), []);
        Ok(())
    }

    #[test]
    fn cancelled_reads_are_interrupted() -> io::Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        let source = Source::open_image(file.path())?;
        let cancelled = AtomicBool::new(true);
        let result = Cancellable { input: &source, cancelled: &cancelled }.read_at(0, &mut [0]);
        assert!(matches!(result, Err(ref error) if error.kind() == ErrorKind::Interrupted));
        Ok(())
    }
}
