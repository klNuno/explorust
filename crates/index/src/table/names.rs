//! Independently compressed groups in table order. Logical offsets and row numbers
//! stay unchanged, so a block can be searched with the same byte scan as the raw tail.

use super::{Arena, Offsets, SEP};
use lz4_flex::block::{compress_into, decompress_into, get_maximum_output_size};
use std::io;
use std::ops::Range;
use std::path::Path;

mod columns;
use columns::{Block, Columns};
mod filter;
use filter::Filter;
pub(super) use filter::{Needle, Substrings};

const ROWS: usize = 256;
// The 2 MiB exact filter is only worthwhile on a large volume.
const SUBSTRING_MIN_BYTES: usize = 8 << 20;

#[derive(Default)]
pub(super) struct Names {
    columns: Columns,
    pub(super) tail: Arena<u8>,
    tail_start: usize,
    pub(super) packed: bool,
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
        self.columns.data_bytes() + self.tail.capacity()
    }

    pub(super) fn block_bytes(&self) -> usize {
        self.columns.block_bytes()
    }

    pub(super) fn mapped_bytes(&self) -> usize {
        self.columns.mapped_bytes() + self.tail.mapped_bytes()
    }

    pub(super) fn back(&mut self, directory: &Path) -> io::Result<()> {
        self.columns.back(directory)?;
        self.tail.back(directory)
    }

    pub(super) fn compaction_destination(&self) -> Self {
        Self {
            columns: self.columns.empty_with_same_backing(),
            ..Self::with_separator(true)
        }
    }

    pub(super) fn shrink(&mut self) {
        self.columns.shrink();
        self.tail.shrink_to_fit();
    }

    pub(super) fn pack(&mut self, starts: &Offsets) -> Option<Substrings> {
        if self.packed || starts.len() < ROWS {
            return None;
        }
        let mut packed = Self::default();
        let mut substrings = (self.len() >= SUBSTRING_MIN_BYTES).then(Substrings::new);
        let reader = starts.reader();
        let total_blocks = starts.len() / ROWS;
        let workers = if total_blocks >= 64 {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(8)
        } else {
            1
        };
        if workers <= 1 {
            let mut scratch = Vec::new();
            for next in (ROWS..=starts.len()).step_by(ROWS) {
                let end = if next == starts.len() {
                    self.len()
                } else {
                    reader.at(next)
                };
                packed.seal(
                    &self.tail[packed.tail_start..end],
                    &mut scratch,
                    substrings.as_mut(),
                );
            }
        } else {
            let starts_len = starts.len();
            let total_len = self.len();
            let raw_all: &[u8] = &self.tail;
            let atomic_substrings = substrings.as_mut().map(Substrings::as_atomic_slice);
            let per_worker = total_blocks.div_ceil(workers);
            let parts: Vec<_> = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for worker in 0..workers {
                    let start_b = worker * per_worker;
                    if start_b >= total_blocks {
                        break;
                    }
                    let end_b = (start_b + per_worker).min(total_blocks);
                    handles.push(scope.spawn(move || {
                        let mut data = Vec::new();
                        let mut blocks = Vec::with_capacity(end_b - start_b);
                        let mut scratch = Vec::new();
                        for b in start_b..end_b {
                            let raw_start = if b == 0 { 0 } else { reader.at(b * ROWS) };
                            let raw_end = if (b + 1) * ROWS == starts_len {
                                total_len
                            } else {
                                reader.at((b + 1) * ROWS)
                            };
                            let raw = &raw_all[raw_start..raw_end];
                            scratch.resize(get_maximum_output_size(raw.len()), 0);
                            let size =
                                compress_into(raw, &mut scratch).expect("LZ4 maximum output size");
                            let bytes = if size < raw.len() {
                                &scratch[..size]
                            } else {
                                raw
                            };
                            let filter = Filter::new_atomic(raw, atomic_substrings);
                            columns::push_local(
                                &mut data,
                                &mut blocks,
                                raw_start,
                                raw.len(),
                                bytes,
                                filter,
                            );
                        }
                        (data, blocks)
                    }));
                }
                handles
                    .into_iter()
                    .map(|handle| handle.join().expect("name pack worker"))
                    .collect()
            });
            for (data, blocks) in parts {
                packed.columns.append_worker(data, blocks);
            }
            packed.tail_start = if total_blocks * ROWS == starts_len {
                total_len
            } else {
                reader.at(total_blocks * ROWS)
            };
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

    fn seal(&mut self, raw: &[u8], scratch: &mut Vec<u8>, substrings: Option<&mut Substrings>) {
        scratch.resize(get_maximum_output_size(raw.len()), 0);
        let size = compress_into(raw, scratch).expect("LZ4 maximum output size");
        let bytes = if size < raw.len() {
            &scratch[..size]
        } else {
            raw
        };
        self.columns.push(
            self.tail_start,
            raw.len(),
            bytes,
            Filter::new(raw, substrings),
        );
        self.tail_start += raw.len();
    }

    pub(super) fn before_append(&mut self, row: usize, scratch: &mut Vec<u8>) {
        if self.packed && row == (self.columns.count() + 1) * ROWS {
            let mut tail = std::mem::take(&mut self.tail);
            self.seal(&tail, scratch, None);
            tail.truncate(0);
            self.tail = tail;
        }
    }

    pub(super) fn chunk(&self, row: usize, rows: Range<usize>) -> Chunk<'_> {
        let index = row / ROWS;
        if let Some(block) = self.columns.get(index) {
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
                rows: rows.start.max(self.columns.count() * ROWS)..rows.end,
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
        for index in 0..self.columns.count() {
            let block = self.columns.get(index).unwrap();
            let range = block.raw..block.raw + block.raw_len as usize;
            write(self.read(index * ROWS, range, &mut decoder))?;
        }
        write(&self.tail)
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
        let raw_len = block.raw_len as usize;
        let bytes = self.names.columns.bytes_for(block);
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
