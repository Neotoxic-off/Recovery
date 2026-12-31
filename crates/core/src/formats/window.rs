use std::io;

use crate::bytes::{array_at, index};
use crate::source::ReadAt;

const WINDOW_LENGTH: u64 = 64 * 1024;

/// Buffered reads for parsers that walk a file; `None` means past the end.
pub struct Window<'a> {
    input: &'a dyn ReadAt,
    start: u64,
    buffer: Vec<u8>,
}

impl<'a> Window<'a> {
    pub fn new(input: &'a dyn ReadAt) -> Self {
        Self { input, start: 0, buffer: Vec::new() }
    }

    pub fn size(&self) -> u64 {
        self.input.size()
    }

    pub fn array<const N: usize>(&mut self, at: u64) -> io::Result<Option<[u8; N]>> {
        let Some(end) = at.checked_add(N as u64).filter(|end| *end <= self.size()) else {
            return Ok(None);
        };
        if at < self.start || end > self.start + self.buffer.len() as u64 {
            self.buffer.resize(index(WINDOW_LENGTH.min(self.size() - at)), 0);
            self.start = at;
            self.input.read_at(at, &mut self.buffer)?;
        }
        Ok(array_at(&self.buffer, index(at - self.start)))
    }

    pub fn byte(&mut self, at: u64) -> io::Result<Option<u8>> {
        Ok(self.array::<1>(at)?.map(|[byte]| byte))
    }

    pub fn u16_be(&mut self, at: u64) -> io::Result<Option<u16>> {
        Ok(self.array(at)?.map(u16::from_be_bytes))
    }

    pub fn u32_be(&mut self, at: u64) -> io::Result<Option<u32>> {
        Ok(self.array(at)?.map(u32::from_be_bytes))
    }

    pub fn u32_le(&mut self, at: u64) -> io::Result<Option<u32>> {
        Ok(self.array(at)?.map(u32::from_le_bytes))
    }

    pub fn u64_le(&mut self, at: u64) -> io::Result<Option<u64>> {
        Ok(self.array(at)?.map(u64::from_le_bytes))
    }
}
