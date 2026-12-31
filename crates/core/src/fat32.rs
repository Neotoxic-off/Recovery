//! Deleted files from FAT32 directories. Deletion erases the first letter of the
//! short name and the cluster chain, so files are assumed to be contiguous.

use std::collections::HashSet;
use std::io;

use crate::allocation::Allocation;
use crate::bytes::{array_at, dos_time_ms, index, u16_le, u32_le, utf16_le};
use crate::cluster_heap::ClusterHeap;
use crate::content::{Content, Extent};
use crate::exfat::{is_too_deep, join, read_extents};
use crate::formats::{Family, Format, HEAD_LENGTH};
use crate::scan::{Candidate, Progress, Volume};
use crate::source::ReadAt;

const ENTRY_LENGTH: usize = 32;
const DELETED: u8 = 0xE5;
const LONG_NAME: u8 = 0x0F;
const VOLUME_LABEL: u8 = 0x08;
const DIRECTORY: u8 = 0x10;
/// Byte ranges of the 13 UTF-16 characters held by a long-name entry.
const NAME_PARTS: [std::ops::Range<usize>; 3] = [1..11, 14..26, 28..32];
/// Limit set by the FAT specification.
const MAX_DIRECTORY_LENGTH: u64 = 65_536 * 32;
const MAX_DIRECTORIES: usize = 1_000_000;

struct Entry {
    name: String,
    deleted: bool,
    is_directory: bool,
    first_cluster: u32,
    size: u32,
    modified: Option<i64>,
}

struct Directory {
    first_cluster: u32,
    path: String,
    deleted: bool,
}

struct Reader<'a> {
    input: &'a dyn ReadAt,
    heap: ClusterHeap,
    allocation: Allocation,
}

/// `None` when the volume is not FAT32.
pub fn read(input: &dyn ReadAt, progress: Progress) -> io::Result<Option<Volume>> {
    let mut boot = [0; 512];
    input.read_at(0, &mut boot)?;
    let Some((mut heap, root, table_start)) = parse_boot_sector(&boot, input.size()) else {
        return Ok(None);
    };
    heap.table = vec![0; index((u64::from(heap.count) + 2) * 4)];
    input.read_at(table_start, &mut heap.table)?;
    let allocation = allocation(&heap);
    let reader = Reader { input, heap, allocation };

    let (mut candidates, mut live) = (Vec::new(), Vec::new());
    let mut pending = vec![Directory { first_cluster: root, path: String::new(), deleted: false }];
    let mut clusters = HashSet::new();
    let mut visited = 0;
    while let Some(directory) = pending.pop() {
        visited += 1;
        progress(visited, visited + pending.len() as u64)?;
        let Some(cluster) = reader.find_directory(&directory)? else { continue };
        if !clusters.insert(cluster) {
            continue;
        }
        let bytes = read_extents(input, &reader.directory_extents(cluster, directory.deleted))?;
        for entry in parse_entries(&bytes) {
            let deleted = directory.deleted || entry.deleted;
            if entry.is_directory {
                let path = join(&directory.path, &entry.name);
                let has_room = index(visited) + pending.len() < MAX_DIRECTORIES;
                if has_room && !is_too_deep(&path) {
                    pending.push(Directory { first_cluster: entry.first_cluster, path, deleted });
                }
            } else if let Some(format) = Format::from_name(&entry.name) {
                let extents = if deleted {
                    reader.file(&entry, format)?
                } else {
                    reader.heap.chain(entry.first_cluster, entry.size.into())
                };
                let files = if deleted { &mut candidates } else { &mut live };
                files.push(Candidate {
                    name: entry.name,
                    folder: directory.path.clone(),
                    format,
                    size: u64::from(entry.size),
                    modified: entry.modified,
                    modified_is_local: true,
                    content: Content::Extents(extents),
                });
            }
        }
    }
    Ok(Some(Volume { allocation: reader.allocation, candidates, live, skipped: 0 }))
}

fn parse_boot_sector(boot: &[u8], volume_size: u64) -> Option<(ClusterHeap, u32, u64)> {
    if array_at(boot, 82)? != *b"FAT32   " {
        return None;
    }
    let sector_size = u64::from(u16_le(boot, 11)?);
    let cluster_size = sector_size * u64::from(boot[13]);
    if !(512..=4096).contains(&sector_size) || !cluster_size.is_power_of_two() {
        return None;
    }
    let table_start = u64::from(u16_le(boot, 14)?) * sector_size;
    let table_length = u64::from(u32_le(boot, 36)?) * sector_size;
    let start = table_start + u64::from(boot[16]) * table_length;
    // Volumes under 65536 sectors may store their size in the older 16-bit field.
    let sectors = match u16_le(boot, 19)? {
        0 => u32_le(boot, 32)?,
        sectors => u32::from(sectors),
    };
    let total = (u64::from(sectors) * sector_size).min(volume_size);
    let count = (total.checked_sub(start)? / cluster_size).min(table_length / 4);
    let heap = ClusterHeap {
        start,
        cluster_size,
        count: u32::try_from(count).ok()?,
        table: Vec::new(),
        entry_mask: 0x0FFF_FFFF,
    };
    Some((heap, u32_le(boot, 44)?, table_start))
}

fn allocation(heap: &ClusterHeap) -> Allocation {
    let mut bitmap = vec![0; index(u64::from(heap.count).div_ceil(8))];
    for position in 0..heap.count {
        if heap.table_entry(position + 2) != 0 {
            bitmap[index(u64::from(position / 8))] |= 1 << (position % 8);
        }
    }
    Allocation {
        bitmap,
        cluster_size: heap.cluster_size,
        start: heap.start,
        cluster_count: u64::from(heap.count),
    }
}

impl Reader<'_> {
    fn find_directory(&self, directory: &Directory) -> io::Result<Option<u32>> {
        if !directory.deleted {
            return Ok(Some(directory.first_cluster));
        }
        // A folder starts with an entry for itself that still has its full position.
        for cluster in self.possible_clusters(directory.first_cluster) {
            let Some(offset) = self.heap.offset(cluster) else { continue };
            let mut entry = [0; ENTRY_LENGTH];
            self.input.read_at(offset, &mut entry)?;
            if entry.starts_with(b".       ") && entry_cluster(&entry) == Some(cluster) {
                return Ok(Some(cluster));
            }
        }
        Ok(None)
    }

    fn directory_extents(&self, cluster: u32, deleted: bool) -> Vec<Extent> {
        if deleted {
            self.free_run(cluster)
        } else {
            self.heap.chain(cluster, MAX_DIRECTORY_LENGTH)
        }
    }

    fn file(&self, entry: &Entry, format: &Format) -> io::Result<Vec<Extent>> {
        let extents = |cluster| self.heap.contiguous(cluster, u64::from(entry.size));
        let mut matching = Vec::new();
        for cluster in self.possible_clusters(entry.first_cluster) {
            let Some(offset) = self.heap.offset(cluster) else { continue };
            let mut head = [0; HEAD_LENGTH];
            self.input.read_at(offset, &mut head)?;
            let family = Family::detect(&head);
            if family.is_some() && family == format.family {
                if cluster == entry.first_cluster {
                    return Ok(extents(cluster));
                }
                matching.push(cluster);
            }
        }
        // Several matches: guessing could return someone else's photo.
        Ok(match matching[..] {
            [only] => extents(only),
            _ => extents(entry.first_cluster),
        })
    }

    /// Windows erases the upper half of the cluster number when deleting, so
    /// every free cluster with the same lower half is a possible start.
    fn possible_clusters(&self, first: u32) -> impl Iterator<Item = u32> {
        let last = self.heap.count + 1;
        let guesses = (first..=last).step_by(0x1_0000).skip(1).filter(move |_| first < 0x1_0000);
        std::iter::once(first).chain(guesses).filter(|cluster| self.is_free(*cluster))
    }

    fn is_free(&self, cluster: u32) -> bool {
        self.heap.contains(cluster) && self.heap.table_entry(cluster) == 0
    }

    fn free_run(&self, first: u32) -> Vec<Extent> {
        let limit =
            u32::try_from(MAX_DIRECTORY_LENGTH / self.heap.cluster_size).unwrap_or(1).max(1);
        let count =
            (first..first.saturating_add(limit)).take_while(|next| self.is_free(*next)).count();
        self.heap.contiguous(first, count as u64 * self.heap.cluster_size)
    }
}

fn entry_cluster(entry: &[u8]) -> Option<u32> {
    Some(u32::from(u16_le(entry, 20)?) << 16 | u32::from(u16_le(entry, 26)?))
}

fn parse_entries(bytes: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    // Long names come in pieces before their entry, last piece first.
    let mut long_name: Vec<&[u8]> = Vec::new();
    for slot in bytes.as_chunks::<ENTRY_LENGTH>().0 {
        let attributes = slot[11];
        if slot[0] == 0 || attributes & 0xC0 != 0 {
            break;
        }
        if attributes == LONG_NAME {
            if long_name.last().is_some_and(|previous| previous[13] != slot[13]) {
                long_name.clear();
            }
            long_name.push(slot);
            continue;
        }
        let pieces = std::mem::take(&mut long_name);
        if slot[0] != b'.' && attributes & VOLUME_LABEL == 0 {
            entries.extend(parse_entry(slot, &pieces));
        }
    }
    entries
}

fn parse_entry(slot: &[u8], long_name: &[&[u8]]) -> Option<Entry> {
    let name = if long_name.is_empty() { short_name(slot) } else { join_long_name(long_name) };
    Some(Entry {
        name,
        deleted: slot[0] == DELETED,
        is_directory: slot[11] & DIRECTORY != 0,
        first_cluster: entry_cluster(slot)?,
        size: u32_le(slot, 28)?,
        modified: dos_time_ms(u16_le(slot, 24)?, u16_le(slot, 22)?),
    })
}

fn join_long_name(pieces: &[&[u8]]) -> String {
    let mut encoded = Vec::new();
    for piece in pieces.iter().rev() {
        for part in NAME_PARTS {
            encoded.extend_from_slice(&piece[part]);
        }
    }
    let text = utf16_le(&encoded);
    text.split('\0').next().unwrap_or_default().to_owned()
}

fn short_name(slot: &[u8]) -> String {
    let mut stem = String::from_utf8_lossy(&slot[..8]).trim_end().to_owned();
    if slot[0] == DELETED {
        stem = format!("_{}", String::from_utf8_lossy(&slot[1..8]).trim_end());
    }
    let extension = String::from_utf8_lossy(&slot[8..11]).trim_end().to_owned();
    if extension.is_empty() { stem } else { format!("{stem}.{extension}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_short_names_mark_the_lost_letter() {
        let mut slot = [0; ENTRY_LENGTH];
        slot[..11].copy_from_slice(b"\xE5MG_01  JPG");
        slot[11] = 0x20;
        let entries = parse_entries(&slot);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "_MG_01.JPG");
        assert!(entries[0].deleted);
    }

    #[test]
    fn blank_and_garbage_directories_have_no_entries() {
        assert!(parse_entries(&[0; 64]).is_empty());
        assert!(parse_entries(&[0xFF; 64]).is_empty());
        assert!(parse_entries(&[1; 10]).is_empty());
    }
}
