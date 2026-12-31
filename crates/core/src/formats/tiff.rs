//! TIFF and the camera RAW formats built on it. The file has no stored length:
//! it ends after the last byte any of its directories points to.

use std::io;

use super::Measured;
use super::window::Window;

const MAX_DIRECTORIES: usize = 64;
const MAX_ENTRIES: u16 = 1000;
const MAX_VALUES: u32 = 65_536;
const TYPE_LENGTHS: [u64; 14] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4];
const SHORT: u16 = 3;

const MAKE: u16 = 271;
const DNG_VERSION: u16 = 50_706;
/// Tags whose values are the positions of further directories: `SubIFDs` and Exif.
const DIRECTORY_TAGS: [u16; 2] = [330, 34_665];
/// Pairs of tags giving positions and lengths: strips, tiles, embedded JPEG.
const DATA_TAGS: [(u16, u16); 3] = [(273, 279), (324, 325), (513, 514)];

pub struct Entry {
    pub tag: u16,
    kind: u16,
    count: u32,
    /// Where the values are, in the entry or elsewhere.
    pub values_at: u64,
    pub length: u64,
}

pub struct Reader<'w, 'i> {
    pub window: &'w mut Window<'i>,
    pub is_big_endian: bool,
}

impl Reader<'_, '_> {
    fn u16(&mut self, at: u64) -> io::Result<Option<u16>> {
        let decode = if self.is_big_endian { u16::from_be_bytes } else { u16::from_le_bytes };
        Ok(self.window.array(at)?.map(decode))
    }

    pub fn u32(&mut self, at: u64) -> io::Result<Option<u32>> {
        let decode = if self.is_big_endian { u32::from_be_bytes } else { u32::from_le_bytes };
        Ok(self.window.array(at)?.map(decode))
    }

    fn entry(&mut self, at: u64) -> io::Result<Option<Entry>> {
        let (Some(tag), Some(kind), Some(count)) =
            (self.u16(at)?, self.u16(at + 2)?, self.u32(at + 4)?)
        else {
            return Ok(None);
        };
        let Some(unit) = TYPE_LENGTHS.get(usize::from(kind)) else { return Ok(None) };
        let length = unit * u64::from(count);
        let values_at = if length <= 4 { Some(at + 8) } else { self.u32(at + 8)?.map(u64::from) };
        Ok(values_at.map(|values_at| Entry { tag, kind, count, values_at, length }))
    }

    /// Entries of the directory at `position`; empty when it is not one.
    pub fn entries(&mut self, position: u64) -> io::Result<Vec<Entry>> {
        let count = self.u16(position)?.filter(|count| *count <= MAX_ENTRIES).unwrap_or(0);
        let mut entries = Vec::new();
        for number in 0..u64::from(count) {
            entries.extend(self.entry(position + 2 + number * 12)?);
        }
        Ok(entries)
    }

    fn values(&mut self, entry: &Entry) -> io::Result<Vec<u64>> {
        let mut values = Vec::new();
        for position in 0..u64::from(entry.count.min(MAX_VALUES)) {
            let value = if entry.kind == SHORT {
                self.u16(entry.values_at + position * 2)?.map(u64::from)
            } else {
                self.u32(entry.values_at + position * 4)?.map(u64::from)
            };
            values.extend(value);
        }
        Ok(values)
    }
}

pub fn is_tiff(head: &[u8]) -> bool {
    matches!(head.get(..4), Some(b"II*\0" | b"MM\0*" | b"IIRO" | b"IIRS" | b"IIU\0"))
}

pub fn measure(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(head) = window.array::<10>(0)? else { return Ok(None) };
    // Panasonic RW2 does not store the length of its image data.
    if head[2] == b'U' {
        return Ok(None);
    }
    let mut extension = match head {
        [b'I', b'I', b'R', ..] => "orf",
        [.., b'C', b'R'] => "cr2",
        _ => "tif",
    };
    let mut reader = Reader { window, is_big_endian: head[0] == b'M' };
    let Some(first) = reader.u32(4)? else { return Ok(None) };

    let mut directories = vec![u64::from(first)];
    let mut visited = Vec::new();
    let mut end = 0;
    let mut has_image = false;
    while visited.len() < MAX_DIRECTORIES
        && let Some(directory) = directories.pop()
    {
        if directory < 8 || visited.contains(&directory) {
            continue;
        }
        visited.push(directory);
        let Some(count @ 1..=MAX_ENTRIES) = reader.u16(directory)? else { continue };
        let next_at = directory + 2 + u64::from(count) * 12;
        end = end.max(next_at + 4);
        let entries = reader.entries(directory)?;
        for entry in &entries {
            end = end.max(entry.values_at + entry.length);
            if DIRECTORY_TAGS.contains(&entry.tag) {
                if directories.len() < MAX_DIRECTORIES {
                    directories.extend(reader.values(entry)?);
                }
            } else if entry.tag == DNG_VERSION {
                extension = "dng";
            } else if entry.tag == MAKE && extension == "tif" {
                extension = extension_for_maker(reader.window.array(entry.values_at)?);
            }
        }
        if let Some(data_end) = image_data_end(&mut reader, &entries)? {
            has_image = true;
            end = end.max(data_end);
        }
        directories.extend(reader.u32(next_at)?.map(u64::from));
    }
    let usable = has_image && end <= reader.window.size();
    Ok(usable.then_some(Measured { extension, length: end, complete: true, is_open_ended: false }))
}

fn image_data_end(reader: &mut Reader, entries: &[Entry]) -> io::Result<Option<u64>> {
    let find = |tag| entries.iter().find(|entry| entry.tag == tag);
    let mut end = None;
    for (positions_tag, lengths_tag) in DATA_TAGS {
        if let (Some(positions), Some(lengths)) = (find(positions_tag), find(lengths_tag)) {
            let positions = reader.values(positions)?;
            let lengths = reader.values(lengths)?;
            let ends = positions.iter().zip(&lengths).map(|(position, length)| position + length);
            end = end.max(ends.max());
        }
    }
    Ok(end)
}

fn extension_for_maker(maker: Option<[u8; 4]>) -> &'static str {
    match maker.as_ref() {
        Some(b"NIKO") => "nef",
        Some(b"SONY") => "arw",
        Some(b"PENT") => "pef",
        _ => "tif",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;

    #[test]
    fn directories_listing_countless_others_end_quickly() -> io::Result<()> {
        // Each of the 1000 entries lists 65536 further directories.
        let entry =
            [&330_u16.to_le_bytes()[..], &[4, 0], &65_536_u32.to_le_bytes(), &[10, 0, 0, 0]];
        let mut bytes = b"II*\0\x08\0\0\0".to_vec();
        bytes.extend(MAX_ENTRIES.to_le_bytes());
        bytes.extend(entry.concat().repeat(usize::from(MAX_ENTRIES)));
        bytes.resize(300_000, 0);
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), bytes)?;
        let source = Source::open_image(file.path())?;
        assert_eq!(measure(&mut Window::new(&source))?, None);
        Ok(())
    }
}
