//! Dense columns with a shared high word per group and a split representation for any group
//! that needs distinct high words. The date column can omit the high word of unknown dates.

use super::Arena;
use std::{io, path::Path};

pub(super) const GROUP: usize = 64;
const SPLIT: u32 = 1 << 16;
const UNSET: u32 = u32::MAX;

#[derive(Default)]
pub(super) struct Halves<const MISSING: bool> {
    lows: Arena<u16>,
    heads: Arena<u32>,
    highs: Arena<[u16; GROUP]>,
    free: Vec<u32>,
}

#[derive(Clone, Copy)]
pub(super) struct HalvesRef<'a, const MISSING: bool> {
    lows: &'a [u16],
    heads: &'a [u32],
    highs: &'a [[u16; GROUP]],
}

impl<const MISSING: bool> HalvesRef<'_, MISSING> {
    #[inline]
    pub fn head(self, group: usize) -> u32 {
        self.heads[group]
    }

    /// Upper bound on any stored value in a group that shares one high word, or `None` if split.
    #[inline]
    pub fn group_max_raw(head: u32) -> Option<u32> {
        if head == UNSET {
            Some(1)
        } else if head < SPLIT {
            Some((head << 16) | 0xffff)
        } else {
            None
        }
    }

    #[inline]
    pub fn at_in_group(self, i: usize, head: u32) -> u32 {
        let low = self.lows[i];
        let high = if head == UNSET || (MISSING && head < SPLIT && low <= 1) {
            0
        } else if head < SPLIT {
            head
        } else {
            u32::from(self.highs[(head - SPLIT) as usize][i % GROUP])
        };
        (high << 16) | u32::from(low)
    }

    #[inline]
    pub fn at(self, i: usize) -> usize {
        self.at_in_group(i, self.heads[i / GROUP]) as usize
    }
}

impl<const MISSING: bool> Halves<MISSING> {
    pub fn with_capacity(count: usize) -> io::Result<Self> {
        let mut lows = Vec::new();
        let mut heads = Vec::new();
        lows.try_reserve_exact(count).map_err(io::Error::other)?;
        heads
            .try_reserve_exact(count.div_ceil(GROUP))
            .map_err(io::Error::other)?;
        Ok(Self {
            lows: lows.into(),
            heads: heads.into(),
            ..Self::default()
        })
    }

    pub fn reader(&self) -> HalvesRef<'_, MISSING> {
        HalvesRef {
            lows: &self.lows,
            heads: &self.heads,
            highs: &self.highs,
        }
    }

    pub fn at(&self, i: usize) -> usize {
        self.reader().at(i)
    }

    pub fn len(&self) -> usize {
        self.lows.len()
    }

    pub fn push(&mut self, value: usize, compact: bool) {
        let i = self.len();
        if i.is_multiple_of(GROUP) {
            self.heads.reserve_append(1, compact);
            self.heads
                .push(if MISSING { UNSET } else { (value as u32) >> 16 });
        }
        self.lows.reserve_append(1, compact);
        self.lows.push(0);
        self.set(i, value, compact);
    }

    pub fn set(&mut self, i: usize, value: usize, compact: bool) {
        let group = i / GROUP;
        let high = (value as u32 >> 16) as u16;
        let low = value as u16;
        let mut head = self.heads[group];
        let missing = MISSING && value <= 1;
        if MISSING && head == UNSET && !missing {
            head = u32::from(high);
            self.heads[group] = head;
        }
        if head < SPLIT && !missing && (head != u32::from(high) || (MISSING && low <= 1)) {
            let mut values = [head as u16; GROUP];
            if MISSING {
                let start = group * GROUP;
                let end = (start + GROUP).min(self.len());
                for (word, &low) in values.iter_mut().zip(&self.lows[start..end]) {
                    if low <= 1 {
                        *word = 0;
                    }
                }
            }
            let index = if let Some(index) = self.free.pop() {
                self.highs[index as usize] = values;
                index
            } else {
                let index = self.highs.len() as u32;
                self.highs.reserve_append(1, compact);
                self.highs.push(values);
                index
            };
            head = SPLIT + index;
            self.heads[group] = head;
        }
        if head >= SPLIT && head != UNSET {
            self.highs[(head - SPLIT) as usize][i % GROUP] = high;
        }
        self.lows[i] = low;
    }

    /// A newly compacted group may fit in one high word again. Its old split can be reused.
    pub fn finish_group(&mut self, len: usize) {
        if len == 0 {
            return;
        }
        let group = (len - 1) / GROUP;
        let head = self.heads[group];
        if head >= SPLIT && head != UNSET {
            let index = head - SPLIT;
            let words = &self.highs[index as usize][..len - group * GROUP];
            let base = if MISSING {
                let lows = &self.lows[group * GROUP..len];
                let base = words
                    .iter()
                    .zip(lows)
                    .find_map(|(&high, &low)| (low > 1).then_some(high));
                words
                    .iter()
                    .zip(lows)
                    .all(|(&high, &low)| {
                        if low <= 1 {
                            high == 0
                        } else {
                            Some(high) == base
                        }
                    })
                    .then_some(base.map_or(UNSET, u32::from))
            } else {
                words
                    .iter()
                    .all(|&word| word == words[0])
                    .then_some(u32::from(words[0]))
            };
            if let Some(base) = base {
                self.heads[group] = base;
                self.free.push(index);
            }
        }
    }

    pub fn finish_full_group(&mut self, len: usize) {
        if len.is_multiple_of(GROUP) {
            self.finish_group(len);
        }
    }

    pub fn truncate(&mut self, len: usize) {
        self.lows.truncate(len);
        let groups = len.div_ceil(GROUP);
        for &head in &self.heads[groups..] {
            if head >= SPLIT && head != UNSET {
                self.free.push(head - SPLIT);
            }
        }
        self.heads.truncate(groups);
    }

    pub fn shrink_to_fit(&mut self) {
        self.lows.shrink_to_fit();
        self.heads.shrink_to_fit();
        self.highs.shrink_to_fit();
        self.free.shrink_to_fit();
    }

    pub fn back(&mut self, directory: &Path) -> io::Result<()> {
        self.lows.back(directory)?;
        self.heads.back(directory)?;
        self.highs.back(directory)
    }

    pub fn bytes(&self) -> usize {
        self.lows.capacity() * size_of::<u16>()
            + self.heads.capacity() * size_of::<u32>()
            + self.highs.capacity() * size_of::<[u16; GROUP]>()
            + self.free.capacity() * size_of::<u32>()
    }

    pub fn mapped_bytes(&self) -> usize {
        self.lows.mapped_bytes() + self.heads.mapped_bytes() + self.highs.mapped_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_that_cross_a_boundary_or_compact_keep_every_offset() {
        let mut offsets = Halves::<false>::default();
        for i in 0..130 {
            offsets.push(0xFFF0 + i, false);
        }
        for i in 0..130 {
            assert_eq!(offsets.at(i), 0xFFF0 + i);
        }
        offsets.set(64, 42, true);
        assert_eq!(offsets.at(64), 42);
        assert_eq!(offsets.at(65), 0xFFF0 + 65);
        offsets.finish_group(128);
        assert_eq!(offsets.at(64), 42);
        offsets.truncate(65);
        offsets.finish_group(65);
        offsets.push(0xFFF0 + 65, true);
        assert_eq!(offsets.at(64), 42);
        assert_eq!(offsets.at(65), 0xFFF0 + 65);
    }

    #[test]
    fn unknown_dates_keep_flags_and_sparse_groups_keep_exact_values() {
        let mut words = Halves::<true>::default();
        for value in [0, 1, 0, 0x1234_0002, 0x1234_0010] {
            words.push(value, false);
        }
        assert!(words.highs.is_empty());
        words.set(2, 0x1234_0000, true);
        assert_eq!(words.at(0), 0);
        assert_eq!(words.at(1), 1);
        assert_eq!(words.at(2), 0x1234_0000);
        assert_eq!(words.at(4), 0x1234_0010);
        words.set(2, 1, true);
        words.finish_group(5);
        assert_eq!(words.free.len(), 1);
        assert_eq!(words.at(2), 1);
        assert_eq!(words.at(3), 0x1234_0002);
    }
}
