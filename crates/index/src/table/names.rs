//! Independently compressed groups in table order. Logical offsets and row numbers
//! stay unchanged, so a block can be searched with the same byte scan as the raw tail.

use super::{Arena, Offsets, SEP};
use bytemuck::{Pod, Zeroable};
use lz4_flex::block::{compress_into, decompress_into, get_maximum_output_size};
use std::io;
use std::ops::Range;
use std::path::Path;

mod filter;
use filter::Filter;
pub(super) use filter::{Needle, Substrings};

const ROWS: usize = 256;
// The 2 MiB exact filter is only worthwhile on a large volume.
const SUBSTRING_MIN_BYTES: usize = 8 << 20;

#[derive(Default)]
pub(super) struct Names {
    data: Arena<u8>,
    blocks: Arena<Block>,
    pub(super) tail: Arena<u8>,
    tail_start: usize,
    pub(super) packed: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Block {
    raw: usize,
    data: usize,
    filter: Filter,
}

#[derive(Default)]
pub(super) struct Decoder {
    buffer: Vec<u8>,
    /// The buffer belongs to exactly this storage and block.
    cached: Option<(*const Names, usize)>,
}

pub(super) struct Chunk<'a> {
    block: Option<(usize, &'a Block)>,
    names: &'a Names,
    pub(super) rows: Range<usize>,
}

impl Names {
    pub(super) fn raw(bytes: Vec<u8>) -> Self {
        Self {
            tail: bytes.into(),
            ..Self::default()
        }
    }

    pub(super) fn with_separator(packed: bool) -> Self {
        Self {
            packed,
            ..Self::raw(vec![SEP])
        }
    }

    pub(super) fn len(&self) -> usize {
        self.tail_start + self.tail.len()
    }

    pub(super) fn bytes(&self) -> usize {
        self.data.capacity() + self.tail.capacity()
    }

    pub(super) fn block_bytes(&self) -> usize {
        self.blocks.capacity() * size_of::<Block>()
    }

    pub(super) fn mapped_bytes(&self) -> usize {
        self.data.mapped_bytes() + self.tail.mapped_bytes() + self.blocks.mapped_bytes()
    }

    pub(super) fn back(&mut self, directory: &Path) -> io::Result<()> {
        self.data.back(directory)?;
        self.blocks.back(directory)?;
        self.tail.back(directory)
    }

    pub(super) fn reuse_backing(&mut self, source: &mut Self) {
        self.shrink();
        self.data.reuse_backing(&mut source.data);
        self.blocks.reuse_backing(&mut source.blocks);
    }

    pub(super) fn shrink(&mut self) {
        self.data.shrink_to_fit();
        self.tail.shrink_to_fit();
        self.blocks.shrink_to_fit();
    }

    pub(super) fn pack(&mut self, starts: &Offsets) -> Option<Substrings> {
        if self.packed || starts.len() < ROWS {
            return None;
        }
        let mut packed = Self::default();
        let mut scratch = Vec::new();
        let mut substrings = (self.len() >= SUBSTRING_MIN_BYTES).then(Substrings::new);
        packed.blocks.reserve_append(starts.len() / ROWS, false);
        let reader = starts.reader();
        for next in (ROWS..=starts.len()).step_by(ROWS) {
            let end = if next == starts.len() {
                self.len()
            } else {
                reader.at(next)
            };
            packed.seal(
                &self.tail[packed.tail_start..end],
                &mut scratch,
                false,
                substrings.as_mut(),
            );
        }
        packed.tail = self.tail[packed.tail_start..].to_owned().into();
        packed.packed = true;
        packed.shrink();
        if packed.bytes() + packed.block_bytes() + substrings.as_ref().map_or(0, Substrings::bytes)
            >= self.len()
        {
            return None;
        }
        if let Some(substrings) = &mut substrings {
            substrings.record(&packed.tail);
        }
        *self = packed;
        substrings
    }

    fn seal(
        &mut self,
        raw: &[u8],
        scratch: &mut Vec<u8>,
        compact_growth: bool,
        substrings: Option<&mut Substrings>,
    ) {
        scratch.resize(get_maximum_output_size(raw.len()), 0);
        let size = compress_into(raw, scratch).expect("LZ4 maximum output size");
        let bytes = if size < raw.len() {
            &scratch[..size]
        } else {
            raw
        };
        self.blocks.reserve_append(1, compact_growth);
        self.blocks.push(Block {
            raw: self.tail_start,
            data: self.data.len(),
            filter: Filter::new(raw, substrings),
        });
        self.tail_start += raw.len();
        let start = self.data.len();
        self.data.reserve_append(bytes.len(), compact_growth);
        self.data.resize(start + bytes.len(), 0);
        self.data[start..].copy_from_slice(bytes);
    }

    pub(super) fn before_append(
        &mut self,
        row: usize,
        scratch: &mut Vec<u8>,
        compact_growth: bool,
    ) {
        if self.packed && row == (self.blocks.len() + 1) * ROWS {
            let mut tail = std::mem::take(&mut self.tail);
            self.seal(&tail, scratch, compact_growth, None);
            tail.truncate(0);
            self.tail = tail;
        }
    }

    pub(super) fn chunk(&self, row: usize, rows: Range<usize>) -> Chunk<'_> {
        let index = row / ROWS;
        if let Some(block) = self.blocks.get(index) {
            let first = rows.start.max(index * ROWS);
            let end = rows.end.min((index + 1) * ROWS);
            Chunk {
                block: Some((index, block)),
                names: self,
                rows: first..end,
            }
        } else {
            Chunk {
                block: None,
                names: self,
                rows: rows.start.max(self.blocks.len() * ROWS)..rows.end,
            }
        }
    }

    pub(super) fn read<'a>(
        &'a self,
        row: usize,
        range: Range<usize>,
        decoder: &'a mut Decoder,
    ) -> &'a [u8] {
        self.chunk(row, row..row + 1).read(range, decoder)
    }

    pub(super) fn write(&self, mut write: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        let mut decoder = Decoder::default();
        for index in 0..self.blocks.len() {
            let range = self.blocks[index].raw..self.block_end(index);
            write(self.read(index * ROWS, range, &mut decoder))?;
        }
        write(&self.tail)
    }

    fn block_end(&self, index: usize) -> usize {
        self.blocks
            .get(index + 1)
            .map_or(self.tail_start, |next| next.raw)
    }
}

impl<'a> Chunk<'a> {
    pub(super) fn might_match(&self, needle: &Needle) -> bool {
        self.block
            .is_none_or(|(_, block)| block.filter.might_match(needle))
    }

    pub(super) fn read(&self, range: Range<usize>, decoder: &'a mut Decoder) -> &'a [u8] {
        let Some((index, block)) = self.block else {
            let start = self.names.tail_start;
            return &self.names.tail[range.start - start..range.end - start];
        };
        let next = self.names.blocks.get(index + 1);
        let end = next.map_or(self.names.data.len(), |next| next.data);
        let raw_len = self.names.block_end(index) - block.raw;
        let bytes = &self.names.data[block.data..end];
        let range = range.start - block.raw..range.end - block.raw;
        if bytes.len() == raw_len {
            return &bytes[range];
        }
        let key = (self.names as *const Names, index);
        if decoder.cached != Some(key) {
            decoder.buffer.resize(raw_len, 0);
            decompress_into(bytes, &mut decoder.buffer).expect("internally encoded LZ4 block");
            decoder.cached = Some(key);
        }
        &decoder.buffer[range]
    }
}

#[cfg(test)]
mod tests;
