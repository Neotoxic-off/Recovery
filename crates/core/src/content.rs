use std::collections::BTreeMap;
use std::io;
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::bytes::index;
use crate::lznt1;
use crate::source::ReadAt;

/// Windows uses 64 KiB at most; each unit is decoded whole in memory.
const MAX_UNIT: u64 = 1024 * 1024;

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
    /// NTFS compressed file, cut in units of `unit` bytes. A unit without a hole is
    /// stored as it is; one that ends with a hole is compressed.
    Compressed {
        #[serde(deserialize_with = "valid_unit")]
        unit: u64,
        /// Zeros follow this position, whatever the disk holds.
        initialised: u64,
        extents: Vec<Extent>,
    },
}

/// The places of each compressed unit, by its position in the file.
type PackedUnits = BTreeMap<u64, Vec<Range<u64>>>;

pub fn is_valid_unit(unit: u64) -> bool {
    unit.is_power_of_two() && unit <= MAX_UNIT
}

/// Saved scans are files anyone can change.
fn valid_unit<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let unit = u64::deserialize(deserializer)?;
    if is_valid_unit(unit) { Ok(unit) } else { Err(D::Error::custom("invalid compression unit")) }
}

fn packed_units(extents: &[Extent], unit: u64) -> PackedUnits {
    let mut units = PackedUnits::new();
    let mut start = 0;
    for extent in extents.iter().filter(|extent| extent.length > 0) {
        let end = start + extent.length;
        if let Some(offset) = extent.offset {
            // An extent covers whole units, except the first and the last.
            let (first, last) = (start / unit * unit, (end - 1) / unit * unit);
            for position in [Some(first), (last > first).then_some(last)].into_iter().flatten() {
                let (from, to) = (start.max(position), end.min(position + unit));
                let place = offset + (from - start)..offset + (to - start);
                units.entry(position).or_default().push(place);
            }
        }
        start = end;
    }
    let length = |places: &[Range<u64>]| places.iter().map(|place| place.end - place.start).sum();
    units.retain(|_, places| unit > length(places));
    units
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
        let wanted = self.stored(wanted);
        let mut start = 0;
        let mut places = Vec::new();
        for extent in self.extents() {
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
            _ => self.extents().iter().map(|extent| extent.length).sum(),
        }
    }

    /// Empty for a resident file.
    #[must_use]
    pub fn extents(&self) -> &[Extent] {
        match self {
            Self::Resident(_) => &[],
            Self::Extents(extents) | Self::Compressed { extents, .. } => extents,
        }
    }

    pub(crate) fn extents_mut(&mut self) -> Option<&mut Vec<Extent>> {
        match self {
            Self::Resident(_) => None,
            Self::Extents(extents) | Self::Compressed { extents, .. } => Some(extents),
        }
    }

    /// `wanted`, widened to the whole of the compressed units it needs.
    fn stored(&self, wanted: Range<u64>) -> Range<u64> {
        let Self::Compressed { unit, initialised, extents } = self else { return wanted };
        let Range { start, end } = wanted;
        let end = end.min(*initialised).min(self.length());
        if start >= end {
            return start..start;
        }
        let units = packed_units(extents, *unit);
        let (first, last) = (start / unit * unit, (end - 1) / unit * unit);
        let start = if units.contains_key(&first) { first } else { start };
        let end = if units.contains_key(&last) { last + unit } else { end };
        start..end
    }

    #[must_use]
    pub fn first_offset(&self) -> Option<u64> {
        self.extents().iter().find_map(|extent| extent.offset)
    }
}

/// Reads a file through its extents, as if it were contiguous.
pub struct ContentReader<'a> {
    input: &'a dyn ReadAt,
    content: &'a Content,
    size: u64,
    packed: PackedUnits,
    /// The compressed unit decoded last, by its position: parsers read a few bytes at a time.
    decoded: Mutex<Option<(u64, Vec<u8>)>>,
}

impl<'a> ContentReader<'a> {
    pub fn new(input: &'a dyn ReadAt, content: &'a Content, size: u64) -> Self {
        let packed = match content {
            Content::Compressed { unit, extents, .. } => packed_units(extents, *unit),
            _ => PackedUnits::new(),
        };
        let size = size.min(content.length());
        Self { input, content, size, packed, decoded: Mutex::default() }
    }

    /// Whether some compressed unit cannot be decoded: zeros replace what is lost.
    /// Reads all compressed units, and nothing of the other files.
    ///
    /// # Errors
    /// Fails when the source cannot be read.
    pub fn is_damaged(&self) -> io::Result<bool> {
        let Content::Compressed { unit, initialised, .. } = self.content else { return Ok(false) };
        let end = self.size.min(*initialised);
        for (position, places) in self.packed.range(..end) {
            let (_, sound) = self.decode(places, *unit)?;
            if sound < (*unit).min(end - position) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The content of a compressed unit, and how much of it is sound.
    fn decode(&self, places: &[Range<u64>], unit: u64) -> io::Result<(Vec<u8>, u64)> {
        let mut stored = Vec::new();
        for place in places {
            let start = stored.len();
            stored.resize(start + index(place.end - place.start), 0);
            self.input.read_at(place.start, &mut stored[start..])?;
        }
        let mut bytes = vec![0; index(unit)];
        let sound = lznt1::decompress(&stored, &mut bytes);
        Ok((bytes, sound as u64))
    }

    fn read_units(&self, unit: u64, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        let end = offset + buffer.len() as u64;
        let mut position = offset;
        while position < end {
            let start = position / unit * unit;
            let next = end.min(start + unit);
            let part = &mut buffer[index(position - offset)..index(next - offset)];
            match self.packed.get(&start) {
                Some(places) => {
                    let mut last = self.decoded.lock().unwrap_or_else(PoisonError::into_inner);
                    let bytes = match last.take() {
                        Some((decoded, bytes)) if decoded == start => bytes,
                        _ => self.decode(places, unit)?.0,
                    };
                    part.copy_from_slice(&bytes[index(position - start)..index(next - start)]);
                    *last = Some((start, bytes));
                }
                None => self.read_extents(self.content.extents(), position, part)?,
            }
            position = next;
        }
        Ok(())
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
            Content::Compressed { unit, initialised, .. } => {
                let written = index(initialised.saturating_sub(offset)).min(wanted.len());
                self.read_units(*unit, offset, &mut wanted[..written])
            }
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

    const CLUSTER: usize = 512;

    fn clusters(first: u64, count: u64) -> Extent {
        Extent { offset: Some(first * 512), length: count * 512 }
    }

    fn hole(count: u64) -> Extent {
        Extent { offset: None, length: count * 512 }
    }

    /// Units of 16 clusters: compressed in two pieces, whole in two pieces, a hole,
    /// then compressed again and only partly initialised.
    fn compressed() -> (Memory, Content) {
        // The value repeated 4096 times.
        let chunk = |value| [0x03, 0xB0, 0x02, value, 0xFC, 0x0F];
        let first = [&[0xFF, 0x3F][..], &[7; 4096], &chunk(8)].concat();
        let mut disk = vec![0; 41 * CLUSTER];
        disk[..4 * CLUSTER].copy_from_slice(&first[..4 * CLUSTER]);
        disk[10 * CLUSTER..][..first.len() - 4 * CLUSTER].copy_from_slice(&first[4 * CLUSTER..]);
        disk[20 * CLUSTER..36 * CLUSTER].fill(5);
        disk[40 * CLUSTER..][..12].copy_from_slice(&[chunk(9), chunk(9)].concat());
        let extents = vec![
            clusters(0, 4),
            clusters(10, 5),
            hole(7),
            clusters(27, 9),
            clusters(20, 7),
            hole(16),
            clusters(40, 1),
            hole(15),
        ];
        (Memory(disk), Content::Compressed { unit: 8192, initialised: 28_000, extents })
    }

    #[test]
    fn compressed_reads_are_the_same_at_any_offset() -> io::Result<()> {
        let (disk, content) = compressed();
        let mut expected = [[7; 4096], [8; 4096], [5; 4096], [5; 4096]].concat();
        expected.resize(3 * 8192, 0);
        expected.resize(28_000, 9);
        expected.resize(4 * 8192, 0);
        assert_eq!(content.length(), 4 * 8192);

        let reader = ContentReader::new(&disk, &content, u64::MAX);
        assert!(!reader.is_damaged()?);
        for length in [1, 700, 5000, 20_000, expected.len()] {
            for start in (0..expected.len()).step_by(length.max(333)) {
                let end = (start + length).min(expected.len());
                let mut buffer = vec![1; end - start];
                reader.read_at(start as u64, &mut buffer)?;
                assert!(buffer == expected[start..end], "{length} bytes at {start}");
            }
        }
        Ok(())
    }

    #[test]
    fn compressed_places_hold_the_whole_units_needed() {
        let (_, content) = compressed();
        let place = |first: u64, count: u64| first * 512..(first + count) * 512;
        assert_eq!(content.first_offset(), Some(0));
        assert_eq!(content.places_of(100..101), [place(0, 4), place(10, 5)]);
        // Units stored as they are stay exact.
        let cut = [27 * 512 + 1..36 * 512, 20 * 512..20 * 512 + 10];
        assert_eq!(content.places_of(8193..8192 + 9 * 512 + 10), cut);
        assert_eq!(content.places_of(16_384..24_576), []);
        assert_eq!(content.places_of(28_000..32_768), []);
        let all = [place(0, 4), place(10, 5), place(27, 9), place(20, 7), place(40, 1)];
        assert_eq!(content.places(u64::MAX), all);
    }

    #[test]
    fn a_damaged_unit_is_told_and_read_as_zeros() -> io::Result<()> {
        let (mut disk, content) = compressed();
        // As left by an SSD that erased the place of the last unit.
        disk.0[40 * CLUSTER..].fill(0);
        let mut buffer = [1; 10];
        let reader = ContentReader::new(&disk, &content, u64::MAX);
        assert!(reader.is_damaged()?);
        reader.read_at(3 * 8192, &mut buffer)?;
        assert_eq!(buffer, [0; 10]);
        // A file that ends before it does not need it.
        assert!(!ContentReader::new(&disk, &content, 3 * 8192).is_damaged()?);
        Ok(())
    }

    #[test]
    fn a_compressed_file_cut_anywhere_is_read_without_error() -> io::Result<()> {
        let (disk, content) = compressed();
        for count in 0..content.extents().len() {
            let extents = content.extents()[..count].to_vec();
            let cut = Content::Compressed { unit: 8192, initialised: u64::MAX, extents };
            let mut buffer = vec![1; 4 * 8192];
            let reader = ContentReader::new(&disk, &cut, 4 * 8192);
            reader.read_at(0, &mut buffer)?;
            assert!(buffer[index(cut.length())..].iter().all(|byte| *byte == 0));
        }
        Ok(())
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
