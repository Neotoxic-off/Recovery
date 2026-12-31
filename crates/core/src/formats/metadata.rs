//! What a file says about itself: when, with what and where it was made.

use std::io;

use serde::{Deserialize, Serialize};

use super::samples::find;
use super::tiff::{Entry, Reader};
use super::window::Window;
use crate::bytes::date_text;
use crate::source::{ReadAt, Tail};

const SEARCH_LENGTH: usize = 64 * 1024;
const EXIF: &[u8] = b"Exif\0\0";
const MAX_TEXT_LENGTH: u64 = 64;
/// Milliseconds from 1904, where `QuickTime` starts counting, to 1970.
const QUICKTIME_EPOCH: i64 = -2_082_844_800_000;

const MAKE: u16 = 271;
const MODEL: u16 = 272;
const EXIF_DIRECTORY: u16 = 34_665;
const GPS_DIRECTORY: u16 = 34_853;
const TAKEN: u16 = 36_867;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    /// `2024-05-12 14:30:05` by the clock of the camera, or followed by `UTC`.
    pub taken: Option<String>,
    pub camera: Option<String>,
    /// Latitude and longitude in degrees.
    pub place: Option<[f64; 2]>,
}

pub fn read_photo(input: &dyn ReadAt, is_tiff: bool) -> io::Result<Metadata> {
    let start = if is_tiff { Some(0) } else { find_exif(input)? };
    let Some(start) = start else { return Ok(Metadata::default()) };
    let tail = Tail { input, start };
    let mut window = Window::new(&tail);
    let is_big_endian = window.byte(0)? == Some(b'M');
    read_exif(&mut Reader { window: &mut window, is_big_endian })
}

/// JPEG and HEIC keep this block near their start, each in its own wrapping.
fn find_exif(input: &dyn ReadAt) -> io::Result<Option<u64>> {
    let mut head = vec![0; SEARCH_LENGTH];
    input.read_at(0, &mut head)?;
    let is_start = |bytes: &[u8]| {
        bytes
            .strip_prefix(EXIF)
            .is_some_and(|tiff| tiff.starts_with(b"II*\0") || tiff.starts_with(b"MM\0*"))
    };
    let found = head.windows(EXIF.len() + 4).position(is_start);
    Ok(found.map(|position| (position + EXIF.len()) as u64))
}

fn read_exif(reader: &mut Reader) -> io::Result<Metadata> {
    let Some(first) = reader.u32(4)? else { return Ok(Metadata::default()) };
    let entries = reader.entries(first.into())?;
    let make = text(reader, &entries, MAKE)?;
    let model = text(reader, &entries, MODEL)?;
    let exif = directory(reader, &entries, EXIF_DIRECTORY)?;
    let gps = directory(reader, &entries, GPS_DIRECTORY)?;
    Ok(Metadata {
        taken: text(reader, &exif, TAKEN)?.and_then(|taken| parse_date(&taken)),
        camera: camera(make, model),
        place: read_place(reader, &gps)?,
    })
}

fn directory(reader: &mut Reader, entries: &[Entry], tag: u16) -> io::Result<Vec<Entry>> {
    let Some(entry) = entries.iter().find(|entry| entry.tag == tag) else { return Ok(Vec::new()) };
    match reader.u32(entry.values_at)? {
        Some(position) => reader.entries(position.into()),
        None => Ok(Vec::new()),
    }
}

fn text(reader: &mut Reader, entries: &[Entry], tag: u16) -> io::Result<Option<String>> {
    let Some(entry) = entries.iter().find(|entry| entry.tag == tag) else { return Ok(None) };
    let mut bytes = Vec::new();
    for at in 0..entry.length.min(MAX_TEXT_LENGTH) {
        match reader.window.byte(entry.values_at + at)? {
            None | Some(0) => break,
            Some(byte) => bytes.push(byte),
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let text: String = text.chars().filter(|letter| !letter.is_control()).collect();
    Ok(Some(text.trim().to_owned()).filter(|text| !text.is_empty()))
}

/// Many models already start with their maker, as in `Canon` and `Canon EOS R6`.
fn camera(make: Option<String>, model: Option<String>) -> Option<String> {
    match (make, model) {
        (Some(make), Some(model)) => {
            let first = make.split(' ').next().unwrap_or_default().to_lowercase();
            let is_repeated = model.to_lowercase().starts_with(&first);
            Some(if is_repeated { model } else { format!("{make} {model}") })
        }
        (make, model) => model.or(make),
    }
}

/// `2024:05:12 14:30:05` becomes `2024-05-12 14:30:05`; blank dates are refused.
fn parse_date(text: &str) -> Option<String> {
    let (date, time) = text.split_once(' ')?;
    let is_number = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let is_valid = |text: &str| text.len() >= 8 && text.split(':').count() == 3;
    let usable = is_valid(date)
        && is_valid(time)
        && date.split(':').chain(time.split(':')).all(is_number)
        && !date.starts_with("0000");
    usable.then(|| format!("{} {time}", date.replace(':', "-")))
}

fn read_place(reader: &mut Reader, gps: &[Entry]) -> io::Result<Option<[f64; 2]>> {
    let mut place = [0.0; 2];
    for (value, (reference, tag)) in place.iter_mut().zip([(1, 2), (3, 4)]) {
        let Some(entry) = gps.iter().find(|entry| entry.tag == tag && entry.length == 24) else {
            return Ok(None);
        };
        for (position, unit) in (0_u64..).zip([1.0, 60.0, 3600.0]) {
            let at = entry.values_at + position * 8;
            let (Some(top), Some(bottom @ 1..)) = (reader.u32(at)?, reader.u32(at + 4)?) else {
                return Ok(None);
            };
            *value += f64::from(top) / f64::from(bottom) / unit;
        }
        if matches!(text(reader, gps, reference)?.as_deref(), Some("S" | "W")) {
            *value = -*value;
        }
    }
    let [latitude, longitude] = place;
    let usable = latitude.abs() <= 90.0 && longitude.abs() <= 180.0 && place != [0.0, 0.0];
    Ok(usable.then_some(place))
}

pub fn read_video(input: &dyn ReadAt) -> io::Result<Metadata> {
    let mut window = Window::new(input);
    let whole = 0..window.size();
    let Some(index) = find(&mut window, whole, *b"moov")? else { return Ok(Metadata::default()) };
    let mut metadata = Metadata::default();
    if let Some(header) = find(&mut window, index.clone(), *b"mvhd")? {
        let seconds = match window.byte(header.start)? {
            Some(0) => window.u32_be(header.start + 4)?.map(i64::from),
            _ => window.array(header.start + 4)?.map(i64::from_be_bytes),
        };
        let since_1970 = seconds
            .and_then(|seconds| seconds.checked_mul(1000)?.checked_add(QUICKTIME_EPOCH))
            .filter(|time| *time > 0);
        metadata.taken = since_1970.map(|time| format!("{} UTC", date_text(time)));
    }
    if let Some(user) = find(&mut window, index, *b"udta")?
        && let Some(place) = find(&mut window, user, *b"\xA9xyz")?
    {
        let mut text = String::new();
        // The text follows its length and its language.
        for at in place.start + 4..place.end.min(place.start + MAX_TEXT_LENGTH) {
            text.extend(window.byte(at)?.map(char::from));
        }
        metadata.place = parse_place(&text);
    }
    Ok(metadata)
}

/// Reads `+48.8584+002.2945/`.
fn parse_place(text: &str) -> Option<[f64; 2]> {
    let text = text.split('/').next()?;
    let second = text.get(1..)?.find(['+', '-'])? + 1;
    let (latitude, rest) = text.split_at(second);
    let end = rest.get(1..)?.find(['+', '-']).map_or(rest.len(), |end| end + 1);
    Some([latitude.parse().ok()?, rest.get(..end)?.parse().ok()?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_names_do_not_repeat_the_maker() {
        let name = |make: &str, model: &str| camera(Some(make.to_owned()), Some(model.to_owned()));
        assert_eq!(name("Canon", "Canon EOS R6").as_deref(), Some("Canon EOS R6"));
        assert_eq!(name("NIKON CORPORATION", "NIKON D750").as_deref(), Some("NIKON D750"));
        assert_eq!(name("Apple", "iPhone 15").as_deref(), Some("Apple iPhone 15"));
        assert_eq!(camera(None, None), None);
    }

    #[test]
    fn dates_are_normalised_or_refused() {
        assert_eq!(parse_date("2024:05:12 14:30:05").as_deref(), Some("2024-05-12 14:30:05"));
        assert_eq!(parse_date("0000:00:00 00:00:00"), None);
        assert_eq!(parse_date("    :  :     :  :  "), None);
        assert_eq!(parse_date("..:..\\:.. x:y:z...."), None);
    }

    #[test]
    fn video_places_are_read_with_or_without_altitude() {
        assert_eq!(parse_place("+48.8584+002.2945/"), Some([48.8584, 2.2945]));
        assert_eq!(parse_place("-33.8568+151.2153+010.5/"), Some([-33.8568, 151.2153]));
        assert_eq!(parse_place("é"), None);
        assert_eq!(parse_place(""), None);
    }
}
