//! Deleted files from exFAT directories: deletion only clears a flag in each entry.

use std::io;

use crate::allocation::Allocation;
use crate::bytes::{array_at, dos_time_ms, index, u16_le, u32_le, u64_le, utf16_le};
use crate::cluster_heap::ClusterHeap;
use crate::content::{Content, ContentReader, Extent};
use crate::formats::Format;
use crate::scan::{Candidate, Progress, Volume};
use crate::source::ReadAt;

const ENTRY_LENGTH: usize = 32;
const IN_USE: u8 = 0x80;
const BITMAP: u8 = 0x81;
const FILE: u8 = 0x05;
const STREAM: u8 = 0x40;
const NAME: u8 = 0x41;
const DIRECTORY_ATTRIBUTE: u16 = 0x10;
const NO_CHAIN: u8 = 0x02;
/// Limit set by the exFAT specification.
const MAX_DIRECTORY_LENGTH: u64 = 256 * 1024 * 1024;
const MAX_DIRECTORIES: usize = 1_000_000;

struct Entry {
    name: String,
    deleted: bool,
    is_directory: bool,
    is_contiguous: bool,
    first_cluster: u32,
    length: u64,
    modified: Option<i64>,
}

struct Directory {
    extents: Vec<Extent>,
    path: String,
    deleted: bool,
}

/// `None` when the volume is not exFAT.
pub fn read(input: &dyn ReadAt, progress: Progress) -> io::Result<Option<Volume>> {
    let mut boot = [0; 512];
    input.read_at(0, &mut boot)?;
    let Some((heap, root)) = read_heap(input, &boot)? else {
        return Ok(None);
    };
    let root_extents = heap.chain(root, MAX_DIRECTORY_LENGTH);
    let root_bytes = read_extents(input, &root_extents)?;
    let Some(allocation) = read_allocation(input, &heap, &root_bytes)? else {
        return Ok(None);
    };

    let (mut candidates, mut live) = (Vec::new(), Vec::new());
    let mut pending =
        vec![Directory { extents: root_extents, path: String::new(), deleted: false }];
    let mut visited = 0;
    while let Some(directory) = pending.pop() {
        visited += 1;
        progress(visited, visited + pending.len() as u64)?;
        let bytes = read_extents(input, &directory.extents)?;
        for entry in parse_entries(&bytes) {
            let deleted = directory.deleted || entry.deleted;
            let extents = entry.extents(&heap, deleted);
            if entry.is_directory {
                if index(visited) + pending.len() < MAX_DIRECTORIES {
                    let path = join(&directory.path, &entry.name);
                    pending.push(Directory { extents, path, deleted });
                }
            } else if let Some(format) = Format::from_name(&entry.name) {
                let files = if deleted { &mut candidates } else { &mut live };
                files.push(Candidate {
                    name: entry.name,
                    folder: directory.path.clone(),
                    format,
                    size: entry.length,
                    modified: entry.modified,
                    content: Content::Extents(extents),
                });
            }
        }
    }
    Ok(Some(Volume { allocation, candidates, live }))
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}\\{name}") }
}

fn read_heap(input: &dyn ReadAt, boot: &[u8]) -> io::Result<Option<(ClusterHeap, u32)>> {
    let Some(((mut heap, root), table_start)) = parse_boot_sector(boot, input.size()) else {
        return Ok(None);
    };
    heap.table = vec![0; index((u64::from(heap.count) + 2) * 4)];
    input.read_at(table_start, &mut heap.table)?;
    Ok(Some((heap, root)))
}

fn parse_boot_sector(boot: &[u8], volume_size: u64) -> Option<((ClusterHeap, u32), u64)> {
    if array_at(boot, 3)? != *b"EXFAT   " {
        return None;
    }
    let (sector_shift, cluster_shift) = (boot[108], boot[109]);
    if !(9..=12).contains(&sector_shift) || sector_shift + cluster_shift.min(26) > 25 {
        return None;
    }
    let cluster_size = 1_u64 << (sector_shift + cluster_shift);
    let start = u64::from(u32_le(boot, 88)?) << sector_shift;
    let available = volume_size.checked_sub(start)? / cluster_size;
    let count = u32_le(boot, 92)?.min(u32::try_from(available).unwrap_or(u32::MAX));
    let table = Vec::new();
    let heap = ClusterHeap { start, cluster_size, count, table, entry_mask: u32::MAX };
    let table_start = u64::from(u32_le(boot, 80)?) << sector_shift;
    Some(((heap, u32_le(boot, 96)?), table_start))
}

fn read_allocation(
    input: &dyn ReadAt,
    heap: &ClusterHeap,
    root: &[u8],
) -> io::Result<Option<Allocation>> {
    let Some(entry) = root.as_chunks::<ENTRY_LENGTH>().0.iter().find(|entry| entry[0] == BITMAP)
    else {
        return Ok(None);
    };
    let cluster_count = u64::from(heap.count);
    let first = u32_le(entry, 20).unwrap_or(0);
    let mut bitmap = read_extents(input, &heap.chain(first, cluster_count.div_ceil(8)))?;
    bitmap.truncate(index(cluster_count.div_ceil(8)));
    Ok(Some(Allocation {
        bitmap,
        cluster_size: heap.cluster_size,
        start: heap.start,
        cluster_count,
    }))
}

pub fn read_extents(input: &dyn ReadAt, extents: &[Extent]) -> io::Result<Vec<u8>> {
    let content = Content::Extents(extents.to_vec());
    let mut bytes = vec![0; index(content.length())];
    ContentReader::new(input, &content, content.length()).read_at(0, &mut bytes)?;
    Ok(bytes)
}

fn parse_entries(bytes: &[u8]) -> Vec<Entry> {
    let (slots, _) = bytes.as_chunks::<ENTRY_LENGTH>();
    let mut entries = Vec::new();
    for (position, slot) in slots.iter().enumerate() {
        if slot[0] == 0 {
            break;
        }
        if slot[0] & !IN_USE == FILE {
            let end = (position + 1 + usize::from(slot[1])).min(slots.len());
            entries.extend(parse_entry(slot, &slots[position + 1..end]));
        }
    }
    entries
}

fn parse_entry(file: &[u8], secondary: &[[u8; ENTRY_LENGTH]]) -> Option<Entry> {
    let (stream, names) = secondary.split_first()?;
    if stream[0] & !IN_USE != STREAM {
        return None;
    }
    let mut encoded = Vec::new();
    for name in names.iter().take_while(|entry| entry[0] & !IN_USE == NAME) {
        encoded.extend_from_slice(&name[2..]);
    }
    let encoded = encoded.get(..usize::from(stream[3]) * 2)?;
    Some(Entry {
        name: utf16_le(encoded),
        deleted: file[0] & IN_USE == 0,
        is_directory: u16_le(file, 4)? & DIRECTORY_ATTRIBUTE != 0,
        is_contiguous: stream[1] & NO_CHAIN != 0,
        first_cluster: u32_le(stream, 20)?,
        length: u64_le(stream, 24)?,
        modified: dos_time_ms(u16_le(file, 14)?, u16_le(file, 12)?)
            .map(|time| time - utc_offset_ms(file[23])),
    })
}

/// The top bit marks a valid offset, stored as a 7-bit signed count of quarter hours.
fn utc_offset_ms(encoded: u8) -> i64 {
    if encoded & 0x80 == 0 {
        return 0;
    }
    i64::from((encoded << 1).cast_signed() >> 1) * 15 * 60 * 1000
}

impl Entry {
    fn extents(&self, heap: &ClusterHeap, deleted: bool) -> Vec<Extent> {
        let limit = if self.is_directory { MAX_DIRECTORY_LENGTH } else { u64::MAX };
        let length = self.length.min(limit);
        if self.is_contiguous {
            return heap.contiguous(self.first_cluster, length);
        }
        let chain = heap.chain(self.first_cluster, length);
        let chained: u64 = chain.iter().map(|extent| extent.length).sum();
        // The chain may have been erased with the file; most files are contiguous.
        if deleted && chained < length {
            return heap.contiguous(self.first_cluster, length);
        }
        chain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_offset_decodes_both_signs() {
        assert_eq!(utc_offset_ms(0), 0);
        assert_eq!(utc_offset_ms(0x80 | 4), 3_600_000);
        assert_eq!(utc_offset_ms(0x80 | 0x7C), -3_600_000);
    }

    #[test]
    fn truncated_entry_sets_are_ignored() {
        let mut bytes = [0; ENTRY_LENGTH * 2];
        bytes[0] = FILE;
        bytes[1] = 200;
        bytes[ENTRY_LENGTH] = STREAM;
        bytes[ENTRY_LENGTH + 3] = 255;
        assert!(parse_entries(&bytes).is_empty());
        assert!(parse_entries(&bytes[..ENTRY_LENGTH]).is_empty());
    }
}
