//! MPEG streams (TS, MTS, MPG, VOB) and ASF (WMV).

use std::io;

use super::Measured;
use super::window::Window;

const SYNC: u8 = 0x47;
const PACKETS_TO_DETECT: usize = 5;
const MIN_PACKETS: u64 = 200;

const ASF_HEADER: [u8; 16] = [
    0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
const ASF_FILE_PROPERTIES: [u8; 16] = [
    0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65,
];

pub struct PacketLayout {
    length: usize,
    sync_at: usize,
    extension: &'static str,
}

/// Camcorders prefix each 188-byte packet with a 4-byte timestamp.
const LAYOUTS: [PacketLayout; 2] = [
    PacketLayout { length: 188, sync_at: 0, extension: "ts" },
    PacketLayout { length: 192, sync_at: 4, extension: "mts" },
];

pub fn packet_layout(head: &[u8]) -> Option<&'static PacketLayout> {
    LAYOUTS.iter().find(|layout| {
        (0..PACKETS_TO_DETECT)
            .all(|packet| head.get(layout.sync_at + packet * layout.length) == Some(&SYNC))
    })
}

pub fn measure_transport(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(head) = window.array::<{ super::HEAD_LENGTH }>(0)? else { return Ok(None) };
    let Some(layout) = packet_layout(&head) else { return Ok(None) };
    let packet_length = layout.length as u64;
    let mut packets = 0;
    while (packets + 1) * packet_length <= window.size()
        && window.byte(packets * packet_length + layout.sync_at as u64)? == Some(SYNC)
    {
        packets += 1;
    }
    let length = packets * packet_length;
    let extension = layout.extension;
    Ok((packets >= MIN_PACKETS).then_some(Measured {
        extension,
        length,
        complete: true,
        is_open_ended: false,
    }))
}

/// A pack of an MPEG-1 or MPEG-2 program stream, or MPEG video without a container.
pub fn is_program(head: &[u8]) -> bool {
    match head {
        [0, 0, 1, 0xBA, clock, ..] => clock & 0xF1 == 0x21 || clock & 0xC4 == 0x44,
        _ => head.starts_with(&[0, 0, 1, 0xB3]),
    }
}

pub fn is_asf(head: &[u8]) -> bool {
    head.starts_with(&ASF_HEADER)
}

pub fn measure_asf(window: &mut Window) -> io::Result<Option<Measured>> {
    let Some(header_length) = window.u64_le(16)? else { return Ok(None) };
    let end = header_length.min(window.size());
    let mut position = 30;
    while position < end {
        let Some(kind) = window.array::<16>(position)? else { break };
        let Some(length @ 24..) = window.u64_le(position + 16)? else { break };
        if kind == ASF_FILE_PROPERTIES {
            let size = window.u64_le(position + 40)?;
            return Ok(size.filter(|size| (end..=window.size()).contains(size)).map(|length| {
                Measured { extension: "wmv", length, complete: true, is_open_ended: false }
            }));
        }
        position = position.saturating_add(length);
    }
    Ok(None)
}
