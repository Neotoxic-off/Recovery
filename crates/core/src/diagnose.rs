//! Answers "is a deep scan worth hours?" from a few hundred small reads.

use std::io;

use serde::Serialize;

use crate::source::ReadAt;
use crate::{exfat, fat32, ntfs};

const SAMPLE_COUNT: u64 = 512;
const SAMPLE_LENGTH: u64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    /// Bytes no live file uses.
    pub free: u64,
    /// Share of the sampled free space holding nothing at all.
    pub erased_percent: u64,
}

/// Samples free space evenly. An estimate: small files can lie between samples.
///
/// # Errors
/// Fails when the source cannot be read.
pub fn diagnose(input: &dyn ReadAt) -> io::Result<Diagnosis> {
    let mut allocation = ntfs::read_allocation_only(input)?;
    for read in [exfat::read, fat32::read] {
        if allocation.is_none() {
            allocation = read(input, &mut |_, _| Ok(()))?.map(|volume| volume.allocation);
        }
    }
    let everything = 0..input.size();
    let ranges = allocation.map_or(vec![everything], |allocation| allocation.free_ranges());
    let free: u64 = ranges.iter().map(|range| range.end - range.start).sum();

    let step = (free / SAMPLE_COUNT).max(SAMPLE_LENGTH);
    let (mut taken, mut erased, mut before, mut next) = (0, 0, 0, 0);
    let mut buffer = [0; 4096];
    for range in ranges {
        let length = range.end - range.start;
        while next < before + length {
            input.read_at(range.start + next - before, &mut buffer)?;
            taken += 1;
            erased += u64::from(is_erased(&buffer));
            next += step;
        }
        before += length;
    }
    Ok(Diagnosis { free, erased_percent: (erased * 100).checked_div(taken).unwrap_or(0) })
}

/// Trimmed blocks read as zeros on nearly all drives, as ones on a few.
fn is_erased(bytes: &[u8]) -> bool {
    matches!(bytes[0], 0 | 0xFF) && bytes.iter().all(|byte| *byte == bytes[0])
}
