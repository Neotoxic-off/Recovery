//! PNG, GIF, RIFF (WebP, AVI) and BMP.

use std::io;

use super::window::Window;
use super::{Measured, Verdict};
use crate::bytes::{u16_le, u32_le};

const MAX_WEBP_LENGTH: u64 = 256 * 1024 * 1024;

pub fn measure_png(window: &mut Window) -> io::Result<Option<Measured>> {
    const SIGNATURE_AND_HEADER: u64 = 8 + 25;
    if window.array(12)? != Some(*b"IHDR") {
        return Ok(None);
    }
    let mut position = 8;
    let mut complete = false;
    while let Some(length) = window.u32_be(position)?
        && let Some(kind) = window.array::<4>(position + 4)?
        && kind.iter().all(u8::is_ascii_alphabetic)
    {
        let end = position + 12 + u64::from(length);
        if end > window.size() {
            break;
        }
        position = end;
        if kind == *b"IEND" {
            complete = true;
            break;
        }
    }
    let usable = position > SIGNATURE_AND_HEADER;
    Ok(usable.then_some(Measured {
        extension: "png",
        length: position,
        complete,
        is_open_ended: false,
    }))
}

pub fn measure_gif(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(flags) = window.byte(10)? else { return Ok(None) };
    let mut position = 13 + color_table_length(flags);
    let mut images = 0;
    let mut complete = false;
    while let Some(block) = window.byte(position)? {
        let data = match block {
            0x21 => position + 2,
            0x2C => {
                let Some(flags) = window.byte(position + 9)? else { break };
                images += 1;
                position + 11 + color_table_length(flags)
            }
            0x3B => {
                position += 1;
                complete = true;
                break;
            }
            _ => break,
        };
        position = skip_sub_blocks(window, data)?;
    }
    let length = position.min(window.size());
    Ok((images > 0).then_some(Measured {
        extension: "gif",
        length,
        complete,
        is_open_ended: false,
    }))
}

fn color_table_length(flags: u8) -> u64 {
    if flags & 0x80 == 0 { 0 } else { 3 << ((flags & 7) + 1) }
}

fn skip_sub_blocks(window: &mut Window, start: u64) -> io::Result<u64> {
    let mut position = start;
    while let Some(length) = window.byte(position)? {
        position += 1 + u64::from(length);
        if length == 0 {
            break;
        }
    }
    Ok(position)
}

pub fn is_riff(head: &[u8]) -> bool {
    head.starts_with(b"RIFF") && matches!(head.get(8..12), Some(b"WEBP" | b"AVI "))
}

pub fn measure_riff(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(form) = window.array::<4>(8)? else { return Ok(None) };
    let Some(size) = window.u32_le(4)? else { return Ok(None) };
    let mut length = riff_chunk_length(size);
    let extension = if form == *b"WEBP" { "webp" } else { "avi" };
    if length > window.size() || (extension == "webp" && length > MAX_WEBP_LENGTH) {
        return Ok(None);
    }
    // AVI files over 1 GB continue in further RIFF chunks.
    while extension == "avi"
        && window.array(length)? == Some(*b"RIFF")
        && window.array(length + 8)? == Some(*b"AVIX")
        && let Some(size) = window.u32_le(length + 4)?
    {
        let end = length + riff_chunk_length(size);
        if end > window.size() {
            return Ok(Some(Measured { extension, length, complete: false, is_open_ended: false }));
        }
        length = end;
    }
    Ok(Some(Measured { extension, length, complete: true, is_open_ended: false }))
}

fn riff_chunk_length(size: u32) -> u64 {
    8 + u64::from(size).next_multiple_of(2)
}

/// Checks the whole header: the two-letter signature alone is far too common.
pub fn is_bmp(head: &[u8]) -> bool {
    bmp_length(head).is_some()
}

fn bmp_length(head: &[u8]) -> Option<u64> {
    let length = u64::from(u32_le(head, 2)?);
    let pixels = u64::from(u32_le(head, 10)?);
    let width = u64::from(u32_le(head, 18)?);
    let height = u64::from(u32_le(head, 22)?.cast_signed().unsigned_abs());
    let bits = u16_le(head, 28)?;
    let compression = u32_le(head, 30)?;
    let valid = u32_le(head, 6)? == 0
        && matches!(u32_le(head, 14)?, 40 | 52 | 56 | 108 | 124)
        && u16_le(head, 26)? == 1
        && matches!(bits, 1 | 4 | 8 | 16 | 24 | 32)
        && compression <= 3
        && (1..=65_535).contains(&width)
        && (1..=65_535).contains(&height)
        && length > pixels;
    let row = (width * u64::from(bits)).div_ceil(32) * 4;
    let uncompressed = matches!(compression, 0 | 3);
    (valid && (!uncompressed || length >= pixels + row * height)).then_some(length)
}

pub fn measure_bmp(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(head) = window.array::<54>(0)? else { return Ok(None) };
    let length = bmp_length(&head).filter(|length| *length <= window.size());
    Ok(length.map(|length| Measured {
        extension: "bmp",
        length,
        complete: true,
        is_open_ended: false,
    }))
}

/// Compares the checksum stored after each chunk with its content.
pub fn verify_png(window: &mut Window) -> io::Result<Verdict> {
    let mut position = 8;
    loop {
        let damaged = Verdict::damaged(position, window.size());
        let Some(length) = window.u32_be(position)? else { return Ok(damaged) };
        let end = position + 8 + u64::from(length);
        let Some(expected) = window.u32_be(end)? else { return Ok(damaged) };
        let mut checksum = u32::MAX;
        for at in position + 4..end {
            let Some(byte) = window.byte(at)? else { return Ok(damaged) };
            let [low, ..] = checksum.to_le_bytes();
            checksum = CHECKSUMS[usize::from(low ^ byte)] ^ checksum >> 8;
        }
        if !checksum != expected {
            // Somewhere in this chunk, which often holds the whole picture.
            return Ok(Verdict::Damaged { intact_percent: None });
        }
        if window.array(position + 4)? == Some(*b"IEND") {
            return Ok(Verdict::Verified);
        }
        position = end + 4;
    }
}

/// CRC-32 of every byte value.
const CHECKSUMS: [u32; 256] = {
    let mut table = [0; 256];
    let mut value = 0_u32;
    while value < 256 {
        let mut checksum = value;
        let mut bit = 0;
        while bit < 8 {
            checksum = checksum >> 1 ^ if checksum & 1 == 1 { 0xEDB8_8320 } else { 0 };
            bit += 1;
        }
        table[value as usize] = checksum;
        value += 1;
    }
    table
};
