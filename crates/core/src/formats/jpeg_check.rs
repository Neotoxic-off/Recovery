//! Decodes the compressed data of baseline JPEGs without rebuilding the picture:
//! a wrong cluster in the middle breaks the codes or the number of blocks.

use std::io;

use super::verdict::Verdict;
use super::window::Window;

/// Some cameras pad the end of the compressed data.
const MAX_PADDING: u64 = 64;

struct Component {
    id: u8,
    horizontal: u32,
    vertical: u32,
}

struct Frame {
    width: u32,
    height: u32,
    components: Vec<Component>,
}

/// Canonical code table: how many codes of each length, and their symbols.
#[derive(Clone, Default)]
struct Codes {
    counts: [u16; 16],
    symbols: Vec<u8>,
}

#[derive(Default)]
struct Tables {
    dc: [Codes; 4],
    ac: [Codes; 4],
    restart_interval: u32,
}

/// One block position in the repeating unit of a scan.
struct Block {
    dc: usize,
    ac: usize,
}

struct Bits<'a, 'b> {
    window: &'a mut Window<'b>,
    position: u64,
    current: u8,
    left: u8,
}

pub fn verify(window: &mut Window) -> io::Result<Verdict> {
    let size = window.size();
    let mut tables = Tables::default();
    let mut frame = None;
    let mut decoded = 0;
    let mut position = 2;
    loop {
        let Some([0xFF, marker]) = window.array(position)? else {
            return Ok(Verdict::damaged(position, size));
        };
        if marker == 0xFF {
            position += 1;
            continue;
        }
        if marker == 0xD9 {
            let expected = frame.as_ref().map_or(1, |frame: &Frame| frame.components.len());
            let is_whole = decoded >= expected;
            return Ok(if is_whole { Verdict::Verified } else { Verdict::damaged(position, size) });
        }
        let Some(length @ 2..) = window.u16_be(position + 2)? else {
            return Ok(Verdict::damaged(position, size));
        };
        let body = position + 4;
        let end = position + 2 + u64::from(length);
        match marker {
            0xC0 | 0xC1 => frame = read_frame(window, body)?,
            0xC4 => {
                if read_codes(window, body, end, &mut tables)?.is_none() {
                    return Ok(Verdict::damaged(position, size));
                }
            }
            // shortcut: progressive and other rare codings are not decoded; add them
            // if web pictures need a full check too.
            0xC2..=0xCF if !matches!(marker, 0xC8 | 0xCC) => return Ok(Verdict::Unchecked),
            0xDD => {
                tables.restart_interval = u32::from(window.u16_be(body)?.unwrap_or(0));
            }
            0xDA => {
                let Some(frame) = &frame else { return Ok(Verdict::damaged(position, size)) };
                if frame.width == 0 || frame.height == 0 {
                    return Ok(Verdict::Unchecked);
                }
                let Some(scan) = read_scan(window, body, frame)? else {
                    return Ok(Verdict::damaged(position, size));
                };
                let count = scan.component_count;
                match decode(window, end, &scan, &tables)? {
                    Ok(next) => position = next,
                    // One scan with every color runs from top to bottom.
                    Err(units) if count == frame.components.len() => {
                        return Ok(Verdict::damaged(u64::from(units), u64::from(scan.units)));
                    }
                    Err(_) => return Ok(Verdict::damaged(position, size)),
                }
                decoded += count;
                continue;
            }
            _ => {}
        }
        position = end;
    }
}

struct Scan {
    component_count: usize,
    blocks: Vec<Block>,
    units: u32,
}

fn read_frame(window: &mut Window, body: u64) -> io::Result<Option<Frame>> {
    let Some([_, h1, h0, w1, w0, count @ 1..=4]) = window.array(body)? else { return Ok(None) };
    let mut components = Vec::new();
    for number in 0..u64::from(count) {
        let Some([id, sampling, _]) = window.array(body + 6 + number * 3)? else {
            return Ok(None);
        };
        let (horizontal, vertical) = (u32::from(sampling >> 4), u32::from(sampling & 0x0F));
        if !(1..=4).contains(&horizontal) || !(1..=4).contains(&vertical) {
            return Ok(None);
        }
        components.push(Component { id, horizontal, vertical });
    }
    let (width, height) = (u16::from_be_bytes([w1, w0]), u16::from_be_bytes([h1, h0]));
    Ok(Some(Frame { width: width.into(), height: height.into(), components }))
}

fn read_codes(
    window: &mut Window,
    mut position: u64,
    end: u64,
    tables: &mut Tables,
) -> io::Result<Option<()>> {
    while position < end {
        let Some([target, lengths @ ..]) = window.array::<17>(position)? else { return Ok(None) };
        let counts = lengths.map(u16::from);
        let total: u16 = counts.iter().sum();
        position += 17;
        let mut symbols = Vec::with_capacity(total.into());
        for _ in 0..total {
            let Some(symbol) = window.byte(position)? else { return Ok(None) };
            symbols.push(symbol);
            position += 1;
        }
        let class = if target >> 4 == 0 { &mut tables.dc } else { &mut tables.ac };
        let Some(codes) = class.get_mut(usize::from(target & 0x0F)) else { return Ok(None) };
        *codes = Codes { counts, symbols };
    }
    Ok(Some(()))
}

fn read_scan(window: &mut Window, body: u64, frame: &Frame) -> io::Result<Option<Scan>> {
    let Some(count @ 1..=4) = window.byte(body)? else { return Ok(None) };
    let max = |of: fn(&Component) -> u32| frame.components.iter().map(of).max().unwrap_or(1);
    let (widest, tallest) = (max(|part| part.horizontal), max(|part| part.vertical));
    let mut blocks = Vec::new();
    let mut units = frame.width.div_ceil(8 * widest) * frame.height.div_ceil(8 * tallest);
    for number in 0..u64::from(count) {
        let Some([id, selector]) = window.array(body + 1 + number * 2)? else { return Ok(None) };
        let Some(component) = frame.components.iter().find(|part| part.id == id) else {
            return Ok(None);
        };
        let (dc, ac) = (usize::from(selector >> 4), usize::from(selector & 0x0F));
        if dc > 3 || ac > 3 {
            return Ok(None);
        }
        // Alone in its scan, a component is stored block by block.
        let repeat = if count == 1 {
            let across = (frame.width * component.horizontal).div_ceil(widest).div_ceil(8);
            let down = (frame.height * component.vertical).div_ceil(tallest).div_ceil(8);
            units = across * down;
            1
        } else {
            component.horizontal * component.vertical
        };
        blocks.extend((0..repeat).map(|_| Block { dc, ac }));
    }
    Ok(Some(Scan { component_count: usize::from(count), blocks, units }))
}

/// The position after the scan, or the number of units read before the damage.
fn decode(
    window: &mut Window,
    start: u64,
    scan: &Scan,
    tables: &Tables,
) -> io::Result<Result<u64, u32>> {
    let mut bits = Bits { window, position: start, current: 0, left: 0 };
    for unit in 0..scan.units {
        if tables.restart_interval > 0 && unit > 0 && unit % tables.restart_interval == 0 {
            let expected = u8::try_from((unit / tables.restart_interval - 1) % 8).unwrap_or(0);
            if !bits.restart(0xD0 + expected)? {
                return Ok(Err(unit));
            }
        }
        for block in &scan.blocks {
            if bits.skip_block(&tables.dc[block.dc], &tables.ac[block.ac])?.is_none() {
                return Ok(Err(unit));
            }
        }
    }
    for position in bits.position..bits.position + MAX_PADDING {
        if let Some([0xFF, 0x01..=0xFE]) = bits.window.array(position)? {
            return Ok(Ok(position));
        }
    }
    Ok(Err(scan.units))
}

impl Bits<'_, '_> {
    /// `None` at a marker or at the end of the file.
    fn bit(&mut self) -> io::Result<Option<u8>> {
        if self.left == 0 {
            let Some(byte) = self.window.byte(self.position)? else { return Ok(None) };
            self.position += 1;
            if byte == 0xFF {
                // A zero follows every real FF; anything else is a marker.
                if self.window.byte(self.position)? != Some(0) {
                    self.position -= 1;
                    return Ok(None);
                }
                self.position += 1;
            }
            self.current = byte;
            self.left = 8;
        }
        self.left -= 1;
        Ok(Some(self.current >> self.left & 1))
    }

    fn symbol(&mut self, codes: &Codes) -> io::Result<Option<u8>> {
        let (mut code, mut first, mut index) = (0_u32, 0_u32, 0_u32);
        for count in codes.counts.map(u32::from) {
            let Some(bit) = self.bit()? else { return Ok(None) };
            code |= u32::from(bit);
            if code < first + count {
                let position = usize::try_from(index + code - first).unwrap_or(usize::MAX);
                return Ok(codes.symbols.get(position).copied());
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Ok(None)
    }

    fn skip(&mut self, count: u8) -> io::Result<Option<()>> {
        for _ in 0..count {
            if self.bit()?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }

    fn skip_block(&mut self, dc: &Codes, ac: &Codes) -> io::Result<Option<()>> {
        let Some(size @ 0..=11) = self.symbol(dc)? else { return Ok(None) };
        if self.skip(size)?.is_none() {
            return Ok(None);
        }
        let mut coefficient = 1;
        while coefficient < 64 {
            let Some(symbol) = self.symbol(ac)? else { return Ok(None) };
            let (zeros, size) = (symbol >> 4, symbol & 0x0F);
            match (zeros, size) {
                (15, 0) => {
                    coefficient += 16;
                    continue;
                }
                (_, 0) => break,
                _ => coefficient += zeros + 1,
            }
            if coefficient > 64 || self.skip(size)?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }

    fn restart(&mut self, marker: u8) -> io::Result<bool> {
        self.left = 0;
        let found = self.window.array(self.position)? == Some([0xFF, marker]);
        self.position += 2;
        Ok(found)
    }
}
