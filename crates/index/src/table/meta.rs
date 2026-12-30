use super::Halves;
use std::collections::BTreeMap;

const NOISY: u32 = 1 << 31;
const TIME: u32 = NOISY - 1;
const OUTLIER: u32 = TIME;
const EPOCH: u64 = 116_444_736_000_000_000; // Unix epoch in FILETIME ticks.
const STEP: u64 = 20_000_000;
pub(super) const META_NOISY: u64 = 1 << 63;

/// Current dates use two-second buckets. Preserve unusual dates (before 1970 or
/// past 2106) exactly so they still sort and display correctly.
#[derive(Default)]
pub(super) struct Metadata {
    /// Rotate the noisy flag to the low half to share only the high time bits of a group.
    pub words: Halves<true>,
    pub outliers: BTreeMap<usize, u64>,
}

impl Metadata {
    pub fn get(&self, i: usize) -> u64 {
        self.decode(i, (self.words.at(i) as u32).rotate_right(1))
    }

    pub fn reader(&self) -> impl Fn(usize) -> u64 + '_ {
        let words = self.words.reader();
        move |i| self.decode(i, (words.at(i) as u32).rotate_right(1))
    }

    /// Raw rotated word for a clean (non-noisy) bucketed timestamp when no outliers exist.
    #[inline]
    pub fn clean_raw_for_modified(modified: u64) -> Option<u32> {
        if modified == 0 {
            return Some(0);
        }
        let delta = modified.checked_sub(EPOCH)?;
        let bucket = delta / STEP;
        if bucket < u64::from(OUTLIER - 1) {
            Some(((bucket as u32) + 1) << 1)
        } else {
            None
        }
    }

    /// Decode a clean (bit 0 == 0), non-outlier rotated raw word into a `modified` timestamp.
    #[inline]
    pub fn decode_clean_raw(raw: u32) -> u64 {
        let bucket = raw >> 1;
        if bucket == 0 {
            0
        } else {
            EPOCH + u64::from(bucket - 1) * STEP
        }
    }

    fn decode(&self, i: usize, word: u32) -> u64 {
        let time = match word & TIME {
            0 => 0,
            OUTLIER => self.outliers[&i],
            bucket => EPOCH + u64::from(bucket - 1) * STEP,
        };
        time | (u64::from(word & NOISY) << 32)
    }

    pub fn push(&mut self, modified: u64, noisy: bool, compact: bool) {
        let i = self.words.len();
        self.words.push(0, compact);
        self.set(i, modified, noisy);
    }

    pub fn set(&mut self, i: usize, modified: u64, noisy: bool) {
        if self.word(i) & TIME == OUTLIER {
            self.outliers.remove(&i);
        }
        let time = if modified == 0 {
            0
        } else if let Some(delta) = modified.checked_sub(EPOCH)
            && delta / STEP < u64::from(OUTLIER - 1)
        {
            (delta / STEP) as u32 + 1
        } else {
            self.outliers.insert(i, modified);
            OUTLIER
        };
        self.set_word(i, time | if noisy { NOISY } else { 0 });
    }

    pub fn noisy(&self, i: usize) -> bool {
        self.word(i) & NOISY != 0
    }

    pub fn needs_modified(&self, i: usize) -> bool {
        self.word(i) & TIME == 0
    }

    pub fn set_noisy(&mut self, i: usize, noisy: bool) {
        self.set_word(i, (self.word(i) & TIME) | if noisy { NOISY } else { 0 });
    }

    pub fn clear(&mut self, i: usize) {
        if self.word(i) & TIME == OUTLIER {
            self.outliers.remove(&i);
        }
        self.set_word(i, 0);
    }

    pub fn compact(&mut self, src: usize, dst: usize) {
        if src != dst {
            self.clear(dst);
            self.set_word(dst, self.word(src));
            if let Some(modified) = self.outliers.remove(&src) {
                self.outliers.insert(dst, modified);
            }
            self.set_word(src, 0);
        }
    }

    pub fn bytes(&self) -> usize {
        self.words.bytes() + self.outliers.len() * size_of::<(usize, u64)>()
    }

    fn word(&self, i: usize) -> u32 {
        (self.words.at(i) as u32).rotate_right(1)
    }

    fn set_word(&mut self, i: usize, word: u32) {
        self.words.set(i, word.rotate_left(1) as usize, true);
    }
}
