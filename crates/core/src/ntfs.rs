//! Deleted files from the NTFS master file table, whose records survive deletion.

use std::collections::HashMap;
use std::io;

use crate::allocation::Allocation;
use crate::bytes::{array_at, index, u16_le, u32_le, u64_le, utf16_le};
use crate::content::{Content, ContentReader, Extent, is_valid_unit};
use crate::formats::Format;
use crate::scan::{Candidate, Progress, Volume};
use crate::source::ReadAt;

const RECORD_IN_USE: u16 = 1;
const RECORD_IS_DIRECTORY: u16 = 2;
const REFERENCE_MASK: u64 = 0xFFFF_FFFF_FFFF;

const TABLE_RECORD: u64 = 0;
const ROOT_RECORD: u64 = 5;
const BITMAP_RECORD: u64 = 6;

const STANDARD_INFORMATION: u32 = 0x10;
const FILE_NAME: u32 = 0x30;
const DATA: u32 = 0x80;
const END_OF_ATTRIBUTES: u32 = 0xFFFF_FFFF;

const COMPRESSION_MASK: u16 = 0x00FF;
const LZNT1: u16 = 1;
const ENCRYPTED: u16 = 0x4000;
const DOS_NAMESPACE: u8 = 2;
/// Most parts of a path, file name included.
pub const MAX_DEPTH: usize = 128;
const READ_LENGTH: u64 = 1024 * 1024;

struct Geometry {
    cluster_size: u64,
    record_size: u64,
    table_start: u64,
    cluster_count: u64,
}

#[derive(Clone)]
struct Data {
    size: u64,
    /// Position of these extents in the file; not zero in extension records, where
    /// everything else but the extents is meaningless.
    first_cluster: u64,
    /// Encrypted, or compressed in an unknown way: it cannot be read.
    is_packed: bool,
    content: Content,
}

struct Name {
    text: String,
    parent: u64,
    parent_sequence: u16,
}

struct Record {
    flags: u16,
    sequence: u16,
    /// Record this one extends, or zero.
    base: u64,
    base_sequence: u16,
    name: Option<Name>,
    modified: Option<i64>,
    data: Option<Data>,
}

struct Directory {
    name: Name,
    sequence: u16,
    in_use: bool,
}

struct MediaFile {
    is_deleted: bool,
    record: u64,
    sequence: u16,
    name: Name,
    format: &'static Format,
    modified: Option<i64>,
    /// `None` when all of it is in extension records.
    data: Option<Data>,
}

/// Extents of a file, kept in an extension record.
struct Fragment {
    base_sequence: u16,
    data: Data,
}

/// Fragments by the number of the record they extend, and whether they are in use.
type Fragments = HashMap<(u64, bool), Vec<Fragment>>;

#[derive(Default)]
struct Table {
    directories: HashMap<u64, Directory>,
    /// Original paths of recycled items, by recycle folder and random suffix.
    recycled: HashMap<(u64, String), String>,
    files: Vec<MediaFile>,
    fragments: Fragments,
    bitmap: Option<Data>,
}

/// `None` when the volume is not NTFS.
pub fn read(input: &dyn ReadAt, progress: Progress) -> io::Result<Option<Volume>> {
    let mut boot = [0; 512];
    input.read_at(0, &mut boot)?;
    let Some(geometry) = parse_boot_sector(&boot, input.size()) else {
        return Ok(None);
    };
    let Some(mut table) = read_table(input, &geometry, progress)? else {
        return Ok(None);
    };
    let Some(allocation) = read_allocation(input, &geometry, &mut table)? else {
        return Ok(None);
    };
    let files = std::mem::take(&mut table.files);
    let (deleted, live): (Vec<_>, Vec<_>) = files.into_iter().partition(|file| file.is_deleted);
    let (candidates, skipped) = table.candidates(deleted, &geometry);
    let (live, _) = table.candidates(live, &geometry);
    Ok(Some(Volume { allocation, candidates, live, skipped }))
}

/// How the volume is filled, without reading its whole file table.
pub fn read_allocation_only(input: &dyn ReadAt) -> io::Result<Option<Allocation>> {
    let mut boot = [0; 512];
    input.read_at(0, &mut boot)?;
    let Some(geometry) = parse_boot_sector(&boot, input.size()) else { return Ok(None) };
    let mut record = vec![0; index(geometry.record_size)];
    input.read_at(geometry.table_start + BITMAP_RECORD * geometry.record_size, &mut record)?;
    let bitmap = parse_record(&mut record, &geometry).and_then(|record| record.data);
    let is_whole = |data: &Data| data.content.length() >= geometry.cluster_count.div_ceil(8);
    let mut table = Table { bitmap: bitmap.filter(is_whole), ..Table::default() };
    read_allocation(input, &geometry, &mut table)
}

fn parse_boot_sector(boot: &[u8], volume_size: u64) -> Option<Geometry> {
    if array_at(boot, 3)? != *b"NTFS    " {
        return None;
    }
    let sector_size = u64::from(u16_le(boot, 11)?);
    // Above 128 the byte is a negative power of two, for clusters over 64 KiB.
    let sectors_per_cluster = match boot[13] {
        count @ 0..=128 => u64::from(count),
        exponent => 1 << (256 - u32::from(exponent)).min(16),
    };
    let cluster_size = sector_size * sectors_per_cluster;
    let record_size = match boot[64].cast_signed() {
        clusters @ 0.. => u64::from(clusters.unsigned_abs()) * cluster_size,
        exponent => 1 << exponent.unsigned_abs().min(16),
    };
    let table_start = u64_le(boot, 48)?.checked_mul(cluster_size)?;
    let valid = (512..=4096).contains(&sector_size)
        && cluster_size.is_power_of_two()
        && record_size.is_power_of_two()
        && (512..=65_536).contains(&record_size)
        && table_start < volume_size;
    let total = u64_le(boot, 40)?.checked_mul(sector_size)?.min(volume_size);
    valid.then(|| Geometry {
        cluster_size,
        record_size,
        table_start,
        cluster_count: total / cluster_size,
    })
}

fn read_table(
    input: &dyn ReadAt,
    geometry: &Geometry,
    progress: Progress,
) -> io::Result<Option<Table>> {
    let mut first = vec![0; index(geometry.record_size)];
    input.read_at(geometry.table_start, &mut first)?;
    let Some(Data { content: Content::Extents(mut extents), .. }) =
        parse_record(&mut first, geometry).and_then(|record| record.data)
    else {
        return Ok(None);
    };

    let mut table = Table::default();
    let mut position = 0;
    loop {
        let content = Content::Extents(extents.clone());
        let total = content.length();
        let reader = ContentReader::new(input, &content, total);
        while position < total {
            let mut buffer = vec![0; index(READ_LENGTH.min(total - position))];
            reader.read_at(position, &mut buffer)?;
            for bytes in buffer.chunks_exact_mut(index(geometry.record_size)) {
                if let Some(record) = parse_record(bytes, geometry) {
                    table.add(position / geometry.record_size, record);
                }
                position += geometry.record_size;
            }
            progress(position.min(total), total)?;
            if (total - position.min(total)) < geometry.record_size {
                position = total;
            }
        }
        // A fragmented table lists its later extents in records found on the way.
        let fragments = table.fragments.get(&(TABLE_RECORD, true));
        append_fragments(&mut extents, fragments.into_iter().flatten(), geometry);
        if Content::Extents(extents.clone()).length() == total {
            return Ok(Some(table));
        }
    }
}

fn read_allocation(
    input: &dyn ReadAt,
    geometry: &Geometry,
    table: &mut Table,
) -> io::Result<Option<Allocation>> {
    let Some(Data { mut content, .. }) = table.bitmap.take() else {
        return Ok(None);
    };
    if let Some(extents) = content.extents_mut() {
        let fragments = table.fragments.get(&(BITMAP_RECORD, true));
        append_fragments(extents, fragments.into_iter().flatten(), geometry);
    }
    let mut bitmap = vec![0; index(geometry.cluster_count.div_ceil(8))];
    ContentReader::new(input, &content, bitmap.len() as u64).read_at(0, &mut bitmap)?;
    Ok(Some(Allocation {
        bitmap,
        cluster_size: geometry.cluster_size,
        start: 0,
        cluster_count: geometry.cluster_count,
    }))
}

/// Appends the fragments that directly follow `extents`, stopping at a gap.
fn append_fragments<'a>(
    extents: &mut Vec<Extent>,
    fragments: impl Iterator<Item = &'a Fragment>,
    geometry: &Geometry,
) {
    let mut length: u64 = extents.iter().map(|extent| extent.length).sum();
    let mut sorted: Vec<&Fragment> = fragments.collect();
    sorted.sort_by_key(|fragment| fragment.data.first_cluster);
    for Fragment { data, .. } in sorted {
        let following = data.content.length();
        if data.first_cluster.checked_mul(geometry.cluster_size) == Some(length)
            && let Some(longer) = length.checked_add(following)
        {
            extents.extend(data.content.extents());
            length = longer;
        }
    }
}

impl Table {
    fn add(&mut self, number: u64, record: Record) {
        let in_use = record.flags & RECORD_IN_USE != 0;
        if record.base != 0 || (number != TABLE_RECORD && record.is_table_extension()) {
            self.add_fragment(record, in_use);
            return;
        }
        if number == BITMAP_RECORD {
            self.bitmap = record.data.filter(|data| !data.is_packed);
            return;
        }
        let Some(name) = record.name else { return };
        if record.flags & RECORD_IS_DIRECTORY != 0 {
            let directory = Directory { name, sequence: record.sequence, in_use };
            self.directories.insert(number, directory);
            return;
        }
        if let Some(suffix) = name.text.strip_prefix("$I")
            && let Some(Data { content: Content::Resident(bytes), .. }) = &record.data
            && let Some(path) = original_path(bytes)
        {
            self.recycled.insert((name.parent, suffix.to_owned()), path);
            return;
        }
        if let Some(format) = Format::from_name(&name.text) {
            self.files.push(MediaFile {
                is_deleted: !in_use,
                record: number,
                sequence: record.sequence,
                name,
                format,
                modified: record.modified,
                data: record.data,
            });
        }
    }

    fn add_fragment(&mut self, record: Record, in_use: bool) {
        let base_sequence = record.base_sequence;
        if let Some(data) = record.data
            && !matches!(data.content, Content::Resident(_))
        {
            let fragments = self.fragments.entry((record.base, in_use)).or_default();
            fragments.push(Fragment { base_sequence, data });
        }
    }

    /// The readable files, and how many others are encrypted.
    fn candidates(&self, files: Vec<MediaFile>, geometry: &Geometry) -> (Vec<Candidate>, u64) {
        let mut candidates = Vec::new();
        let mut skipped = 0;
        for mut file in files {
            match self.take_data(&mut file, geometry) {
                Some(data) if data.is_packed => skipped += u64::from(data.size > 0),
                Some(data) => candidates.push(self.candidate(&file, data)),
                None => {}
            }
        }
        (candidates, skipped)
    }

    /// The content of `file` up to its first missing fragment; `None` without its start.
    fn take_data(&self, file: &mut MediaFile, geometry: &Geometry) -> Option<Data> {
        let fragments = self.fragments_of(file);
        let own = file.data.take().filter(|data| data.first_cluster == 0);
        let mut data = own.or_else(|| {
            let start = fragments.iter().find(|fragment| fragment.data.first_cluster == 0)?;
            Some(start.data.clone())
        })?;
        if let Some(extents) = data.content.extents_mut() {
            append_fragments(extents, fragments.into_iter(), geometry);
        }
        Some(data)
    }

    /// Leaves out fragments of earlier files that had the same record.
    fn fragments_of(&self, file: &MediaFile) -> Vec<&Fragment> {
        let is_own = |fragment: &&Fragment| {
            // Deleting a file increments its sequence number.
            let before_deletion = fragment.base_sequence.wrapping_add(u16::from(file.is_deleted));
            file.sequence == fragment.base_sequence || file.sequence == before_deletion
        };
        let fragments = self.fragments.get(&(file.record, !file.is_deleted));
        fragments.into_iter().flatten().filter(is_own).collect()
    }

    fn candidate(&self, file: &MediaFile, data: Data) -> Candidate {
        let path = self.path(&file.name);
        let (folder, name) = path.rsplit_once('\\').unwrap_or(("", &path));
        Candidate {
            name: name.to_owned(),
            folder: folder.to_owned(),
            format: file.format,
            size: data.size,
            modified: file.modified,
            modified_is_local: false,
            content: data.content,
        }
    }

    /// Path without the drive. It stops early where a parent folder was reused.
    fn path(&self, name: &Name) -> String {
        let mut parts = Vec::new();
        let mut current = name;
        while parts.len() < MAX_DEPTH {
            if let Some(original) = self.original_path_of(current) {
                parts.push(original);
                break;
            }
            parts.push(current.text.as_str());
            if current.parent == ROOT_RECORD {
                break;
            }
            let Some(directory) = self.directories.get(&current.parent) else { break };
            // Deleting a folder increments its sequence number.
            let expected = current.parent_sequence.wrapping_add(u16::from(!directory.in_use));
            if directory.sequence != expected && directory.sequence != current.parent_sequence {
                break;
            }
            current = &directory.name;
        }
        parts.reverse();
        parts.join("\\")
    }

    fn original_path_of(&self, name: &Name) -> Option<&str> {
        let suffix = name.text.strip_prefix("$R")?;
        self.recycled.get(&(name.parent, suffix.to_owned())).map(String::as_str)
    }
}

impl Record {
    /// Extensions of record 0 have a zero base number but a non-zero position.
    fn is_table_extension(&self) -> bool {
        self.name.is_none() && self.data.as_ref().is_some_and(|data| data.first_cluster > 0)
    }
}

/// Reads the path from a `$I` recycle bin file, without its drive letter.
fn original_path(bytes: &[u8]) -> Option<String> {
    let encoded = match u64_le(bytes, 0)? {
        1 => bytes.get(24..)?,
        2 => {
            let length = index(u64::from(u32_le(bytes, 24)?)).checked_mul(2)?;
            bytes.get(28..28_usize.checked_add(length)?)?
        }
        _ => return None,
    };
    let text = utf16_le(encoded);
    let path = text.split('\0').next()?;
    let (_, path) = path.split_once(":\\")?;
    (!path.is_empty()).then(|| path.to_owned())
}

fn parse_record(record: &mut [u8], geometry: &Geometry) -> Option<Record> {
    if !record.starts_with(b"FILE") {
        return None;
    }
    restore_sector_ends(record)?;
    let base = u64_le(record, 32)?;
    let mut parsed = Record {
        flags: u16_le(record, 22)?,
        sequence: u16_le(record, 16)?,
        base: base & REFERENCE_MASK,
        base_sequence: u16::try_from(base >> 48).ok()?,
        name: None,
        modified: None,
        data: None,
    };
    let mut position = usize::from(u16_le(record, 20)?);
    while let Some(kind) = u32_le(record, position).filter(|kind| *kind != END_OF_ATTRIBUTES) {
        let length = index(u64::from(u32_le(record, position + 4)?));
        let Some(attribute) = record.get(position..position.checked_add(length)?) else { break };
        if length < 24 {
            break;
        }
        parsed.read_attribute(kind, attribute, geometry);
        position += length;
    }
    Some(parsed)
}

/// NTFS replaces the last two bytes of each sector with a check value.
fn restore_sector_ends(record: &mut [u8]) -> Option<()> {
    let array = usize::from(u16_le(record, 4)?);
    let count = usize::from(u16_le(record, 6)?);
    let check = array_at::<2>(record, array)?;
    for sector in 1..count {
        let original = array_at::<2>(record, array + sector * 2)?;
        let end = record.get_mut(sector * 512 - 2..sector * 512)?;
        if end != check {
            return None;
        }
        end.copy_from_slice(&original);
    }
    Some(())
}

impl Record {
    fn read_attribute(&mut self, kind: u32, attribute: &[u8], geometry: &Geometry) {
        let is_unnamed = attribute[9] == 0;
        match kind {
            STANDARD_INFORMATION => {
                self.modified = resident_value(attribute)
                    .and_then(|value| u64_le(value, 8))
                    .and_then(|time| i64::try_from(time / 10_000).ok())
                    .map(|milliseconds| milliseconds - 11_644_473_600_000);
            }
            FILE_NAME => {
                let is_short = |value: &[u8]| value.get(65) == Some(&DOS_NAMESPACE);
                if let Some(value) = resident_value(attribute)
                    && (self.name.is_none() || !is_short(value))
                {
                    self.name = parse_name(value).or(self.name.take());
                }
            }
            DATA if is_unnamed && self.data.is_none() => {
                self.data = parse_data(attribute, geometry);
            }
            _ => {}
        }
    }
}

fn resident_value(attribute: &[u8]) -> Option<&[u8]> {
    if attribute[8] != 0 {
        return None;
    }
    let length = index(u64::from(u32_le(attribute, 16)?));
    let start = usize::from(u16_le(attribute, 20)?);
    attribute.get(start..start.checked_add(length)?)
}

fn parse_name(value: &[u8]) -> Option<Name> {
    let reference = u64_le(value, 0)?;
    let length = usize::from(*value.get(64)?) * 2;
    Some(Name {
        text: utf16_le(value.get(66..66 + length)?),
        parent: reference & REFERENCE_MASK,
        parent_sequence: u16::try_from(reference >> 48).ok()?,
    })
}

fn parse_data(attribute: &[u8], geometry: &Geometry) -> Option<Data> {
    let flags = u16_le(attribute, 12)?;
    let is_encrypted = flags & ENCRYPTED != 0;
    if let Some(value) = resident_value(attribute) {
        let size = value.len() as u64;
        let content = Content::Resident(value.to_vec());
        return Some(Data { size, first_cluster: 0, is_packed: is_encrypted, content });
    }
    let runs = attribute.get(usize::from(u16_le(attribute, 32)?)..)?;
    let extents = if is_encrypted { Vec::new() } else { parse_runs(runs, geometry)? };
    let compression = flags & COMPRESSION_MASK;
    let unit = compression_unit(attribute, geometry).filter(|_| compression == LZNT1);
    let content = match unit {
        Some(unit) => Content::Compressed { unit, initialised: u64_le(attribute, 56)?, extents },
        None => Content::Extents(extents),
    };
    Some(Data {
        size: u64_le(attribute, 48)?,
        first_cluster: u64_le(attribute, 16)?,
        is_packed: is_encrypted || (compression != 0 && unit.is_none()),
        content,
    })
}

/// Stored as a power of two of clusters; zero when there is none.
fn compression_unit(attribute: &[u8], geometry: &Geometry) -> Option<u64> {
    let exponent = attribute.get(34).copied().filter(|exponent| (1..=16).contains(exponent))?;
    geometry.cluster_size.checked_mul(1 << exponent).filter(|unit| is_valid_unit(*unit))
}

/// Decodes (length, relative position) pairs; `None` if any leaves the volume.
fn parse_runs(runs: &[u8], geometry: &Geometry) -> Option<Vec<Extent>> {
    let mut extents = Vec::new();
    let mut position = 0;
    let mut cluster = 0_i64;
    while let Some(header) = runs.get(position).copied().filter(|header| *header != 0) {
        let length_size = usize::from(header & 0x0F);
        let offset_size = usize::from(header >> 4);
        let offset_at = position + 1 + length_size;
        let count = u64::try_from(signed(runs.get(position + 1..offset_at)?)?).ok()?;
        if count > geometry.cluster_count {
            return None;
        }
        let offset = if offset_size == 0 {
            None
        } else {
            cluster =
                cluster.checked_add(signed(runs.get(offset_at..offset_at + offset_size)?)?)?;
            let first = u64::try_from(cluster).ok()?;
            if first.checked_add(count)? > geometry.cluster_count {
                return None;
            }
            Some(first * geometry.cluster_size)
        };
        extents.push(Extent { offset, length: count * geometry.cluster_size });
        position = offset_at + offset_size;
    }
    Some(extents)
}

/// Little-endian signed integer of 1 to 8 bytes.
fn signed(bytes: &[u8]) -> Option<i64> {
    let last = *bytes.last()?;
    let mut extended = [if last & 0x80 == 0 { 0 } else { 0xFF }; 8];
    extended.get_mut(..bytes.len())?.copy_from_slice(bytes);
    Some(i64::from_le_bytes(extended))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEOMETRY: Geometry =
        Geometry { cluster_size: 4096, record_size: 1024, table_start: 0, cluster_count: 1000 };

    #[test]
    fn runs_decode_relative_backward_and_sparse_extents() {
        let runs = [0x21, 0x02, 0x64, 0x00, 0x11, 0x01, 0xF6, 0x01, 0x03, 0x00];
        let extent =
            |cluster: u64, count| Extent { offset: Some(cluster * 4096), length: count * 4096_u64 };
        let expected =
            vec![extent(100, 2), extent(90, 1), Extent { offset: None, length: 3 * 4096 }];
        assert_eq!(parse_runs(&runs, &GEOMETRY), Some(expected));
    }

    #[test]
    fn runs_outside_the_volume_are_rejected() {
        assert_eq!(parse_runs(&[0x21, 0x02, 0xE7, 0x03], &GEOMETRY), None);
        assert_eq!(parse_runs(&[0x11, 0x01, 0xFF], &GEOMETRY), None);
        assert_eq!(parse_runs(&[0x88, 0x01], &GEOMETRY), None);
    }

    #[test]
    fn only_content_that_cannot_be_read_is_packed() {
        // Resident or not, flags, power of the compression unit.
        let cases = [
            ([0, 0, 0], None, false),
            ([0, 1, 0], None, false),
            ([1, 0, 0], None, false),
            ([1, 1, 4], Some(65_536), false),
            ([1, 1, 0], None, true),
            ([1, 1, 63], None, true),
            ([1, 2, 4], None, true),
        ];
        for ([non_resident, flags, exponent], expected, is_packed) in cases {
            let mut attribute = [0; 80];
            attribute[8] = non_resident;
            attribute[12] = flags;
            attribute[34] = exponent;
            attribute[if non_resident == 0 { 20 } else { 32 }] = 72;
            let Some(data) = parse_data(&attribute, &GEOMETRY) else { panic!("no data") };
            let unit = match data.content {
                Content::Compressed { unit, .. } => Some(unit),
                _ => None,
            };
            assert_eq!((unit, data.is_packed), (expected, is_packed), "{flags} {exponent}");
            attribute[13] = 0x40;
            assert!(parse_data(&attribute, &GEOMETRY).is_some_and(|data| data.is_packed));
        }
    }

    fn recycle_file(path: &str) -> Vec<u8> {
        let units: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut bytes = vec![0; 24];
        bytes[0] = 2;
        bytes.extend(u32::try_from(units.len()).unwrap_or(0).to_le_bytes());
        bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        bytes
    }

    #[test]
    fn recycled_files_get_their_original_path_back() {
        const BIN: u64 = 40;
        let mut table = Table::default();
        let Some(path) = original_path(&recycle_file(r"D:\Photos\Été")) else {
            panic!("the path should be readable");
        };
        table.recycled.insert((BIN, "ABC123".to_owned()), path);
        let name = |text: &str, parent| Name { text: text.to_owned(), parent, parent_sequence: 1 };
        let folder = Directory { name: name("$RABC123", BIN), sequence: 2, in_use: false };
        table.directories.insert(41, folder);

        assert_eq!(table.path(&name("plage.jpg", 41)), r"Photos\Été\plage.jpg");
        assert_eq!(table.path(&name("$RZZZ.jpg", BIN)), "$RZZZ.jpg");
    }

    #[test]
    fn damaged_recycle_files_are_ignored() {
        assert_eq!(original_path(&[]), None);
        assert_eq!(original_path(&[2; 40]), None);
        let mut truncated = recycle_file(r"D:\a.jpg");
        truncated.truncate(30);
        assert_eq!(original_path(&truncated), None);
    }

    const RECORD: u64 = 50;

    fn record(flags: u16, name: Option<&str>, data: Option<Data>) -> Record {
        let name = name.map(|text| Name {
            text: text.to_owned(),
            parent: ROOT_RECORD,
            parent_sequence: 5,
        });
        Record { flags, sequence: 4, base: 0, base_sequence: 0, name, modified: None, data }
    }

    fn data(first_cluster: u64, count: u64, is_packed: bool) -> Data {
        let extent =
            Extent { offset: Some((100 + first_cluster * 2) * 4096), length: count * 4096 };
        let content = Content::Extents(vec![extent]);
        Data { size: 5 * 4096, first_cluster, is_packed, content }
    }

    /// The table of one file whose data is all in extension records.
    fn table_of_fragments(flags: u16, base_sequence: u16, fragments: Vec<Data>) -> Table {
        let mut table = Table::default();
        table.add(RECORD, record(flags, Some("a.jpg"), None));
        for (number, data) in (RECORD + 1..).zip(fragments) {
            let extension = record(flags, None, Some(data));
            table.add(number, Record { base: RECORD, base_sequence, ..extension });
        }
        table
    }

    fn list(mut table: Table) -> (Vec<(u64, u64)>, u64) {
        let files = std::mem::take(&mut table.files);
        let (candidates, skipped) = table.candidates(files, &GEOMETRY);
        let sizes = candidates.iter().map(|file| (file.size / 4096, file.content.length() / 4096));
        (sizes.collect(), skipped)
    }

    #[test]
    fn files_kept_whole_in_extension_records_are_listed() {
        for (flags, base_sequence) in [(RECORD_IN_USE, 4), (0, 3), (0, 4)] {
            let fragments = vec![data(2, 3, false), data(0, 2, false)];
            let table = table_of_fragments(flags, base_sequence, fragments);
            assert_eq!(list(table), (vec![(5, 5)], 0));
        }
    }

    #[test]
    fn missing_fragments_leave_a_short_file_or_none() {
        let middle = vec![data(0, 1, false), data(2, 3, false)];
        assert_eq!(list(table_of_fragments(0, 3, middle)), (vec![(5, 1)], 0));
        let start = vec![data(2, 3, false)];
        assert_eq!(list(table_of_fragments(0, 3, start)), (vec![], 0));
    }

    #[test]
    fn fragments_of_an_earlier_file_are_ignored() {
        assert_eq!(list(table_of_fragments(0, 2, vec![data(0, 5, false)])), (vec![], 0));
        assert_eq!(list(table_of_fragments(1, 3, vec![data(0, 5, false)])), (vec![], 0));
    }

    #[test]
    fn packed_media_is_counted_but_not_listed() {
        let mut table = table_of_fragments(0, 3, vec![data(0, 5, true)]);
        table.add(60, record(0, Some("b.mp4"), Some(data(0, 5, true))));
        table.add(61, record(0, Some("notes.txt"), Some(data(0, 5, true))));
        table.add(62, record(0, Some("c.png"), Some(data(0, 5, false))));
        assert_eq!(list(table), (vec![(5, 5)], 2));
    }

    #[test]
    fn a_reused_parent_folder_is_not_trusted() {
        let mut table = Table::default();
        let name = |text: &str, parent| Name { text: text.to_owned(), parent, parent_sequence: 1 };
        let folder = Directory { name: name("Other", ROOT_RECORD), sequence: 5, in_use: true };
        table.directories.insert(41, folder);
        assert_eq!(table.path(&name("a.jpg", 41)), "a.jpg");
    }

    #[test]
    fn a_record_with_a_torn_sector_is_rejected() {
        let mut record = vec![0; 1024];
        record[..4].copy_from_slice(b"FILE");
        record[4] = 48;
        record[6] = 3;
        record[48] = 7;
        assert!(parse_record(&mut record, &GEOMETRY).is_none());
    }
}
