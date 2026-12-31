//! LZNT1, the compression of NTFS files, described in [MS-XCA] 2.5.

use crate::bytes::u16_le;

/// Most bytes a chunk holds once decoded; each starts at a multiple of it.
const CHUNK_LENGTH: usize = 4096;
const IS_COMPRESSED: u16 = 0x8000;
const SIGNATURE: u16 = 3;

/// Decodes `input` into `output` and returns where the sound content ends: at the
/// end marker or at the first damaged chunk. The rest of `output` is zero.
pub fn decompress(input: &[u8], output: &mut [u8]) -> usize {
    output.fill(0);
    let mut position = 0;
    let mut decoded = 0;
    for (number, chunk) in output.chunks_mut(CHUNK_LENGTH).enumerate() {
        let Some(header) = u16_le(input, position) else { break };
        let end = position + usize::from(header & 0x0FFF) + 3;
        let Some(body) = input.get(position + 2..end) else { break };
        // The end marker, a zero header, has no signature either.
        if header >> 12 & 7 != SIGNATURE {
            break;
        }
        let length = if header & IS_COMPRESSED == 0 {
            copy_literals(body, chunk)
        } else {
            decode_chunk(body, chunk)
        };
        let Some(length) = length else {
            chunk.fill(0);
            break;
        };
        decoded = number * CHUNK_LENGTH + length;
        position = end;
    }
    decoded
}

fn copy_literals(body: &[u8], chunk: &mut [u8]) -> Option<usize> {
    chunk.get_mut(..body.len())?.copy_from_slice(body);
    Some(body.len())
}

/// Each byte of flags tells which of the 8 next items repeat earlier bytes.
fn decode_chunk(body: &[u8], chunk: &mut [u8]) -> Option<usize> {
    let mut length = 0;
    let mut at = 0;
    while let Some(flags) = body.get(at) {
        at += 1;
        for bit in 0..8 {
            let Some(literal) = body.get(at) else { break };
            if flags >> bit & 1 == 0 {
                *chunk.get_mut(length)? = *literal;
                length += 1;
                at += 1;
            } else {
                length = repeat(chunk, length, u16_le(body, at)?)?;
                at += 2;
            }
        }
    }
    Some(length)
}

/// Appends the earlier bytes `token` points to and returns the new length.
fn repeat(chunk: &mut [u8], length: usize, token: u16) -> Option<usize> {
    // The further in the chunk, the more bits the distance takes from the count.
    let distance_bits = length.checked_sub(1)?.checked_ilog2().map_or(4, |log| (log + 1).max(4));
    let count_bits = 16 - distance_bits;
    let distance = usize::from(token >> count_bits) + 1;
    let end = length + usize::from(token & ((1 << count_bits) - 1)) + 3;
    if distance > length || end > chunk.len() {
        return None;
    }
    // Byte by byte: the copy may overlap what it writes.
    for at in length..end {
        chunk[at] = chunk[at - distance];
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of [MS-XCA] 3.3.
    const EXAMPLE: [u8; 61] = [
        0x38, 0xB0, 0x88, 0x46, 0x23, 0x20, 0x00, 0x20, 0x47, 0x20, 0x41, 0x00, 0x10, 0xA2, 0x47,
        0x01, 0xA0, 0x45, 0x20, 0x44, 0x00, 0x08, 0x45, 0x01, 0x50, 0x79, 0x00, 0xC0, 0x45, 0x20,
        0x05, 0x24, 0x13, 0x88, 0x05, 0xB4, 0x02, 0x4A, 0x44, 0xEF, 0x03, 0x58, 0x02, 0x8C, 0x09,
        0x16, 0x01, 0x48, 0x45, 0x00, 0xBE, 0x00, 0x9E, 0x00, 0x04, 0x01, 0x18, 0x90, 0x00, 0x00,
        0x00,
    ];
    const EXAMPLE_TEXT: &[u8] = b"F# F# G A A G F# E D D E F# F# E E F# F# G A A G F# E D D E F# \
        E D D E E F# D E F# G F# D E F# G F# E D E A F# F# G A A G F# E D D E F# E D D\0";

    fn decode(input: &[u8]) -> (usize, Vec<u8>) {
        let mut output = vec![9; 2 * CHUNK_LENGTH];
        let decoded = decompress(input, &mut output);
        assert!(output[decoded..].iter().all(|byte| *byte == 0));
        (decoded, output)
    }

    #[test]
    fn the_documented_example_decodes() {
        let (decoded, output) = decode(&EXAMPLE);
        assert_eq!(&output[..decoded], EXAMPLE_TEXT);
    }

    #[test]
    fn literal_and_compressed_chunks_follow_each_other() {
        // 4096 times `a` as one byte repeated, then three bytes stored as they are.
        let input = [0x03, 0xB0, 0x02, b'a', 0xFC, 0x0F, 0x02, 0x30, 1, 2, 3, 0, 0];
        let (decoded, output) = decode(&input);
        assert_eq!(decoded, CHUNK_LENGTH + 3);
        assert!(output[..CHUNK_LENGTH].iter().all(|byte| *byte == b'a'));
        assert_eq!(output[CHUNK_LENGTH..decoded], [1, 2, 3]);
    }

    #[test]
    fn damage_ends_the_sound_content() {
        let intact = [0x02, 0x30, 1, 2, 3];
        let cases: [(&str, &[u8]); 7] = [
            ("no header", &[0x03]),
            ("chunk past the end", &[0x03, 0xB0, 0x02, b'a']),
            ("no signature", &[0x03, 0x80, 0x02, b'a', 0xFC, 0x0F]),
            ("repeats nothing", &[0x02, 0xB0, 0x01, 0xFC, 0x0F]),
            ("repeats bytes before the start", &[0x03, 0xB0, 0x02, b'a', 0x00, 0x10]),
            ("longer than a chunk", &[0x03, 0xB0, 0x02, b'a', 0xFD, 0x0F]),
            ("half an item", &[0x02, 0xB0, 0x02, b'a', 0xFC]),
        ];
        for (name, damaged) in cases {
            assert_eq!(decode(damaged).0, 0, "{name}");
            assert_eq!(decode(&[&intact, damaged].concat()).0, 3, "{name}");
        }
    }

    #[test]
    fn any_cut_or_changed_byte_is_survived() {
        for at in 0..EXAMPLE.len() {
            assert!(decode(&EXAMPLE[..at]).0 <= EXAMPLE_TEXT.len());
            for value in 0..=u8::MAX {
                let mut hostile = EXAMPLE;
                hostile[at] = value;
                decode(&hostile);
            }
        }
        assert_eq!(decode(&[0xFF; 8192]).0, 0);
    }
}
