//! Sealed name segments never grow or move. A journal slice can map a segment as
//! it fills, then publish the completed columns with a pointer swap.

use super::{Arena, Filter};
use bytemuck::{Pod, Zeroable};
use std::io;
use std::path::{Path, PathBuf};

const PAYLOAD_BYTES: usize = 512 << 10;
const BLOCKS_PER_SEGMENT: usize = 2048;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Block {
    pub raw: usize,
    pub raw_len: u32,
    segment: u32,
    offset: u32,
    stored_len: u32,
    pub filter: Filter,
}

#[derive(Default)]
pub(super) struct Columns {
    data: Vec<Arena<u8>>,
    blocks: Vec<Arena<Block>>,
    count: usize,
    backing: Option<PathBuf>,
}

impl Columns {
    pub(super) fn count(&self) -> usize {
        self.count
    }

    pub(super) fn empty_with_same_backing(&self) -> Self {
        Self {
            backing: self.backing.clone(),
            ..Self::default()
        }
    }

    pub(super) fn push(&mut self, raw: usize, raw_len: usize, bytes: &[u8], filter: Filter) {
        if self
            .data
            .last()
            .is_none_or(|data| data.len() + bytes.len() > PAYLOAD_BYTES)
        {
            next_segment(&mut self.data, self.backing.as_deref());
        }
        if self.count.is_multiple_of(BLOCKS_PER_SEGMENT) {
            next_segment(&mut self.blocks, self.backing.as_deref());
        }
        let segment = (self.data.len() - 1) as u32;
        let payload = self.data.last_mut().unwrap();
        let offset = payload.len();
        payload.reserve_append(bytes.len(), false);
        payload.resize(offset + bytes.len(), 0);
        payload[offset..].copy_from_slice(bytes);
        let blocks = self.blocks.last_mut().unwrap();
        blocks.reserve_append(1, false);
        blocks.push(Block {
            raw,
            raw_len: raw_len as u32,
            segment,
            offset: offset as u32,
            stored_len: bytes.len() as u32,
            filter,
        });
        self.count += 1;
    }

    pub(super) fn get(&self, index: usize) -> Option<&Block> {
        self.blocks
            .get(index / BLOCKS_PER_SEGMENT)?
            .get(index % BLOCKS_PER_SEGMENT)
    }

    pub(super) fn bytes_for(&self, block: &Block) -> &[u8] {
        let start = block.offset as usize;
        &self.data[block.segment as usize][start..start + block.stored_len as usize]
    }

    pub(super) fn data_bytes(&self) -> usize {
        self.data.iter().map(Arena::capacity).sum::<usize>()
            + self.data.capacity() * size_of::<Arena<u8>>()
    }

    pub(super) fn block_bytes(&self) -> usize {
        self.blocks.iter().map(Arena::capacity).sum::<usize>() * size_of::<Block>()
            + self.blocks.capacity() * size_of::<Arena<Block>>()
    }

    pub(super) fn mapped_bytes(&self) -> usize {
        self.data.iter().map(Arena::mapped_bytes).sum::<usize>()
            + self.blocks.iter().map(Arena::mapped_bytes).sum::<usize>()
    }

    pub(super) fn back(&mut self, directory: &Path) -> io::Result<()> {
        self.backing = Some(directory.to_owned());
        for segment in sealed(&mut self.data) {
            segment.back_sealed(directory)?;
        }
        for segment in sealed(&mut self.blocks) {
            segment.back_sealed(directory)?;
        }
        Ok(())
    }

    pub(super) fn shrink(&mut self) {
        self.data.iter_mut().for_each(Arena::shrink_to_fit);
        self.blocks.iter_mut().for_each(Arena::shrink_to_fit);
    }

    pub(super) fn append_worker(&mut self, mut data: Vec<Arena<u8>>, blocks: Vec<Block>) {
        let base_segment = self.data.len() as u32;
        self.data.append(&mut data);
        for mut block in blocks {
            if self.count.is_multiple_of(BLOCKS_PER_SEGMENT) {
                next_segment(&mut self.blocks, self.backing.as_deref());
            }
            block.segment += base_segment;
            let dest = self.blocks.last_mut().unwrap();
            dest.reserve_append(1, false);
            dest.push(block);
            self.count += 1;
        }
    }
}

pub(super) fn push_local(
    data: &mut Vec<Arena<u8>>,
    blocks: &mut Vec<Block>,
    raw: usize,
    raw_len: usize,
    bytes: &[u8],
    filter: Filter,
) {
    if data
        .last()
        .is_none_or(|segment| segment.len() + bytes.len() > PAYLOAD_BYTES)
    {
        data.push(Arena::default());
    }
    let segment = (data.len() - 1) as u32;
    let payload = data.last_mut().unwrap();
    let offset = payload.len();
    payload.reserve_append(bytes.len(), false);
    payload.resize(offset + bytes.len(), 0);
    payload[offset..].copy_from_slice(bytes);
    blocks.push(Block {
        raw,
        raw_len: raw_len as u32,
        segment,
        offset: offset as u32,
        stored_len: bytes.len() as u32,
        filter,
    });
}

fn sealed<T>(segments: &mut [Arena<T>]) -> &mut [Arena<T>] {
    let end = segments.len().saturating_sub(1);
    &mut segments[..end]
}

fn next_segment<T: Pod>(segments: &mut Vec<Arena<T>>, directory: Option<&Path>) {
    if let Some(last) = segments.last_mut()
        && let Some(directory) = directory
    {
        // Leave this segment readable on the heap if the scratch file cannot be mapped.
        let _ = last.back_sealed(directory);
    }
    segments.push(Arena::default());
}
