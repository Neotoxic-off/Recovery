//! The thumbnail cache of Windows (`thumbcache_*.db`), which keeps small
//! pictures of photos long after they are deleted.

use std::io;

use crate::bytes::{array_at, index, u32_le};
use crate::content::{Content, Extent};
use crate::formats::{Family, Format, HEAD_LENGTH, Metadata};
use crate::scan::{Condition, FoundFile, Origin};
use crate::source::ReadAt;

const SIGNATURE: &[u8; 4] = b"CMMM";
const ENTRY_HEADER: u64 = 56;
const FIRST_ENTRY: usize = 16;

/// `None` when the source is not a thumbnail cache.
pub fn read(input: &dyn ReadAt) -> io::Result<Option<Vec<FoundFile>>> {
    let mut header = [0; 24];
    input.read_at(0, &mut header)?;
    if !header.starts_with(SIGNATURE) {
        return Ok(None);
    }
    let mut files = Vec::new();
    let mut position = u64::from(u32_le(&header, FIRST_ENTRY).unwrap_or(0));
    while position >= header.len() as u64 && position < input.size() {
        let mut entry = vec![0; index(ENTRY_HEADER)];
        input.read_at(position, &mut entry)?;
        let length = u64::from(u32_le(&entry, 4).unwrap_or(0));
        if !entry.starts_with(SIGNATURE) || length < ENTRY_HEADER {
            break;
        }
        files.extend(read_entry(input, position, &entry)?);
        position += length;
    }
    Ok(Some(files))
}

fn read_entry(input: &dyn ReadAt, position: u64, entry: &[u8]) -> io::Result<Option<FoundFile>> {
    let field = |at| u64::from(u32_le(entry, at).unwrap_or(0));
    let (name_length, padding, size) = (field(16), field(20), field(24));
    let offset = position + ENTRY_HEADER + name_length + padding;
    let end = position + field(4);
    if size == 0 || offset + size > end {
        return Ok(None);
    }
    let mut head = [0; HEAD_LENGTH];
    input.read_at(offset, &mut head)?;
    let extension = match Family::detect(&head) {
        Some(Family::Jpeg) => "jpg",
        Some(Family::Png) => "png",
        Some(Family::Bmp) => "bmp",
        _ => return Ok(None),
    };
    let Some(format) = Format::from_extension(extension) else { return Ok(None) };
    let identifier = array_at(entry, 8).map_or(0, u64::from_le_bytes);
    Ok(Some(FoundFile {
        name: format!("thumbnail_{identifier:016x}.{extension}"),
        folder: String::new(),
        kind: format.kind,
        size,
        modified: None,
        modified_is_local: false,
        metadata: Metadata::default(),
        condition: Condition::Good,
        flaw: None,
        verdict: None,
        origin: Origin::Thumbnail,
        mime: format.mime,
        content: Content::Extents(vec![Extent { offset: Some(offset), length: size }]),
    }))
}
