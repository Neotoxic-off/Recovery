//! Rebuilds the index of a video whose recording was cut, using a healthy
//! video of the same camera as a model. Only the picture is rebuilt: raw sound
//! has no marks telling where each piece starts.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, ErrorKind, Seek, SeekFrom, Write};
use std::ops::Range;

use super::bmff::read_box;
use super::samples::{MAX_SAMPLES, Sample, Track, children, find, read_track};
use super::window::Window;
use crate::bytes::index;
use crate::source::ReadAt;

/// Sound lies between frames, but never this much of it.
const MAX_GAP: u64 = 8 * 1024 * 1024;
const COPY_LENGTH: u32 = 1024 * 1024;
const MOVIE_DATA_HEADER: u64 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Codec {
    H264,
    Hevc,
}

#[derive(Clone, Copy)]
struct Unit {
    length: u64,
    role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Comes before the picture it belongs to.
    Header,
    FirstSlice {
        is_key: bool,
    },
    NextSlice,
    /// Comes after the picture it belongs to.
    Trailer,
}

/// Start of a picture: its unit header, then the type and settings of its slice.
/// A camera only uses a few, which tells its pictures from sound.
type Signature = [u32; 4];

/// What the healthy video tells about its camera.
struct Model {
    codec: Codec,
    prefix: u8,
    signatures: HashSet<Signature>,
    largest_frame: u64,
    /// Longest run of sound between two pictures.
    largest_gap: u64,
    frame_duration: u32,
    /// Version of the box, then display delays by position after a key frame.
    delays: Option<(u32, Vec<u32>)>,
    file_type: Vec<u8>,
    movie: Range<u64>,
    track: Range<u64>,
}

struct Frame {
    sample: Sample,
    is_key: bool,
}

/// Writes a playable copy of `broken` to `output`.
///
/// # Errors
/// Fails with `InvalidData` when the reference is of no use or nothing can be
/// rebuilt, and when reading or writing fails.
pub fn rebuild(
    broken: &dyn ReadAt,
    reference: &dyn ReadAt,
    output: &mut File,
    progress: &mut dyn FnMut(u64),
) -> io::Result<()> {
    let refuse = |message| io::Error::new(ErrorKind::InvalidData, message);
    let mut reference = Window::new(reference);
    let model = read_model(&mut reference)?
        .ok_or_else(|| refuse("the healthy video is not an H.264 or HEVC video in MP4 or MOV"))?;
    let frames = find_frames(&mut Window::new(broken), &model, progress)?;
    if !frames.iter().any(|frame| frame.is_key) {
        return Err(refuse("no picture was found; the healthy video may be of another camera"));
    }
    let start = write_frames(broken, &frames, &model.file_type, output)?;
    output.write_all(&build_index(&mut reference, &model, &frames, start)?)
}

fn read_model(window: &mut Window) -> io::Result<Option<Model>> {
    let whole = 0..window.size();
    let Some(movie) = find(window, whole.clone(), *b"moov")? else { return Ok(None) };
    let file_type = match find(window, whole, *b"ftyp")? {
        Some(body) => boxed(*b"ftyp", &read_bytes(window, body)?),
        None => Vec::new(),
    };
    for (kind, body) in children(window, movie.clone())? {
        if kind != *b"trak" {
            continue;
        }
        let Some(Track { samples, unit_prefix: Some(prefix), is_hevc }) =
            read_track(window, body.clone())?
        else {
            continue;
        };
        let table = path(window, body.clone(), &[*b"mdia", *b"minf", *b"stbl"])?;
        let Some(table) = table else { continue };
        let Some(frame_duration) = usual_duration(window, table.clone())? else { continue };
        let codec = if is_hevc { Codec::Hevc } else { Codec::H264 };
        let gaps = samples
            .windows(2)
            .map(|pair| pair[1].offset.saturating_sub(pair[0].offset + u64::from(pair[0].size)));
        let largest_gap = gaps.max().unwrap_or(0);
        return Ok(Some(Model {
            codec,
            prefix,
            signatures: read_signatures(window, codec, prefix, &samples)?,
            largest_gap,
            largest_frame: samples.iter().map(|sample| sample.size.into()).max().unwrap_or(0),
            frame_duration,
            delays: read_delays(window, table)?,
            file_type,
            movie,
            track: body,
        }));
    }
    Ok(None)
}

fn read_signatures(
    window: &mut Window,
    codec: Codec,
    prefix: u8,
    samples: &[Sample],
) -> io::Result<HashSet<Signature>> {
    let mut signatures = HashSet::new();
    for sample in samples {
        let mut position = sample.offset;
        while position < sample.offset + u64::from(sample.size) {
            let body = position + u64::from(prefix);
            let Some(length) = read_length(window, prefix, position)? else { break };
            let Some(head) = window.array(body)? else { break };
            if matches!(codec.role(head), Some(Role::FirstSlice { .. })) {
                signatures.extend(codec.signature(head));
            }
            position = body + length;
        }
    }
    Ok(signatures)
}

fn read_length(window: &mut Window, prefix: u8, start: u64) -> io::Result<Option<u64>> {
    let mut length = 0;
    for at in 0..u64::from(prefix) {
        let Some(byte) = window.byte(start + at)? else { return Ok(None) };
        length = length << 8 | u64::from(byte);
    }
    Ok(Some(length))
}

fn path(
    window: &mut Window,
    parent: Range<u64>,
    kinds: &[[u8; 4]],
) -> io::Result<Option<Range<u64>>> {
    let mut current = parent;
    for kind in kinds {
        let Some(body) = find(window, current, *kind)? else { return Ok(None) };
        current = body;
    }
    Ok(Some(current))
}

fn read_bytes(window: &mut Window, range: Range<u64>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for at in range {
        bytes.extend(window.byte(at)?);
    }
    Ok(bytes)
}

/// Runs of (count, value) as `stts` and `ctts` store them.
fn read_runs(window: &mut Window, body: Range<u64>) -> io::Result<Vec<(u32, u32)>> {
    let count = window.u32_be(body.start + 4)?.unwrap_or(0).min(MAX_SAMPLES);
    let mut runs = Vec::new();
    for position in 0..u64::from(count) {
        let at = body.start + 8 + position * 8;
        let (Some(count), Some(value)) = (window.u32_be(at)?, window.u32_be(at + 4)?) else {
            break;
        };
        runs.push((count, value));
    }
    Ok(runs)
}

/// The value of each sample, for `limit` samples at most.
fn expand(runs: Vec<(u32, u32)>, limit: u32) -> Vec<u32> {
    let mut left = limit;
    let mut values = Vec::new();
    for (count, value) in runs {
        let count = count.min(left);
        left -= count;
        values.extend((0..count).map(|_| value));
    }
    values
}

fn usual_duration(window: &mut Window, table: Range<u64>) -> io::Result<Option<u32>> {
    let Some(body) = find(window, table, *b"stts")? else { return Ok(None) };
    let runs = read_runs(window, body)?;
    Ok(runs.into_iter().max().map(|(_, duration)| duration).filter(|duration| *duration > 0))
}

/// Cameras repeat the same order of frames between two key frames.
/// shortcut: taken from the model, not read from each frame; parse the picture
/// order counts when a camera varies its order.
fn read_delays(window: &mut Window, table: Range<u64>) -> io::Result<Option<(u32, Vec<u32>)>> {
    let Some(body) = find(window, table.clone(), *b"ctts")? else { return Ok(None) };
    let version = window.u32_be(body.start)?.unwrap_or(0);
    let delays = expand(read_runs(window, body)?, MAX_SAMPLES);
    let Some(keys) = find(window, table, *b"stss")? else { return Ok(Some((version, delays))) };
    let count = window.u32_be(keys.start + 4)?.unwrap_or(0).min(MAX_SAMPLES);
    let mut starts = Vec::new();
    for position in 0..u64::from(count) {
        // Samples are numbered from 1.
        let number = window.u32_be(keys.start + 8 + position * 4)?.unwrap_or(1);
        starts.push(index(u64::from(number.saturating_sub(1))));
    }
    // The last group may be cut short, so it only counts when it is alone.
    let whole = starts.windows(2).filter_map(|pair| delays.get(pair[0]..pair[1]));
    let longest = whole.max_by_key(|group| group.len()).map(<[u32]>::to_vec);
    Ok(Some((version, longest.unwrap_or(delays))))
}

fn find_frames(
    window: &mut Window,
    model: &Model,
    progress: &mut dyn FnMut(u64),
) -> io::Result<Vec<Frame>> {
    let mut frames = Vec::new();
    let mut position = media_start(window)?;
    let mut last_found = position;
    while position < window.size() && position - last_found < MAX_GAP {
        let mut frame = read_frame(window, model, position)?;
        // After sound, a picture must be followed by another one to be trusted.
        if position != last_found
            && let Some(found) = &frame
            && !is_followed(window, model, position + u64::from(found.sample.size))?
        {
            frame = None;
        }
        match frame {
            Some(frame) => {
                position += u64::from(frame.sample.size);
                last_found = position;
                // Nothing can be shown before the first key frame.
                if frame.is_key || !frames.is_empty() {
                    frames.push(frame);
                }
                progress(position);
            }
            None => position += 1,
        }
    }
    Ok(frames)
}

/// shortcut: the very last picture is lost when sound comes before it; accept
/// it once its content can be decoded.
fn is_followed(window: &mut Window, model: &Model, end: u64) -> io::Result<bool> {
    let limit = end + model.largest_gap * 2;
    if limit >= window.size() {
        return Ok(true);
    }
    for position in end..=limit {
        if read_frame(window, model, position)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn media_start(window: &mut Window) -> io::Result<u64> {
    let mut position = 0;
    while let Some(found) = read_box(window, position)? {
        if found.kind == *b"mdat" {
            return Ok(position + found.header);
        }
        position = position.saturating_add(found.length);
    }
    Ok(0)
}

/// The units of one picture, starting at `start`.
fn read_frame(window: &mut Window, model: &Model, start: u64) -> io::Result<Option<Frame>> {
    let mut position = start;
    let mut key = None;
    while let Some(unit) = read_unit(window, model, position)? {
        match (unit.role, key) {
            (Role::FirstSlice { is_key }, None) => key = Some(is_key),
            (Role::Header, None) | (Role::NextSlice | Role::Trailer, Some(_)) => {}
            _ => break,
        }
        position += unit.length;
    }
    let size = u32::try_from(position - start).ok();
    Ok(key.zip(size).map(|(is_key, size)| Frame { sample: Sample { offset: start, size }, is_key }))
}

fn read_unit(window: &mut Window, model: &Model, start: u64) -> io::Result<Option<Unit>> {
    let Some(content) = read_length(window, model.prefix, start)? else { return Ok(None) };
    // Four times the largest frame of the model leaves room for busier scenes.
    if content < 2 || content > model.largest_frame * 4 {
        return Ok(None);
    }
    let body = start + u64::from(model.prefix);
    let Some(head) = window.array(body)? else { return Ok(None) };
    let Some(role) = model.codec.role(head) else { return Ok(None) };
    let is_known = |signature| model.signatures.contains(&signature);
    if matches!(role, Role::FirstSlice { .. }) && !model.codec.signature(head).is_some_and(is_known)
    {
        return Ok(None);
    }
    let is_whole = body + content <= window.size() && has_no_start_code(window, body, content)?;
    Ok(is_whole.then_some(Unit { length: u64::from(model.prefix) + content, role }))
}

/// Encoders never write 00 00 followed by 00, 01 or 02 inside a unit.
fn has_no_start_code(window: &mut Window, start: u64, length: u64) -> io::Result<bool> {
    let mut zeros = 0;
    for at in start..start + length {
        match window.byte(at)? {
            Some(0..=2) if zeros >= 2 => return Ok(false),
            Some(0) => zeros += 1,
            _ => zeros = 0,
        }
    }
    Ok(true)
}

/// Bits not read yet, first one on top.
struct Bits(u32);

impl Bits {
    /// The variable-length number of both codecs: n zeros, a one, then n bits.
    fn exponential(&mut self) -> Option<u32> {
        let zeros = self.0.leading_zeros();
        if zeros > 7 {
            return None;
        }
        let length = zeros * 2 + 1;
        let value = (self.0 >> (32 - length)) - 1;
        self.0 <<= length;
        Some(value)
    }
}

impl Codec {
    /// For the first slice of a picture only.
    fn signature(self, [first, second, third, fourth]: [u8; 4]) -> Option<Signature> {
        match self {
            Self::H264 => {
                let mut bits = Bits(u32::from_be_bytes([second, third, fourth, 0]));
                let _first_block = bits.exponential()?;
                Some([first.into(), 0, bits.exponential()?, bits.exponential()?])
            }
            Self::Hevc => {
                // One flag, or two before a picture that stands alone.
                let flags = if first >> 1 >= 16 { 2 } else { 1 };
                let mut bits = Bits(u32::from_be_bytes([third, fourth, 0, 0]) << flags);
                let settings = bits.exponential()?;
                Some([first.into(), second.into(), settings, bits.exponential()?])
            }
        }
    }

    fn role(self, [first, second, third, _]: [u8; 4]) -> Option<Role> {
        if first & 0x80 != 0 {
            return None;
        }
        match self {
            Self::H264 => {
                let is_reference = first & 0x60 != 0;
                let is_first = second & 0x80 != 0;
                match first & 0x1F {
                    1 if is_first => Some(Role::FirstSlice { is_key: false }),
                    5 if is_first && is_reference => Some(Role::FirstSlice { is_key: true }),
                    1 => Some(Role::NextSlice),
                    5 if is_reference => Some(Role::NextSlice),
                    6 | 9 if !is_reference => Some(Role::Header),
                    7 | 8 if is_reference => Some(Role::Header),
                    12 if !is_reference => Some(Role::Trailer),
                    _ => None,
                }
            }
            Self::Hevc => {
                let is_base_layer = first & 1 == 0 && second & 0xF8 == 0 && second & 7 != 0;
                let is_first = third & 0x80 != 0;
                match first >> 1 {
                    _ if !is_base_layer => None,
                    0..=9 if is_first => Some(Role::FirstSlice { is_key: false }),
                    16..=21 if is_first => Some(Role::FirstSlice { is_key: true }),
                    0..=9 | 16..=21 => Some(Role::NextSlice),
                    32..=35 | 39 => Some(Role::Header),
                    38 | 40 => Some(Role::Trailer),
                    _ => None,
                }
            }
        }
    }
}

/// Returns where the first frame was written.
fn write_frames(
    broken: &dyn ReadAt,
    frames: &[Frame],
    file_type: &[u8],
    output: &mut File,
) -> io::Result<u64> {
    let total: u64 = frames.iter().map(|frame| u64::from(frame.sample.size)).sum();
    output.seek(SeekFrom::Start(0))?;
    output.write_all(file_type)?;
    output.write_all(&1_u32.to_be_bytes())?;
    output.write_all(b"mdat")?;
    output.write_all(&(MOVIE_DATA_HEADER + total).to_be_bytes())?;
    let mut buffer = Vec::new();
    for Frame { sample, .. } in frames {
        let mut done = 0;
        while done < sample.size {
            let length = COPY_LENGTH.min(sample.size - done);
            buffer.resize(index(length.into()), 0);
            broken.read_at(sample.offset + u64::from(done), &mut buffer)?;
            output.write_all(&buffer)?;
            done += length;
        }
    }
    Ok(file_type.len() as u64 + MOVIE_DATA_HEADER)
}

fn boxed(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 8).unwrap_or(u32::MAX);
    [&length.to_be_bytes(), &kind, body].concat()
}

fn table(kind: [u8; 4], version: u32, values: &[u32], per_entry: usize) -> Vec<u8> {
    let count = u32::try_from(values.len() / per_entry).unwrap_or(u32::MAX);
    let words = [version, count].into_iter().chain(values.iter().copied());
    boxed(kind, &words.flat_map(u32::to_be_bytes).collect::<Vec<u8>>())
}

/// The index of the model, for the frames of the broken video.
fn build_index(
    window: &mut Window,
    model: &Model,
    frames: &[Frame],
    start: u64,
) -> io::Result<Vec<u8>> {
    let mut duration = frames.len() as u64 * u64::from(model.frame_duration);
    let mut media = Vec::new();
    let mut media_scale = 1;
    let Some(media_box) = find(window, model.track.clone(), *b"mdia")? else {
        return Ok(Vec::new());
    };
    for (kind, body) in children(window, media_box)? {
        media.extend(match &kind {
            b"mdhd" => {
                let bytes = read_bytes(window, body)?;
                media_scale = time_scale(&bytes).max(1);
                boxed(kind, &with_duration(bytes, DURATION_AFTER_SCALE, duration))
            }
            b"minf" => boxed(kind, &media_information(window, model, body, frames, start)?),
            _ => boxed(kind, &read_bytes(window, body)?),
        });
    }

    let mut movie = Vec::new();
    if let Some(body) = find(window, model.movie.clone(), *b"mvhd")? {
        let bytes = read_bytes(window, body)?;
        duration = duration * u64::from(time_scale(&bytes)) / u64::from(media_scale);
        movie.extend(boxed(*b"mvhd", &with_duration(bytes, DURATION_AFTER_SCALE, duration)));
    }
    let mut track = Vec::new();
    if let Some(body) = find(window, model.track.clone(), *b"tkhd")? {
        let bytes = read_bytes(window, body)?;
        track.extend(boxed(*b"tkhd", &with_duration(bytes, DURATION_IN_TRACK, duration)));
    }
    track.extend(boxed(*b"mdia", &media));
    movie.extend(boxed(*b"trak", &track));
    Ok(boxed(*b"moov", &movie))
}

/// Positions of the duration in the short and the long version of a header.
const DURATION_AFTER_SCALE: [usize; 2] = [16, 24];
const DURATION_IN_TRACK: [usize; 2] = [20, 28];

fn is_long(header: &[u8]) -> bool {
    header.first() == Some(&1)
}

fn time_scale(header: &[u8]) -> u32 {
    let at = if is_long(header) { 20 } else { 12 };
    crate::bytes::array_at(header, at).map_or(0, u32::from_be_bytes)
}

/// Also clears the dates, which are those of the model.
fn with_duration(mut header: Vec<u8>, [short, long]: [usize; 2], duration: u64) -> Vec<u8> {
    let short_duration = u32::try_from(duration).unwrap_or(u32::MAX).to_be_bytes();
    let (dates, at, bytes) = if is_long(&header) {
        (4..20, long, duration.to_be_bytes().to_vec())
    } else {
        (4..12, short, short_duration.to_vec())
    };
    if let Some(dates) = header.get_mut(dates) {
        dates.fill(0);
    }
    if let Some(place) = header.get_mut(at..at + bytes.len()) {
        place.copy_from_slice(&bytes);
    }
    header
}

fn media_information(
    window: &mut Window,
    model: &Model,
    body: Range<u64>,
    frames: &[Frame],
    start: u64,
) -> io::Result<Vec<u8>> {
    let mut information = Vec::new();
    for (kind, body) in children(window, body)? {
        if kind != *b"stbl" {
            information.extend(boxed(kind, &read_bytes(window, body)?));
            continue;
        }
        let mut tables = Vec::new();
        if let Some(body) = find(window, body, *b"stsd")? {
            tables.extend(boxed(*b"stsd", &read_bytes(window, body)?));
        }
        tables.extend(sample_tables(model, frames, start));
        information.extend(boxed(kind, &tables));
    }
    Ok(information)
}

fn sample_tables(model: &Model, frames: &[Frame], start: u64) -> Vec<u8> {
    let count = u32::try_from(frames.len()).unwrap_or(u32::MAX);
    let mut tables = table(*b"stts", 0, &[count, model.frame_duration], 2);
    if let Some((version, delays)) = model.delays.as_ref().filter(|(_, delays)| !delays.is_empty())
    {
        let mut since_key = 0;
        let mut runs = Vec::new();
        for frame in frames {
            since_key = if frame.is_key { 0 } else { since_key + 1 };
            runs.extend([1, delays[since_key % delays.len()]]);
        }
        tables.extend(table(*b"ctts", *version, &runs, 2));
    }
    let keys = (1..).zip(frames).filter(|(_, frame)| frame.is_key).map(|(number, _)| number);
    tables.extend(table(*b"stss", 0, &keys.collect::<Vec<u32>>(), 1));
    // One chunk holds every frame.
    tables.extend(table(*b"stsc", 0, &[1, count, 1], 3));
    let sizes = [0, 0, count].into_iter().chain(frames.iter().map(|frame| frame.sample.size));
    tables.extend(boxed(*b"stsz", &sizes.flat_map(u32::to_be_bytes).collect::<Vec<u8>>()));
    let chunk = [&[0; 4][..], &1_u32.to_be_bytes(), &start.to_be_bytes()].concat();
    tables.extend(boxed(*b"co64", &chunk));
    tables
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_runs_stop_at_the_limit() {
        assert_eq!(expand(vec![(2, 7), (1, 9)], 10), [7, 7, 9]);
        assert_eq!(expand(vec![(2, 7), (u32::MAX, 9), (u32::MAX, 1)], 4), [7, 7, 9, 9]);
    }
}
