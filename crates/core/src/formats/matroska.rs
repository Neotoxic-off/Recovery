use std::io;

use super::Measured;
use super::window::Window;

const SEGMENT: u32 = 0x1853_8067;
const CLUSTER: u32 = 0x1F43_B675;
/// Elements found directly in a segment or a cluster.
const KNOWN_ELEMENTS: [u32; 17] = [
    CLUSTER,
    0x114D_9B74, // SeekHead
    0x1549_A966, // Info
    0x1654_AE6B, // Tracks
    0x1C53_BB6B, // Cues
    0x1941_A469, // Attachments
    0x1043_A770, // Chapters
    0x1254_C367, // Tags
    0xEC,        // Void
    0xBF,        // CRC-32
    0xE7,        // Timestamp
    0xA3,        // SimpleBlock
    0xA0,        // BlockGroup
    0xA7,        // Position
    0xAB,        // PrevSize
    0x5854,      // SilentTracks
    0xAF,        // EncryptedBlock
];
const DOC_TYPE: [u8; 2] = [0x42, 0x82];

struct Element {
    id: u32,
    data: u64,
    /// `None` when the writer did not know it, as in live recordings.
    length: Option<u64>,
}

pub fn measure(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(Element { data, length: Some(length @ 0..=4096), .. }) = read_element(window, 0)?
    else {
        return Ok(None);
    };
    let extension = if is_webm(window, data, length)? { "webm" } else { "mkv" };
    let segment = match read_element(window, data + length)? {
        Some(segment) if segment.id == SEGMENT => segment,
        _ => return Ok(None),
    };
    let end = segment.length.map(|length| segment.data.saturating_add(length));
    if let Some(end) = end
        && end <= window.size()
    {
        return Ok(Some(Measured { extension, length: end, complete: true, is_open_ended: false }));
    }
    let (length, has_cluster) = walk(window, segment.data)?;
    let complete = end.is_none();
    Ok(has_cluster.then_some(Measured { extension, length, complete, is_open_ended: false }))
}

fn is_webm(window: &mut Window, start: u64, length: u64) -> io::Result<bool> {
    for position in start..start + length {
        if window.array(position)? == Some(DOC_TYPE) {
            return Ok(window.array(position + 3)? == Some(*b"webm"));
        }
    }
    Ok(false)
}

/// Follows elements while they are recognised, entering those of unknown length.
fn walk(window: &mut Window, start: u64) -> io::Result<(u64, bool)> {
    let mut position = start;
    let mut has_cluster = false;
    while let Some(element) = read_element(window, position)? {
        let end = element.data.saturating_add(element.length.unwrap_or(0));
        if !KNOWN_ELEMENTS.contains(&element.id) || end > window.size() {
            break;
        }
        has_cluster |= element.id == CLUSTER;
        position = end;
    }
    Ok((position, has_cluster))
}

fn read_element(window: &mut Window, position: u64) -> io::Result<Option<Element>> {
    let Some(first) = window.byte(position)? else { return Ok(None) };
    let id_length = u64::from(first.leading_zeros()) + 1;
    if id_length > 4 {
        return Ok(None);
    }
    let mut id = 0;
    for at in position..position + id_length {
        let Some(byte) = window.byte(at)? else { return Ok(None) };
        id = id << 8 | u32::from(byte);
    }
    let start = position + id_length;
    let Some(first) = window.byte(start)? else { return Ok(None) };
    let size_length = u64::from(first.leading_zeros()) + 1;
    if size_length > 8 {
        return Ok(None);
    }
    let unknown = (1_u64 << (7 * size_length)) - 1;
    let mut length = 0;
    for at in start..start + size_length {
        let Some(byte) = window.byte(at)? else { return Ok(None) };
        length = length << 8 | u64::from(byte);
    }
    length &= unknown;
    Ok(Some(Element {
        id,
        data: start + size_length,
        length: (length != unknown).then_some(length),
    }))
}
