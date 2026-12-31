//! A deleted file that NTFS compressed, on a volume built here: no fixture tool
//! writes one, and reading a real one needs administrator rights.

use std::error::Error;
use std::fs;

use recovery_core::{
    Condition, ContentReader, Depth, Flaw, FoundFile, ReadAt, ScanEvent, Source, scan,
};

type TestResult = Result<(), Box<dyn Error>>;
/// A file and its content.
type Found = (FoundFile, Vec<u8>);

const CLUSTER: usize = 4096;
const UNIT: usize = 16 * CLUSTER;
const VOLUME_CLUSTERS: usize = 128;
const RECORD: usize = 1024;
const FILE_LENGTH: usize = 4 * UNIT + UNIT / 2;
/// The end was never written.
const INITIALISED: usize = FILE_LENGTH - 5000;

const NAME: u8 = 0x30;
const DATA: u8 = 0x80;
const COMPRESSED: u16 = 1;

/// Extents of the file, as (first cluster, count): a first cluster of zero is a hole.
/// The second unit is stored as it is, and cut by the fragments in two records.
const START: [(i16, u8); 3] = [(20, 2), (0, 14), (40, 5)];
const REST: [(i16, u8); 6] = [(60, 11), (0, 16), (30, 1), (0, 15), (25, 1), (0, 15)];

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn resident(kind: u8, value: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut attribute = vec![0; (24 + value.len()).next_multiple_of(8)];
    attribute[0] = kind;
    let length = u32::try_from(attribute.len())?;
    put(&mut attribute, 4, &length.to_le_bytes());
    put(&mut attribute, 16, &u32::try_from(value.len())?.to_le_bytes());
    attribute[20] = 24;
    put(&mut attribute, 24, value);
    Ok(attribute)
}

fn data(
    flags: u16,
    first_cluster: u64,
    [size, initialised]: [usize; 2],
    extents: &[(i16, u8)],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut attribute = vec![0; 72];
    attribute[0] = DATA;
    attribute[8] = 1;
    put(&mut attribute, 12, &flags.to_le_bytes());
    put(&mut attribute, 16, &first_cluster.to_le_bytes());
    attribute[32] = 72;
    attribute[34] = if flags == COMPRESSED { 4 } else { 0 };
    put(&mut attribute, 48, &u64::try_from(size)?.to_le_bytes());
    put(&mut attribute, 56, &u64::try_from(initialised)?.to_le_bytes());
    let mut previous = 0;
    for (cluster, count) in extents {
        if *cluster == 0 {
            attribute.extend([0x01, *count]);
        } else {
            attribute.extend([0x21, *count]);
            attribute.extend((cluster - previous).to_le_bytes());
            previous = *cluster;
        }
    }
    attribute.push(0);
    attribute.resize(attribute.len().next_multiple_of(8), 0);
    let length = u32::try_from(attribute.len())?;
    put(&mut attribute, 4, &length.to_le_bytes());
    Ok(attribute)
}

fn record(flags: u8, base: u64, attributes: &[Vec<u8>]) -> Vec<u8> {
    let mut record = vec![0; RECORD];
    put(&mut record, 0, b"FILE");
    record[4] = 48;
    record[6] = 3;
    record[16] = 1;
    record[20] = 56;
    record[22] = flags;
    put(&mut record, 32, &base.to_le_bytes());
    let attributes = attributes.concat();
    put(&mut record, 56, &attributes);
    put(&mut record, 56 + attributes.len(), &[0xFF; 4]);
    record
}

fn name(text: &str) -> Vec<u8> {
    let mut value = vec![0; 66];
    // The parent is the root folder.
    value[0] = 5;
    value[6] = 5;
    value[64] = u8::try_from(text.len()).unwrap_or_default();
    value.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    value
}

/// A picture with a compressible unit, one that is not, a blank one, then two more.
fn picture() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = vec![7; FILE_LENGTH];
    let mut noise = 1_u32;
    for byte in &mut bytes[UNIT..2 * UNIT] {
        noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        *byte = noise.to_be_bytes()[1];
    }
    bytes[2 * UNIT..3 * UNIT].fill(0);
    bytes[4 * UNIT..].fill(9);
    bytes[INITIALISED..].fill(0);
    let mut header = [0; 54];
    put(&mut header, 0, b"BM");
    put(&mut header, 2, &u32::try_from(FILE_LENGTH)?.to_le_bytes());
    header[10] = 54;
    header[14] = 40;
    header[18] = 100;
    header[22] = 100;
    header[26] = 1;
    header[28] = 24;
    put(&mut bytes, 0, &header);
    Ok(bytes)
}

/// Encodes chunks of one repeated value, and leaves the others as they are.
fn compress(bytes: &[u8]) -> Vec<u8> {
    let encode = |chunk: &[u8]| {
        if chunk.iter().all(|byte| *byte == chunk[0]) {
            vec![0x03, 0xB0, 0x02, chunk[0], 0xFC, 0x0F]
        } else {
            [&[0xFF, 0x3F], chunk].concat()
        }
    };
    bytes.chunks(4096).flat_map(encode).collect()
}

fn volume(picture: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut disk = vec![0; VOLUME_CLUSTERS * CLUSTER];
    put(&mut disk, 3, b"NTFS    ");
    put(&mut disk, 11, &512_u16.to_le_bytes());
    disk[13] = 8;
    put(&mut disk, 40, &u64::try_from(VOLUME_CLUSTERS * 8)?.to_le_bytes());
    disk[48] = 1;
    // Records of 2 to the power of 10 bytes.
    disk[64] = 246;

    // Only the first 8 clusters are in use.
    let mut bitmap = [0; VOLUME_CLUSTERS / 8];
    bitmap[0] = 0xFF;
    let table = [4 * CLUSTER; 2];
    let start = data(COMPRESSED, 0, [FILE_LENGTH, INITIALISED], &START)?;
    let base = 7 | 1 << 48;
    let records = [
        (0, record(1, 0, &[data(0, 0, table, &[(1, 4)])?])),
        (6, record(1, 0, &[resident(DATA, &bitmap)?])),
        (7, record(0, 0, &[resident(NAME, &name("beach.bmp"))?, start])),
        (8, record(0, base, &[data(COMPRESSED, 21, [0, 0], &REST)?])),
    ];
    for (number, record) in records {
        put(&mut disk, CLUSTER + number * RECORD, &record);
    }

    put(&mut disk, 20 * CLUSTER, &compress(&picture[..UNIT]));
    put(&mut disk, 40 * CLUSTER, &picture[UNIT..UNIT + 5 * CLUSTER]);
    put(&mut disk, 60 * CLUSTER, &picture[UNIT + 5 * CLUSTER..2 * UNIT]);
    put(&mut disk, 30 * CLUSTER, &compress(&picture[3 * UNIT..4 * UNIT]));
    // What lies past the initialised part must never be shown.
    put(&mut disk, 25 * CLUSTER, &compress(&vec![9; UNIT / 2]));
    Ok(disk)
}

/// The files a quick scan of `disk` finds.
fn scan_disk(disk: &[u8]) -> Result<Vec<Found>, Box<dyn Error>> {
    let image = tempfile::NamedTempFile::new()?;
    fs::write(image.path(), disk)?;
    let source = Source::open_image(image.path())?;
    let mut files = Vec::new();
    scan(&source, Depth::Quick, &mut |event| match event {
        ScanEvent::Found(file) => files.push(file),
        ScanEvent::Skipped(count) => assert_eq!(count, 0),
        _ => {}
    })?;
    let read = |file: FoundFile| {
        let mut bytes = vec![1; usize::try_from(file.size)?];
        ContentReader::new(&source, &file.content, file.size).read_at(0, &mut bytes)?;
        Ok((file, bytes))
    };
    files.into_iter().map(read).collect()
}

#[test]
fn a_deleted_compressed_file_is_read_as_it_was() -> TestResult {
    let picture = picture()?;
    let files = scan_disk(&volume(&picture)?)?;
    let [(file, bytes)] = &files[..] else { return Err("one file expected".into()) };
    assert_eq!(
        (file.name.as_str(), file.condition, file.flaw),
        ("beach.bmp", Condition::Good, None)
    );
    assert!(*bytes == picture, "the content differs");
    assert!(!file.modified_is_local);
    let clusters: u64 =
        file.content.places(file.size).iter().map(|place| place.end - place.start).sum();
    assert_eq!(clusters, 20 * u64::try_from(CLUSTER)?);
    Ok(())
}

#[test]
fn a_compressed_unit_lost_makes_the_file_partial() -> TestResult {
    let picture = picture()?;
    let mut disk = volume(&picture)?;
    for damage in [0, 0x55] {
        disk[30 * CLUSTER..31 * CLUSTER].fill(damage);
        let files = scan_disk(&disk)?;
        let [(file, bytes)] = &files[..] else { return Err("one file expected".into()) };
        assert_eq!((file.condition, file.flaw), (Condition::Partial, Some(Flaw::Incomplete)));
        assert!(bytes[..3 * UNIT] == picture[..3 * UNIT], "the start differs");
        assert!(bytes[3 * UNIT..4 * UNIT].iter().all(|byte| *byte == 0));
        assert!(bytes[4 * UNIT..] == picture[4 * UNIT..], "the end differs");
    }
    Ok(())
}
