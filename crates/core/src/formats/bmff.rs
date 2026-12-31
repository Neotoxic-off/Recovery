//! ISO base media: MP4, MOV, 3GP, HEIC, AVIF, CR3.

use std::io;

use super::Measured;
use super::window::Window;

const TOP_LEVEL_BOXES: [&[u8; 4]; 22] = [
    b"moov", b"mdat", b"free", b"skip", b"wide", b"uuid", b"meta", b"moof", b"mfra", b"sidx",
    b"ssix", b"styp", b"udta", b"pnot", b"PICT", b"pdin", b"emsg", b"prft", b"idat", b"thum",
    b"mvex", b"junk",
];

pub fn is_first_box(head: &[u8]) -> bool {
    matches!(
        head.get(4..8),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot")
    )
}

pub fn measure(window: &mut Window) -> io::Result<Option<Measured>> {
    let has_type = window.array(4)? == Some(*b"ftyp");
    let brand = window.array::<4>(8)?.filter(|_| has_type);
    let Some(extension) = extension_for(brand) else { return Ok(None) };

    let (mut has_index, mut has_media, mut has_meta) = (false, false, false);
    let (mut is_open_ended, mut is_cut) = (false, false);
    let mut position = 0;
    while let Some(BoxHeader { kind, length, .. }) = read_box(window, position)? {
        let known = TOP_LEVEL_BOXES.contains(&&kind) || (position == 0 && has_type);
        if !known {
            break;
        }
        // A camera that stops in the middle leaves no length, or a wrong one.
        let rest = window.size() - position;
        if kind == *b"mdat" && has_type && length >= rest {
            has_media = true;
            is_open_ended = true;
            is_cut = length > rest;
            position = window.size();
            break;
        }
        if length > rest {
            break;
        }
        has_index |= kind == *b"moov";
        has_media |= matches!(&kind, b"mdat" | b"idat");
        has_meta |= kind == *b"meta";
        position += length;
    }
    let is_still = matches!(extension, "heic" | "avif");
    let complete = !is_cut && has_media && if is_still { has_meta } else { has_index };
    // Without a type box the signature is weak, so only a whole file is convincing.
    let usable = complete || (has_type && (has_index || has_media));
    Ok(usable.then_some(Measured { extension, length: position, complete, is_open_ended }))
}

pub struct BoxHeader {
    pub kind: [u8; 4],
    /// Length of the whole box, header included.
    pub length: u64,
    pub header: u64,
}

pub fn read_box(window: &mut Window, position: u64) -> io::Result<Option<BoxHeader>> {
    let Some(short) = window.u32_be(position)? else { return Ok(None) };
    let Some(kind) = window.array::<4>(position + 4)? else { return Ok(None) };
    let (length, header) = match short {
        // The last box may leave its length open.
        0 => (window.size() - position, 8),
        1 => (window.array(position + 8)?.map_or(0, u64::from_be_bytes), 16),
        _ => (u64::from(short), 8),
    };
    Ok((length >= header).then_some(BoxHeader { kind, length, header }))
}

/// `None` for audio-only files.
fn extension_for(brand: Option<[u8; 4]>) -> Option<&'static str> {
    let Some(brand) = brand else { return Some("mov") };
    match &brand {
        b"M4A " | b"M4B " | b"M4P " => None,
        b"qt  " => Some("mov"),
        b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"mif1" | b"msf1" => Some("heic"),
        b"avif" | b"avis" => Some("avif"),
        b"crx " => Some("cr3"),
        b"M4V " => Some("m4v"),
        [b'3', b'g', ..] => Some("3gp"),
        _ => Some("mp4"),
    }
}
