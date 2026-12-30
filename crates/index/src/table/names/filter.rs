//! Conservative substring filter. Hash collisions only cause an extra block read.

use bytemuck::{Pod, Zeroable};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::table::Arena;

const PAIRS: usize = 4;
const TRIPLES: usize = 16;
const PAIR_BITS: usize = 1 << 16;
const TRIPLE_BITS: usize = 1 << 24;

/// Exact volume-wide membership can reject short misses whose block hashes collide.
/// Like the prefix bits, it keeps deleted names' bits until the volume is reloaded.
pub(in crate::table) struct Substrings(Arena<u64>);

impl Substrings {
    pub(super) fn new() -> Self {
        Self(vec![0; (PAIR_BITS + TRIPLE_BITS) / 64].into())
    }

    pub(in crate::table) fn bytes(&self) -> usize {
        self.0.capacity() * size_of::<u64>()
    }

    pub(in crate::table) fn mapped_bytes(&self) -> usize {
        self.0.mapped_bytes()
    }

    pub(in crate::table) fn back(&mut self, directory: &Path) -> io::Result<()> {
        self.0.back(directory)
    }

    pub(super) fn as_atomic_slice(&mut self) -> &[AtomicU64] {
        AtomicU64::from_mut_slice(&mut self.0)
    }

    pub(in crate::table) fn record(&mut self, name: &[u8]) {
        let bits: &mut [u64] = &mut self.0;
        for &[a, b, c] in name.array_windows() {
            record_triple(bits, word(a, b, c));
        }
        self.record_last_pair(name);
    }

    fn record_last_pair(&mut self, name: &[u8]) {
        if let [.., a, b] = name {
            insert(&mut self.0, word(*a, *b, 0) as usize);
        }
    }

    pub(in crate::table) fn might_match(&self, name: &[u8]) -> bool {
        let bits: &[u64] = &self.0;
        match name {
            [a, b] => contains(bits, word(*a, *b, 0) as usize),
            _ => name
                .array_windows()
                .all(|&[a, b, c]| contains(bits, PAIR_BITS + word(a, b, c) as usize)),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(super) struct Filter {
    bytes: [u64; 4],
    pairs: [u64; PAIRS],
    triples: [u64; TRIPLES],
}

pub(in crate::table) enum Needle {
    Empty,
    Byte(u8),
    Pair(u8, u8, usize),
    Longer { hashes: [usize; 16], len: usize },
}

impl Needle {
    pub(in crate::table) fn new(bytes: &[u8]) -> Self {
        match bytes {
            [] => Self::Empty,
            [byte] => Self::Byte(*byte),
            [a, b] => Self::Pair(*a, *b, pair(*a, *b)),
            _ => {
                let mut hashes = [0; 16];
                let len = (bytes.len() - 2).min(hashes.len());
                for (hash, &[a, b, c]) in hashes.iter_mut().zip(bytes.array_windows()) {
                    *hash = triple(a, b, c);
                }
                Self::Longer { hashes, len }
            }
        }
    }
}

impl Filter {
    pub(super) fn new(raw: &[u8], substrings: Option<&mut Substrings>) -> Self {
        if let Some(substrings) = substrings {
            let bits: &mut [u64] = &mut substrings.0;
            let filter = Self::build(raw, |word| record_triple(bits, word));
            substrings.record_last_pair(raw);
            filter
        } else {
            Self::build(raw, |_| {})
        }
    }

    pub(super) fn new_atomic(raw: &[u8], substrings: Option<&[AtomicU64]>) -> Self {
        if let Some(bits) = substrings {
            let filter = Self::build(raw, |word| record_triple_atomic(bits, word));
            if let [.., a, b] = raw {
                insert_atomic(bits, word(*a, *b, 0) as usize);
            }
            filter
        } else {
            Self::build(raw, |_| {})
        }
    }

    fn build(raw: &[u8], mut observe: impl FnMut(u32)) -> Self {
        let mut filter = Self::default();
        for &[a, b, c] in raw.array_windows() {
            let word = word(a, b, c);
            insert(&mut filter.bytes, a as usize);
            insert(&mut filter.pairs, signature::<PAIRS>(word & 0xffff));
            insert(&mut filter.triples, signature::<TRIPLES>(word));
            observe(word);
        }
        let mut last = raw.iter().rev().copied();
        if let Some(b) = last.next() {
            insert(&mut filter.bytes, b as usize);
            if let Some(a) = last.next() {
                insert(&mut filter.bytes, a as usize);
                insert(&mut filter.pairs, pair(a, b));
            }
        }
        filter
    }

    pub(super) fn might_match(&self, needle: &Needle) -> bool {
        match needle {
            Needle::Empty => true,
            Needle::Byte(byte) => contains(&self.bytes, *byte as usize),
            Needle::Pair(a, b, hash) => {
                contains(&self.bytes, *a as usize)
                    && contains(&self.bytes, *b as usize)
                    && contains(&self.pairs, *hash)
            }
            Needle::Longer { hashes, len } => hashes[..*len]
                .iter()
                .all(|&hash| contains(&self.triples, hash)),
        }
    }
}

fn record_triple(bits: &mut [u64], word: u32) {
    insert(bits, (word & 0xffff) as usize);
    insert(bits, PAIR_BITS + word as usize);
}

fn record_triple_atomic(bits: &[AtomicU64], word: u32) {
    insert_atomic(bits, (word & 0xffff) as usize);
    insert_atomic(bits, PAIR_BITS + word as usize);
}

fn insert(words: &mut [u64], bit: usize) {
    words[bit / 64] |= 1 << (bit % 64);
}

fn insert_atomic(words: &[AtomicU64], bit: usize) {
    let mask = 1u64 << (bit % 64);
    let slot = &words[bit / 64];
    if slot.load(Ordering::Relaxed) & mask == 0 {
        slot.fetch_or(mask, Ordering::Relaxed);
    }
}

fn contains(words: &[u64], bit: usize) -> bool {
    words[bit / 64] & (1 << (bit % 64)) != 0
}

fn pair(a: u8, b: u8) -> usize {
    signature::<PAIRS>(word(a, b, 0))
}

fn triple(a: u8, b: u8, c: u8) -> usize {
    signature::<TRIPLES>(word(a, b, c))
}

fn word(a: u8, b: u8, c: u8) -> u32 {
    u32::from_le_bytes([a, b, c, 0])
}

fn signature<const WORDS: usize>(word: u32) -> usize {
    (word.wrapping_mul(0x9e37_79b1) >> (32 - (WORDS * 64).ilog2())) as usize
}
