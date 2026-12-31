use std::io;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::bytes::index;
use crate::source::ReadAt;

/// A contiguous piece of a file. `offset` is `None` for a sparse hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extent {
    pub offset: Option<u64>,
    pub length: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    /// Small file stored inside its NTFS record.
    Resident(Vec<u8>),
    Extents(Vec<Extent>),
}

impl Default for Content {
    fn default() -> Self {
        Self::Resident(Vec::new())
    }
}

impl Content {
    /// Where the first `size` bytes lie on the source.
    #[must_use]
    pub fn places(&self, size: u64) -> Vec<Range<u64>> {
        self.places_of(0..size)
    }

    /// Where the bytes `wanted` of the file lie on the source.
    #[must_use]
    pub fn places_of(&self, wanted: Range<u64>) -> Vec<Range<u64>> {
        let Self::Extents(extents) = self else { return Vec::new() };
        let mut start = 0;
        let mut places = Vec::new();
        for extent in extents {
            let end = start + extent.length;
            let (from, to) = (wanted.start.max(start), wanted.end.min(end));
            if let Some(offset) = extent.offset
                && from < to
            {
                places.push(offset + (from - start)..offset + (to - start));
            }
            start = end;
        }
        places
    }

    #[must_use]
    pub fn length(&self) -> u64 {
        match self {
            Self::Resident(bytes) => bytes.len() as u64,
            Self::Extents(extents) => extents.iter().map(|extent| extent.length).sum(),
        }
    }

    #[must_use]
    pub fn first_offset(&self) -> Option<u64> {
        match self {
            Self::Resident(_) => None,
            Self::Extents(extents) => extents.iter().find_map(|extent| extent.offset),
        }
    }
}

/// Reads a file through its extents, as if it were contiguous.
pub struct ContentReader<'a> {
    input: &'a dyn ReadAt,
    content: &'a Content,
    size: u64,
}

impl<'a> ContentReader<'a> {
    pub fn new(input: &'a dyn ReadAt, content: &'a Content, size: u64) -> Self {
        Self { input, content, size: size.min(content.length()) }
    }

    fn read_extents(&self, extents: &[Extent], offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        let end = offset + buffer.len() as u64;
        let mut start = 0;
        for extent in extents {
            let extent_end = start + extent.length;
            let from = offset.max(start);
            let to = end.min(extent_end);
            if let Some(base) = extent.offset
                && from < to
            {
                let part = &mut buffer[index(from - offset)..index(to - offset)];
                self.input.read_at(base + (from - start), part)?;
            }
            start = extent_end;
            if start >= end {
                break;
            }
        }
        Ok(())
    }
}

impl ReadAt for ContentReader<'_> {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        buffer.fill(0);
        let available = index(self.size.saturating_sub(offset)).min(buffer.len());
        let wanted = &mut buffer[..available];
        match self.content {
            Content::Resident(bytes) => {
                let start = index(offset).min(bytes.len());
                wanted.copy_from_slice(&bytes[start..start + available]);
                Ok(())
            }
            Content::Extents(extents) => self.read_extents(extents, offset, wanted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory(Vec<u8>);

    impl ReadAt for Memory {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
            let start = index(offset);
            buffer.copy_from_slice(&self.0[start..start + buffer.len()]);
            Ok(())
        }
    }

    #[test]
    fn reads_cross_fragments_and_sparse_holes() -> io::Result<()> {
        let input = Memory((0..100).collect());
        let content = Content::Extents(vec![
            Extent { offset: Some(50), length: 4 },
            Extent { offset: None, length: 2 },
            Extent { offset: Some(10), length: 4 },
        ]);
        let mut buffer = [9; 10];
        ContentReader::new(&input, &content, 9).read_at(2, &mut buffer)?;
        assert_eq!(buffer, [52, 53, 0, 0, 10, 11, 12, 0, 0, 0]);
        Ok(())
    }

    #[test]
    fn places_are_cut_to_the_wanted_bytes_and_skip_holes() {
        let content = Content::Extents(vec![
            Extent { offset: Some(50), length: 4 },
            Extent { offset: None, length: 2 },
            Extent { offset: Some(10), length: 4 },
        ]);
        assert_eq!(content.places(7), [50..54, 10..11]);
        assert_eq!(content.places_of(3..7), [53..54, 10..11]);
        assert_eq!(content.places_of(4..6), []);
    }

    #[test]
    fn resident_reads_past_the_end_are_zero() -> io::Result<()> {
        let input = Memory(Vec::new());
        let content = Content::Resident(vec![1, 2, 3]);
        let mut buffer = [9; 4];
        ContentReader::new(&input, &content, 3).read_at(2, &mut buffer)?;
        assert_eq!(buffer, [3, 0, 0, 0]);
        Ok(())
    }
}
