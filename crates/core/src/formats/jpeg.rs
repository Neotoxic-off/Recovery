use std::io;

use super::Measured;
use super::window::Window;

const MAX_LENGTH: u64 = 256 * 1024 * 1024;
/// Longer zero runs mean erased disk space, not image data.
const MAX_ZERO_RUN: u64 = 64 * 1024;

pub fn measure(window: &mut Window) -> io::Result<Option<Measured>> {
    let limit = window.size().min(MAX_LENGTH);
    let mut position = 2;
    let mut has_frame = false;
    let mut has_scan = false;
    let mut complete = false;
    while position < limit {
        let Some([0xFF, marker]) = window.array(position)? else { break };
        match marker {
            0xFF => position += 1,
            0xD9 => {
                position += 2;
                complete = true;
                break;
            }
            0xC0..=0xCF | 0xDA..=0xFE => {
                let Some(length @ 2..) = window.u16_be(position + 2)? else { break };
                // C4, C8 and CC are tables; the other Cx markers describe the frame.
                has_frame |= matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
                position += 2 + u64::from(length);
                if marker == 0xDA {
                    has_scan = true;
                    position = skip_scan(window, position, limit)?;
                }
            }
            _ => break,
        }
    }
    let usable = has_frame && has_scan;
    Ok(usable.then_some(Measured {
        extension: "jpg",
        length: position.min(limit),
        complete,
        is_open_ended: false,
    }))
}

/// Returns the position of the first marker that is not part of the scan.
fn skip_scan(window: &mut Window, start: u64, limit: u64) -> io::Result<u64> {
    let mut position = start;
    let mut zeros = 0;
    while position < limit {
        match window.byte(position)? {
            Some(0xFF) => match window.byte(position + 1)? {
                Some(0x00 | 0xD0..=0xD7) => position += 1,
                Some(0xFF) => {}
                _ => return Ok(position),
            },
            Some(0) => {
                zeros += 1;
                if zeros > MAX_ZERO_RUN {
                    return Ok(position - MAX_ZERO_RUN);
                }
                position += 1;
                continue;
            }
            _ => {}
        }
        zeros = 0;
        position += 1;
    }
    Ok(limit)
}
