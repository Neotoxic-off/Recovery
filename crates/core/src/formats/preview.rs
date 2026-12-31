//! Smaller pictures that cameras store inside a photo, often intact when it is not.

use std::io;
use std::ops::Range;

use super::verdict::Verdict;
use super::window::Window;
use super::{Family, HEAD_LENGTH};
use crate::bytes::index;
use crate::source::{ReadAt, Tail};

const SEARCH_LENGTH: u64 = 64 * 1024 * 1024;
const CHUNK_LENGTH: u64 = 1024 * 1024;
const SECTOR: u64 = 512;
const START: [u8; 3] = [0xFF, 0xD8, 0xFF];

/// The longest sound JPEG inside the photo.
pub fn find(photo: &dyn ReadAt) -> io::Result<Option<Range<u64>>> {
    let end = photo.size().min(SEARCH_LENGTH);
    let mut best: Option<Range<u64>> = None;
    let mut buffer = Vec::new();
    let mut start = 0;
    while start < end {
        let length = CHUNK_LENGTH.min(end - start);
        // Each chunk sees the beginning of the next one.
        buffer.resize(index(length) + HEAD_LENGTH, 0);
        photo.read_at(start, &mut buffer)?;
        for at in 0..index(length) {
            let position = start + at as u64;
            // Another file starts here: what follows is not this photo.
            if position > 0
                && position.is_multiple_of(SECTOR)
                && Family::detect(&buffer[at..at + HEAD_LENGTH]).is_some()
            {
                return Ok(best);
            }
            let is_next = best.as_ref().is_none_or(|best| position >= best.end);
            if position > 0 && is_next && buffer[at..].starts_with(&START) {
                let found = sound_jpeg(photo, position)?;
                let longest = best.as_ref().map_or(0, |best| best.end - best.start);
                if found.as_ref().is_some_and(|found| found.end - found.start > longest) {
                    best = found;
                }
            }
        }
        start += length;
    }
    Ok(best)
}

fn sound_jpeg(photo: &dyn ReadAt, start: u64) -> io::Result<Option<Range<u64>>> {
    let tail = Tail { input: photo, start };
    let measured = Family::Jpeg.measure(&tail)?.filter(|measured| measured.complete);
    let Some(measured) = measured else { return Ok(None) };
    let verdict = super::jpeg_check::verify(&mut Window::new(&tail))?;
    let is_sound = !matches!(verdict, Verdict::Damaged { .. });
    Ok(is_sound.then_some(start..start + measured.length))
}
