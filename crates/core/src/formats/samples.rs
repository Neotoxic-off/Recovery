//! The index of an MP4 or MOV file: where each frame lies.

use std::io;
use std::ops::Range;

use super::bmff::read_box;
use super::verdict::Verdict;
use super::window::Window;

/// Fields before the boxes nested in a video description.
const VIDEO_ENTRY_LENGTH: u64 = 86;
pub const MAX_SAMPLES: u32 = 20_000_000;

pub struct Sample {
    pub offset: u64,
    pub size: u32,
}

pub struct Track {
    pub samples: Vec<Sample>,
    /// Bytes of the length before each unit of H.264 or HEVC video.
    pub unit_prefix: Option<u8>,
    pub is_hevc: bool,
}

/// Checks that every frame is inside the file and, for H.264 and HEVC, that
/// its units fill it exactly.
pub fn verify(window: &mut Window) -> io::Result<Verdict> {
    let whole = 0..window.size();
    let Some(index) = find(window, whole, *b"moov")? else { return Ok(Verdict::Unchecked) };
    let (mut good, mut total, mut is_conclusive) = (0, 0, false);
    for (kind, body) in children(window, index)? {
        if kind != *b"trak" {
            continue;
        }
        let Some(track) = read_track(window, body)? else { continue };
        is_conclusive |= track.unit_prefix.is_some() && !track.samples.is_empty();
        for sample in &track.samples {
            total += 1;
            good += u64::from(is_sound(window, sample, track.unit_prefix)?);
        }
    }
    Ok(match (good == total, is_conclusive) {
        (true, true) => Verdict::Consistent,
        (true, false) => Verdict::Unchecked,
        (false, _) => Verdict::damaged(good, total),
    })
}

fn is_sound(window: &mut Window, sample: &Sample, unit_prefix: Option<u8>) -> io::Result<bool> {
    let end = sample.offset.saturating_add(sample.size.into());
    if end > window.size() {
        return Ok(false);
    }
    let Some(prefix) = unit_prefix else { return Ok(true) };
    let mut position = sample.offset;
    while position < end {
        let mut length = 0;
        for at in 0..u64::from(prefix) {
            let Some(byte) = window.byte(position + at)? else { return Ok(false) };
            length = length << 8 | u64::from(byte);
        }
        if length == 0 {
            return Ok(false);
        }
        position += u64::from(prefix) + length;
    }
    Ok(position == end)
}

pub fn children(window: &mut Window, parent: Range<u64>) -> io::Result<Vec<([u8; 4], Range<u64>)>> {
    let mut boxes = Vec::new();
    let mut position = parent.start;
    while position < parent.end
        && let Some(found) = read_box(window, position)?
        && found.length <= parent.end - position
    {
        let end = position + found.length;
        boxes.push((found.kind, position + found.header..end));
        position = end;
    }
    Ok(boxes)
}

pub fn find(
    window: &mut Window,
    parent: Range<u64>,
    wanted: [u8; 4],
) -> io::Result<Option<Range<u64>>> {
    let found = children(window, parent)?.into_iter().find(|(kind, _)| *kind == wanted);
    Ok(found.map(|(_, body)| body))
}

pub fn read_track(window: &mut Window, track: Range<u64>) -> io::Result<Option<Track>> {
    let mut table = track;
    for kind in [*b"mdia", *b"minf", *b"stbl"] {
        let Some(body) = find(window, table, kind)? else { return Ok(None) };
        table = body;
    }
    let Some(samples) = read_samples(window, table.clone())? else { return Ok(None) };
    let (unit_prefix, is_hevc) = match read_unit_layout(window, table)? {
        Some((prefix, is_hevc)) => (Some(prefix), is_hevc),
        None => (None, false),
    };
    Ok(Some(Track { samples, unit_prefix, is_hevc }))
}

/// Length of the prefix before each unit, and whether the video is HEVC.
fn read_unit_layout(window: &mut Window, table: Range<u64>) -> io::Result<Option<(u8, bool)>> {
    let Some(descriptions) = find(window, table, *b"stsd")? else { return Ok(None) };
    let entry = descriptions.start + 8..descriptions.end;
    let Some((kind, body)) = children(window, entry)?.into_iter().next() else { return Ok(None) };
    let (configuration, at, is_hevc) = match &kind {
        b"avc1" | b"avc3" => (*b"avcC", 4, false),
        b"hvc1" | b"hev1" => (*b"hvcC", 21, true),
        _ => return Ok(None),
    };
    let nested = body.start - 8 + VIDEO_ENTRY_LENGTH..body.end;
    let Some(configuration) = find(window, nested, configuration)? else { return Ok(None) };
    Ok(window.byte(configuration.start + at)?.map(|byte| ((byte & 3) + 1, is_hevc)))
}

fn read_samples(window: &mut Window, table: Range<u64>) -> io::Result<Option<Vec<Sample>>> {
    let Some(sizes) = find(window, table.clone(), *b"stsz")? else { return Ok(None) };
    let Some(groups) = find(window, table.clone(), *b"stsc")? else { return Ok(None) };
    let (chunks, is_wide) = match find(window, table.clone(), *b"stco")? {
        Some(chunks) => (chunks, false),
        None => match find(window, table, *b"co64")? {
            Some(chunks) => (chunks, true),
            None => return Ok(None),
        },
    };
    let fixed_size = window.u32_be(sizes.start + 4)?.unwrap_or(0);
    let count = window.u32_be(sizes.start + 8)?.unwrap_or(0).min(MAX_SAMPLES);
    let chunk_count = window.u32_be(chunks.start + 4)?.unwrap_or(0);
    let group_count = window.u32_be(groups.start + 4)?.unwrap_or(0);

    let mut samples = Vec::new();
    let mut group = 0;
    let mut per_chunk = 0;
    for chunk in 0..chunk_count {
        let group_at = groups.start + 8 + u64::from(group) * 12;
        // Groups number their chunks from 1.
        if group < group_count && window.u32_be(group_at)? == Some(chunk + 1) {
            per_chunk = window.u32_be(group_at + 4)?.unwrap_or(0);
            group += 1;
        }
        let entry = chunks.start + 8 + u64::from(chunk) * if is_wide { 8 } else { 4 };
        let offset = if is_wide {
            window.array(entry)?.map(u64::from_be_bytes)
        } else {
            window.u32_be(entry)?.map(u64::from)
        };
        let Some(mut offset) = offset else { return Ok(None) };
        for _ in 0..per_chunk {
            let number = samples.len() as u64;
            if number >= u64::from(count) {
                return Ok(Some(samples));
            }
            let size = match fixed_size {
                0 => window.u32_be(sizes.start + 12 + number * 4)?,
                size => Some(size),
            };
            let Some(size) = size else { return Ok(None) };
            samples.push(Sample { offset, size });
            offset = offset.saturating_add(size.into());
        }
    }
    Ok(Some(samples))
}
