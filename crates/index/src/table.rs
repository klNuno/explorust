//! The names of one volume in a compact table. Each MFT record number indexes a slot
//! (parent record, name index with flags); per name, `meta` holds the noisy bit and recency, so a
//! query reads only sequential arrays until its best hits are known; the names live once, folded (`fold`, each
//! name after a `\n`), with compact case marks for reconstructing the original names. Published
//! volumes seal the folded bytes into independent compressed blocks, keeping logical offsets and
//! row order for the prefix and substring scans.

use crate::fold;
use memchr::{memmem, memrchr_iter};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::Path;

mod arena;
use arena::Arena;
mod names;
use names::{Chunk, Decoder, Names, Needle, Substrings};
mod halves;
use halves::{Halves, HalvesRef};
type Offsets = Halves<false>;

mod case;
mod meta;
use meta::{META_NOISY, Metadata};
mod records;
use records::Records;
mod slots;
use slots::{FREE, PRUNED, Slot, Slots};
mod scoped;
pub use scoped::ScopedScan;
mod snapshot;
pub use snapshot::{Snapshot, SnapshotCursor};
#[cfg(test)]
mod bench;
#[cfg(any(windows, test))]
mod reconcile;
#[cfg(any(windows, test))]
pub use reconcile::reconcile;

pub const SEP: u8 = b'\n';
/// The root directory's MFT record number on NTFS.
pub const ROOT: u32 = 5;
const NONE: u32 = u32::MAX;
const DIR: u32 = 1 << 31;
const NOISY: u32 = 1 << 30;
const IDX: u32 = (1 << 29) - 1;
const COMPACTION_SLICE: usize = 16_384;
const PREFIX_WORDS: usize = (1 << 16) / u64::BITS as usize;
/// Folders whose contents are left out of the table: the component store holds a large share of a
/// Windows volume's names (long ones), none of them anything a user opens.
const PRUNE_NAMES: [&str; 1] = ["winsxs"];

/// Folder names whose contents rank after everything else (Windows Search leaves them out).
const NOISY_NAMES: [&str; 9] = ["windows", "appdata", "$recycle.bin", "winsxs", "node_modules", ".git", "programdata", "system volume information", "target"];

/// The compacted prefix ends at `kept` and `bytes`. The original suffix starts at `next`.
struct Compaction {
    kept: usize,
    next: usize,
    bytes: usize,
    packed: Option<Names>,
    order: scoped::RecordOrder,
}

#[must_use = "keep the step alive until after releasing the volume write lock"]
pub struct CompactionStep {
    pub more: bool,
    _retired: Option<Names>,
}

#[derive(Default)]
pub struct Table {
    slots: Slots,
    case: case::Case,
    fold: Names,
    /// Prefixes ever inserted; keeping deleted ones only allows an unnecessary scan.
    prefixes: Vec<u64>,
    substrings: Option<Substrings>,
    starts: Offsets,
    /// First folded byte of each name, so common prefixes don't fault in the full arena.
    initials: Arena<u8>,
    recs: Records,
    meta: Metadata,
    live: usize,
    dead: usize,
    compaction: Option<Compaction>,
    /// The initial build grows geometrically until the table is trimmed for publication.
    compact_growth: bool,
    /// Records of the folders named in PRUNE_NAMES (their contents are not kept).
    prune_roots: Vec<u32>,
    /// Scoped coverage starts only after the initial scan, journal catch-up and alias discovery.
    pub journal_current: bool,
    pub initial_links_complete: bool,
    /// Parents seen with an alias this single-name table cannot guarantee. Keep them through
    /// the current scan so an old observation still routes the scope to Windows Search.
    alias_parents: HashSet<u32>,
    aliases: BTreeMap<u32, Vec<scoped::Alias>>,
    initial_link_changes: HashSet<u32>,
    arena_revision: u64,
    tree_revision: u64,
    /// Prefix that can be visited in MFT order without changing the order of name rows.
    ordered_names: usize,
    /// A journal change may have introduced a name in any directory until its links are read.
    pending_links: HashSet<u32>,
    /// Files pruned since the last `take_pruned_files`: a hard link of theirs may sit outside
    /// the pruned tree (System32 binaries are links into WinSxS), looked up by the service.
    pruned_files: Vec<u32>,
    /// This table's number: a table made by a reload has another, so work begun on the old one
    /// is not written into it.
    id: u64,
    /// Links lookups running on this table, and the records the journal touched while one ran:
    /// a lookup's result for such a record is stale.
    watchers: usize,
    /// Record -> the touch count when the journal last changed it; `touches` counts them.
    touched: std::collections::HashMap<u32, u64>,
    touches: u64,
}

/// What a record holds, compared across a hard link lookup made without the lock (compaction
/// renumbers names, so the name itself is compared).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecState {
    Free,
    Pruned,
    Named(u32, String),
}

static TABLES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A match before its path is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Found {
    pub key: SortKey,
    pub rec: u32,
}

impl Found {
    pub fn rank(&self) -> u8 {
        self.key.0 & 3
    }
    pub fn noisy(&self) -> bool {
        self.key.0 >= 4
    }

    pub fn modified(&self) -> u64 {
        let (_, Reverse(modified)) = self.key;
        modified
    }
}

/// Clean before noisy, then match rank, then newest first at the index's stored precision.
pub type SortKey = (u8, Reverse<u64>);

fn word_start(prev: u8) -> bool {
    matches!(prev, b' ' | b'.' | b'-' | b'_' | b'(' | b'[' | b'+' | b',')
}

/// The default Vec growth can double every arena at once on the first journal insert after
/// `shrink`. Give large arrays headroom for future writes without committing another table.
fn reserve_append<T>(vec: &mut Vec<T>, count: usize, compact: bool) {
    let required = vec.len() + count;
    if required > vec.capacity() {
        if compact {
            let headroom = (vec.capacity() / 16).max(4096 / size_of::<T>());
            vec.reserve_exact((vec.capacity() + headroom).max(required) - vec.len());
        } else {
            vec.reserve(count);
        }
    }
}

impl Table {
    pub fn new() -> Table {
        Table { fold: Names::with_separator(false), id: TABLES.fetch_add(1, std::sync::atomic::Ordering::Relaxed), ..Default::default() }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn cover_mft_records(&mut self, highest: u64) {
        self.recs.cover(highest);
    }

    pub fn state(&self, rec: u32) -> RecState {
        match self.slots.get(rec as usize) {
            None => RecState::Free,
            Some(s) if s.name != NONE => RecState::Named(s.parent, self.name(rec).unwrap_or_default()),
            Some(s) if s.parent == NONE => RecState::Pruned,
            Some(_) => RecState::Free,
        }
    }

    /// A file whose links were looked up and none is outside the pruned trees: its kept name is
    /// gone (renamed or unlinked into the tree), so it leaves the table as a pruned record.
    pub fn prune(&mut self, rec: u32) {
        if self.slots.get(rec as usize).is_some_and(|s| s.name != NONE && s.name & DIR == 0) {
            self.remove(rec);
            self.slots.set(rec as usize, PRUNED);
        }
    }

    /// A links lookup begins (`true`) or ends on this table; the touched set lives while one runs.
    pub fn watch_touches(&mut self, on: bool) {
        if on {
            self.watchers += 1;
        } else {
            self.watchers = self.watchers.saturating_sub(1);
            if self.watchers == 0 {
                self.touched = Default::default();
            }
        }
    }

    /// The journal changed `rec` (called for every record it applies).
    pub fn touch(&mut self, rec: u32) {
        if self.watchers > 0 {
            self.touches += 1;
            self.touched.insert(rec, self.touches);
        }
    }

    /// Where the journal stands, for a lookup to snapshot with its records.
    pub fn touches(&self) -> u64 {
        self.touches
    }

    /// The journal changed `rec` after a lookup's snapshot taken at `since`.
    pub fn touched_since(&self, rec: u32, since: u64) -> bool {
        self.touched.get(&rec).is_some_and(|&n| n > since)
    }

    /// A rename or hard-link change can invalidate the kept name or expose a new alias.
    pub fn recheck_links(&mut self, rec: u32) {
        if self.slots.get(rec as usize).is_some_and(|s| s.parent == NONE || s.name != NONE && s.name & DIR == 0)
            && !self.pruned_files.contains(&rec) {
            self.pruned_files.push(rec);
        }
    }

    pub fn require_link_lookup(&mut self, rec: u32) {
        self.mark_link_change(rec);
        self.pending_links.insert(rec);
    }

    fn mark_link_change(&mut self, rec: u32) {
        if !self.initial_links_complete && self.watchers > 0 {
            self.initial_link_changes.insert(rec);
        }
    }

    pub fn set_initial_aliases(&mut self, rec: u32, names: Vec<(u32, String)>) {
        if !self.initial_link_changes.contains(&rec) {
            self.set_aliases(rec, names);
        }
    }

    pub fn finish_initial_links(&mut self) {
        self.initial_links_complete = true;
        self.initial_link_changes = HashSet::new();
    }

    pub fn finish_link_lookup(&mut self, rec: u32) {
        self.pending_links.remove(&rec);
    }

    pub fn mark_alias_parents(&mut self, parents: impl IntoIterator<Item = u32>) {
        self.alias_parents.extend(parents);
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Allocated bytes for the table's main arenas, including overflow payloads.
    pub fn bytes(&self) -> usize {
        self.arena_bytes().into_iter().map(|(_, bytes)| bytes).sum()
    }

    /// Put the large columns in private scratch files, leaving any failed column on the heap.
    pub fn back_arenas(&mut self, directory: &Path) -> std::io::Result<()> {
        self.fold.back(directory)?;
        self.slots.back(directory)?;
        self.starts.back(directory)?;
        self.meta.words.back(directory)?;
        self.recs.back(directory)?;
        self.case.marks.back(directory)?;
        if let Some(substrings) = &mut self.substrings {
            substrings.back(directory)?;
        }
        self.initials.back(directory)
    }

    pub fn mapped_bytes(&self) -> usize {
        self.fold.mapped_bytes() + self.slots.mapped_bytes() + self.starts.mapped_bytes()
            + self.meta.words.mapped_bytes() + self.recs.mapped_bytes() + self.case.marks.mapped_bytes()
            + self.initials.mapped_bytes()
            + self.substrings.as_ref().map_or(0, Substrings::mapped_bytes)
    }

    pub fn compress_names(&mut self) {
        let was_packed = self.fold.packed;
        if self.compaction.is_none() && let Some(substrings) = self.fold.pack(&self.starts) {
            self.substrings = Some(substrings);
        }
        if self.fold.packed && !was_packed {
            let record = self.recs.reader();
            let mut order = scoped::RecordOrder::default();
            for row in 0..self.starts.len() {
                if !order.push(row, record(row)) {
                    break;
                }
            }
            self.ordered_names = order.end;
        }
    }

    fn arena_bytes(&self) -> [(&'static str, usize); 10] {
        let compacted = self.compaction.as_ref().and_then(|cursor| cursor.packed.as_ref());
        [
            ("slots", self.slots.bytes()),
            ("case", self.case.bytes()),
            ("fold", self.fold.bytes() + compacted.map_or(0, Names::bytes)),
            ("name_blocks", self.fold.block_bytes() + compacted.map_or(0, Names::block_bytes)),
            ("prefixes", self.prefixes.capacity() * size_of::<u64>()),
            ("substrings", self.substrings.as_ref().map_or(0, Substrings::bytes)),
            ("starts", self.starts.bytes()),
            ("initials", self.initials.capacity()),
            ("recs", self.recs.bytes()),
            ("meta", self.meta.bytes()),
        ]
    }

    pub fn shrink(&mut self) {
        self.compact_growth = true;
        self.slots.shrink_to_fit();
        self.case.marks.shrink_to_fit();
        self.fold.shrink();
        self.starts.shrink_to_fit();
        self.initials.shrink_to_fit();
        self.recs.shrink_to_fit();
        self.meta.words.shrink_to_fit();
    }

    fn name_range(&self, i: usize) -> (usize, usize) {
        let s = self.starts.at(i);
        let end = match &self.compaction {
            Some(cursor) if i + 1 == cursor.kept => cursor.bytes,
            _ if i + 1 < self.starts.len() => self.starts.at(i + 1),
            _ => self.fold.len(),
        };
        (s, end - 1)
    }

    fn name_indices(&self) -> [Range<usize>; 2] {
        let len = self.starts.len();
        match &self.compaction {
            Some(cursor) => [0..cursor.kept, cursor.next..len],
            None => [0..len, len..len],
        }
    }

    pub fn name(&self, rec: u32) -> Option<String> {
        self.name_with(rec, &mut Decoder::default())
    }

    fn name_with(&self, rec: u32, decoder: &mut Decoder) -> Option<String> {
        let s = self.slots.get(rec as usize)?;
        if s.name == NONE {
            return None;
        }
        let row = (s.name & IDX) as usize;
        let f = std::str::from_utf8(self.folded_at(row, decoder)).ok()?;
        Some(self.case.unfold(row, f))
    }

    fn folded_at<'a>(&'a self, row: usize, decoder: &'a mut Decoder) -> &'a [u8] {
        let (start, end) = self.name_range(row);
        self.name_storage(row).read(row, start..end, decoder)
    }

    fn name_storage(&self, row: usize) -> &Names {
        self.compaction.as_ref().filter(|cursor| row < cursor.kept)
            .and_then(|cursor| cursor.packed.as_ref()).unwrap_or(&self.fold)
    }

    fn name_chunk(&self, row: usize, rows: Range<usize>) -> Chunk<'_> {
        self.name_storage(row).chunk(row, rows)
    }

    pub fn is_dir(&self, rec: u32) -> bool {
        self.slots.get(rec as usize).is_some_and(|s| s.name != NONE && s.name & DIR != 0)
    }

    pub fn has_name(&self, rec: u32) -> bool {
        self.slots.get(rec as usize).is_some_and(|s| s.name != NONE)
    }

    pub fn needs_modified(&self, rec: u32) -> bool {
        self.slots.get(rec as usize).is_some_and(|s| s.name != NONE && self.meta.needs_modified((s.name & IDX) as usize))
    }

    /// Updates a named file's last write time. An unavailable read preserves the known time.
    pub fn set_modified(&mut self, rec: u32, modified: i64) -> bool {
        let Some(s) = self.slots.get(rec as usize).filter(|s| s.name != NONE && modified > 0) else { return false };
        let i = (s.name & IDX) as usize;
        self.meta.set(i, modified as u64, self.meta.noisy(i));
        true
    }

    /// Files pruned since the last call (their record numbers), for the hard link lookup.
    pub fn take_pruned_files(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.pruned_files)
    }

    /// True when a name under `parent` would be left out (a prune root or inside one).
    pub fn pruned_parent(&self, parent: u32) -> bool {
        self.prune_roots.contains(&parent) || self.slots.get(parent as usize).is_some_and(|p| p.parent == NONE && p.name == NONE)
    }

    /// Adds or updates record `rec`: a new name or parent replaces the old one. A name inside a
    /// pruned tree does not replace a kept name outside it: a file with hard links on both sides
    /// keeps its outside one (the journal reports changes under either name).
    pub fn upsert(&mut self, rec: u32, parent: u32, name: &str, dir: bool, attrs_noisy: bool, modified: i64) {
        self.upsert_record(rec, parent, name, dir, attrs_noisy, modified, true);
    }

    fn upsert_record(&mut self, rec: u32, parent: u32, name: &str, dir: bool, attrs_noisy: bool, modified: i64, respect_pruning: bool) {
        if rec == NONE || name.is_empty() || name.contains('\n') {
            return;
        }
        let r = rec as usize;
        if r >= self.slots.len() {
            self.slots.resize(r + 1, self.compact_growth);
        }
        let old = self.slots.at(r);
        if respect_pruning && self.pruned_parent(parent) {
            if !dir && old.name != NONE && !self.walk_pruned(rec) {
                self.set_modified(rec, modified);
                return;
            }
            self.remove(rec);
            self.slots.set(r, PRUNED);
            if !dir {
                self.pruned_files.push(rec);
            }
            return;
        }
        if dir && PRUNE_NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)) && !self.prune_roots.contains(&rec) {
            self.prune_roots.push(rec);
        }
        let noisy = attrs_noisy || name.starts_with('$') || NOISY_NAMES.iter().any(|n| n.eq_ignore_ascii_case(name));
        let under = noisy || self.slots.get(parent as usize).is_some_and(|p| {
            p.name != NONE && self.meta.noisy((p.name & IDX) as usize)
        });
        let flags = if dir { DIR } else { 0 } | if noisy { NOISY } else { 0 };
        let mut time = modified.max(0) as u64;
        if old.name != NONE {
            let oi = (old.name & IDX) as usize;
            if time == 0 {
                time = self.meta.get(oi) & !META_NOISY;
            }
            if old.parent == parent && self.name(rec).as_deref() == Some(name) {
                self.slots.set(r, Slot { name: (old.name & IDX) | flags, ..old });
                self.meta.set(oi, time, under);
                if (old.name ^ flags) & DIR != 0 {
                    self.tree_revision = self.tree_revision.wrapping_add(1);
                }
                return;
            }
            self.recs.set(oi, NONE);
            self.case.remove(oi);
            self.meta.clear(oi);
            self.dead += 1;
            self.live -= 1;
        }
        let idx = self.starts.len() as u32;
        self.fold.before_append(idx as usize, &mut Vec::new());
        let start = self.fold.len();
        self.starts.push(start, self.compact_growth);
        self.recs.push(rec, self.compact_growth);
        self.meta.push(time, under, self.compact_growth);
        let tail = &mut self.fold.tail;
        let tail_start = tail.len();
        tail.reserve_append(name.len() + 1, self.compact_growth);
        self.case.marks.reserve_append(1, self.compact_growth);
        self.case.marks.push(0);
        tail.resize(tail_start + name.len(), 0);
        fold::fold_into(name, &mut tail[tail_start..], |at| self.case.mark(idx as usize, name.len(), at));
        if let Some(substrings) = &mut self.substrings {
            substrings.record(&tail[tail_start..]);
        }
        self.initials.reserve_append(1, self.compact_growth);
        self.initials.push(tail[tail_start]);
        if let [a, b, ..] = tail[tail_start..] {
            let (word, bit) = prefix_bit(a, b);
            if self.prefixes.is_empty() {
                self.prefixes.resize(PREFIX_WORDS, 0);
            }
            self.prefixes[word] |= bit;
        }
        tail.push(SEP);
        self.slots.set(r, Slot { parent, name: idx | flags });
        if dir || old.name != NONE && old.name & DIR != 0 {
            self.tree_revision = self.tree_revision.wrapping_add(1);
        }
        self.live += 1;
    }

    pub fn remove(&mut self, rec: u32) {
        self.mark_link_change(rec);
        self.aliases.remove(&rec);
        let Some(s) = self.slots.get(rec as usize) else { return };
        self.slots.set(rec as usize, FREE);
        if s.name == NONE {
            // A deleted file inside a pruned tree is free, not pruned (a lookup then sees the change).
            return;
        }
        if s.name & DIR != 0 {
            self.tree_revision = self.tree_revision.wrapping_add(1);
        }
        self.recs.set((s.name & IDX) as usize, NONE);
        self.case.remove((s.name & IDX) as usize);
        self.meta.clear((s.name & IDX) as usize);
        self.dead += 1;
        self.live -= 1;
    }

    /// Move one batch of names. Drop the returned step after releasing the write lock.
    pub fn compact_pending_slice(&mut self) -> CompactionStep {
        // A busy journal can rename files indefinitely without issuing any deletes. Reclaim
        // the old names in either case, after enough edits to amortize scanning the arena.
        if self.compaction.is_none() && (self.dead < 200_000 || self.dead <= self.live / 8) {
            return CompactionStep { more: false, _retired: None };
        }
        self.compact_slice(COMPACTION_SLICE)
    }

    /// Compact and trim the arenas during the initial scan, before publishing the table.
    pub fn compact(&mut self) {
        if self.dead == 0 && self.compaction.is_none() {
            return;
        }
        // A journal edit can have left a dead row in an already compacted prefix.
        while self.dead != 0 || self.compaction.is_some() {
            drop(self.compact_slice(usize::MAX));
        }
        self.shrink();
    }

    fn compact_slice(&mut self, names: usize) -> CompactionStep {
        self.arena_revision = self.arena_revision.wrapping_add(1);
        let mut cursor = self.compaction.take().unwrap_or_else(|| Compaction {
            kept: 0,
            next: 0,
            bytes: usize::from(self.fold.packed || self.fold.tail.first() == Some(&SEP)),
            packed: self.fold.packed.then(|| self.fold.compaction_destination()),
            order: scoped::RecordOrder::default(),
        });
        let mut decoder = Decoder::default();
        let mut scratch = Vec::new();
        let end = cursor.next.saturating_add(names).min(self.starts.len());
        for i in cursor.next..end {
            let rec = self.recs.get(i);
            if rec == NONE {
                self.dead -= 1;
                continue;
            }
            let (a, b) = self.name_range(i);
            let base = cursor.bytes;
            if let Some(packed) = &mut cursor.packed {
                cursor.order.push(cursor.kept, rec);
                packed.before_append(cursor.kept, &mut scratch);
                let name = self.fold.read(i, a..b + 1, &mut decoder);
                let end = packed.tail.len();
                packed.tail.resize(end + name.len(), 0);
                packed.tail[end..].copy_from_slice(name);
            } else if base != a {
                self.fold.tail.copy_within(a..=b, base);
            }
            let slot = self.slots.at(rec as usize);
            self.slots.set(rec as usize, Slot { name: (slot.name & !IDX) | cursor.kept as u32, ..slot });
            self.starts.set(cursor.kept, base, self.compact_growth);
            self.initials[cursor.kept] = self.initials[i];
            self.recs.set(cursor.kept, rec);
            self.meta.compact(i, cursor.kept);
            self.case.compact(i, cursor.kept);
            cursor.bytes += b + 1 - a;
            cursor.kept += 1;
            self.starts.finish_full_group(cursor.kept);
            self.meta.words.finish_full_group(cursor.kept);
        }
        if end < self.starts.len() {
            cursor.next = end;
            self.compaction = Some(cursor);
            return CompactionStep { more: true, _retired: None };
        }
        // Keep capacity for future churn. Reallocating live arrays can move an entire arena
        // under the volume lock, even when shrinking.
        let Compaction { kept, bytes: base, packed, order, .. } = cursor;
        let retired = if let Some(packed) = packed {
            self.ordered_names = order.end;
            Some(std::mem::replace(&mut self.fold, packed))
        } else {
            self.fold.tail.truncate(base);
            None
        };
        self.case.marks.truncate(kept);
        self.starts.truncate(kept);
        self.starts.finish_group(kept);
        self.initials.truncate(kept);
        self.recs.truncate(kept);
        self.meta.words.truncate(kept);
        self.meta.words.finish_group(kept);
        CompactionStep { more: false, _retired: retired }
    }

    /// Sets the inherited noisy bit of every record from its folders and drops the names inside
    /// pruned folders (after the MFT load); returns how many names were dropped.
    pub fn settle(&mut self) -> usize {
        let mut pruned = 0;
        if !self.prune_roots.is_empty() {
            for r in 0..self.slots.len() as u32 {
                let slot = self.slots.at(r as usize);
                if slot.name != NONE && self.walk_pruned(r) {
                    if slot.name & DIR == 0 {
                        self.pruned_files.push(r);
                    } else {
                        self.tree_revision = self.tree_revision.wrapping_add(1);
                    }
                    let i = (slot.name & IDX) as usize;
                    self.recs.set(i, NONE);
                    self.case.remove(i);
                    self.meta.clear(i);
                    self.slots.set(r as usize, PRUNED);
                    self.dead += 1;
                    self.live -= 1;
                    pruned += 1;
                }
            }
            if pruned > 0 {
                self.compact();
            }
        }
        let slots_len = self.slots.len();
        // 2 bits per slot: 0 unknown, 1 clean, 2 noisy.
        let mut noisy_cache = vec![0u64; slots_len.div_ceil(32)];
        let get_cache = |cache: &[u64], rec: usize| -> u8 {
            if rec >= slots_len {
                return 0;
            }
            ((cache[rec >> 5] >> ((rec & 31) << 1)) & 3) as u8
        };
        let set_cache = |cache: &mut [u64], rec: usize, state: u8| {
            if rec < slots_len {
                let shift = (rec & 31) << 1;
                let word = &mut cache[rec >> 5];
                *word = (*word & !(3u64 << shift)) | (u64::from(state) << shift);
            }
        };
        for r in 0..slots_len as u32 {
            let slot = self.slots.at(r as usize);
            if slot.name == NONE {
                continue;
            }
            let u = if slot.name & NOISY != 0 {
                if slot.name & DIR != 0 {
                    set_cache(&mut noisy_cache, r as usize, 2);
                }
                true
            } else if r == ROOT || slot.parent == r {
                if slot.name & DIR != 0 {
                    set_cache(&mut noisy_cache, r as usize, 1);
                }
                false
            } else {
                match get_cache(&noisy_cache, slot.parent as usize) {
                    1 => false,
                    2 => true,
                    _ => {
                        let mut cur = slot.parent;
                        let mut path = [0usize; 64];
                        let mut depth = 0usize;
                        let mut found = false;
                        for _ in 0..64 {
                            match get_cache(&noisy_cache, cur as usize) {
                                1 => break,
                                2 => {
                                    found = true;
                                    break;
                                }
                                _ => {}
                            }
                            let Some(s) = self.slots.get(cur as usize) else { break };
                            if s.name == NONE {
                                break;
                            }
                            if s.name & NOISY != 0 {
                                found = true;
                                path[depth] = cur as usize;
                                depth += 1;
                                break;
                            }
                            path[depth] = cur as usize;
                            depth += 1;
                            if cur == ROOT || s.parent == cur {
                                break;
                            }
                            cur = s.parent;
                        }
                        let state = 1 + u8::from(found);
                        for &node in &path[..depth] {
                            set_cache(&mut noisy_cache, node, state);
                        }
                        found
                    }
                }
            };
            let idx = (slot.name & IDX) as usize;
            if self.meta.noisy(idx) != u {
                self.meta.set_noisy(idx, u);
            }
        }
        pruned
    }

    /// True when a folder above the record is a prune root.
    fn walk_pruned(&self, rec: u32) -> bool {
        let mut r = rec;
        for _ in 0..64 {
            let Some(s) = self.slots.get(r as usize) else { return false };
            if s.name == NONE || r == ROOT || s.parent == r {
                return false;
            }
            let p = self.slots.get(s.parent as usize).unwrap_or(FREE);
            if self.prune_roots.contains(&s.parent) || (p.parent == NONE && p.name == NONE) {
                return true;
            }
            r = s.parent;
        }
        false
    }

    /// True when the record or one of its folders is noisy, by walking up.
    fn walk_noisy(&self, mut rec: u32) -> bool {
        for _ in 0..64 {
            let Some(s) = self.slots.get(rec as usize) else { return false };
            if s.name == NONE {
                return false;
            }
            if s.name & NOISY != 0 {
                return true;
            }
            if rec == ROOT || s.parent == rec {
                return false;
            }
            rec = s.parent;
        }
        false
    }

    /// The path of `rec` below the volume root, with `\` separators, or None when a folder of it
    /// is missing.
    pub fn path(&self, rec: u32, root: &str) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut decoder = Decoder::default();
        let mut r = rec;
        for _ in 0..256 {
            if r == ROOT {
                let mut p = root.to_string();
                for (i, n) in parts.iter().rev().enumerate() {
                    if i > 0 {
                        p.push('\\');
                    }
                    p.push_str(n);
                }
                return Some(p);
            }
            let s = self.slots.get(r as usize)?;
            if s.name == NONE {
                return None;
            }
            parts.push(self.name_with(r, &mut decoder)?);
            if s.parent == r {
                return None;
            }
            r = s.parent;
        }
        None
    }

    /// The best `max` matches of the folded query `q`, sorted.
    pub fn query(&self, q: &str, max: usize) -> Vec<Found> {
        self.query_where(q, max, None)
    }
    /// Query only the descendants of a known scope. A prune root or any ancestor of one has
    /// incomplete coverage. Resolve folder names to record IDs before ranking any matches.
    pub fn query_scope(&self, q: &str, max: usize, root: &str, path: &str) -> Option<Vec<Found>> {
        if !self.journal_current || !self.initial_links_complete || !self.pending_links.is_empty() {
            return None;
        }
        let path = path.trim_end_matches('\\');
        let scope = if path.eq_ignore_ascii_case(root.trim_end_matches('\\')) {
            ROOT
        } else {
            self.scoped_record(root, path)?
        };
        if self.prune_roots.iter().any(|&rec| {
            self.is_dir(rec) && (rec == scope || self.descends_from(rec, scope) || self.descends_from(scope, rec))
        }) {
            return None;
        }
        if self.alias_parents.iter().any(|&parent| parent == scope || self.descends_from(parent, scope)) {
            return None;
        }
        Some(self.query_where(q, max, Some(scope)))
    }

    fn descends_from(&self, rec: u32, ancestor: u32) -> bool {
        self.ancestry(ancestor)(rec)
    }

    fn ancestry(&self, ancestor: u32) -> impl Fn(u32) -> bool + '_ {
        let slot_at = self.slots.reader();
        move |mut rec| {
            for _ in 0..256 {
                if rec == ROOT {
                    return false;
                }
                let Some(slot) = slot_at(rec as usize).filter(|s| s.name != NONE) else { return false };
                rec = slot.parent;
                if rec == ancestor {
                    return true;
                }
            }
            false
        }
    }

    fn query_where(&self, q: &str, max: usize, scope: Option<u32>) -> Vec<Found> {
        let q = q.as_bytes();
        if q.is_empty() || q.contains(&SEP) || max == 0 {
            return Vec::new();
        }
        if q.len() > 1 && self.substrings.as_ref().is_some_and(|substrings| !substrings.might_match(q)) {
            return Vec::new();
        }
        let mut top = Top::new(max);
        let starts = self.starts.reader();
        let records = self.recs.reader();
        let meta = self.meta.reader();
        let mut decoder = Decoder::default();
        let needle = Needle::new(q);
        // Name prefixes: one pass over the name starts, cheaper than memmem when most names match.
        let (q0, tail) = (q[0], &q[1..]);
        let indices = self.name_indices();
        let prefix_possible = tail.first().is_none_or(|&q1| {
            let (word, bit) = prefix_bit(q0, q1);
            self.prefixes.get(word).is_some_and(|mask| mask & bit != 0)
        });
        if prefix_possible {
            let no_outliers = self.meta.outliers.is_empty();
            let meta_words = self.meta.words.reader();
            let mut clean_cutoff = None::<(u32, u32)>;
            for names in &indices {
                // Inserts tend to be recent. Walk backwards so a strong cutoff is found early.
                let mut end = names.end;
                let mut chunk_start = end;
                let mut chunk_might_match = true;
                while end > names.start {
                    if let Some((cutoff_raw, _)) = clean_cutoff {
                        let group = (end - 1) / halves::GROUP;
                        let g_start = names.start.max(group * halves::GROUP);
                        let head = meta_words.head(group);
                        if HalvesRef::<true>::group_max_raw(head).is_some_and(|max_raw| max_raw < cutoff_raw) {
                            end = g_start;
                            continue;
                        }
                        for offset in memrchr_iter(q0, &self.initials[g_start..end]) {
                            let i = g_start + offset;
                            let (cutoff_raw, worst_rec) = clean_cutoff.unwrap();
                            let raw = meta_words.at_in_group(i, head);
                            if raw & 1 != 0 || raw < cutoff_raw {
                                continue;
                            }
                            let rec = records(i);
                            if rec == NONE || (raw == cutoff_raw && rec >= worst_rec) {
                                continue;
                            }
                            if scope.is_some_and(|ancestor| !self.descends_from(rec, ancestor)) {
                                continue;
                            }
                            if !tail.is_empty() {
                                if i < chunk_start {
                                    let chunk = self.name_chunk(i, names.clone());
                                    chunk_start = chunk.rows.start;
                                    chunk_might_match = chunk.might_match(&needle);
                                }
                                if !chunk_might_match || !self.folded_at(i, &mut decoder).starts_with(q) {
                                    continue;
                                }
                            }
                            top.offer((0, Reverse(Metadata::decode_clean_raw(raw))), rec);
                            clean_cutoff = top.clean_cutoff();
                        }
                        end = g_start;
                    } else if !tail.is_empty() {
                        let chunk = self.name_chunk(end - 1, names.start..end);
                        let chunk_rows = chunk.rows.clone();
                        end = chunk_rows.start;
                        if !chunk.might_match(&needle) {
                            continue;
                        }
                        for offset in memrchr_iter(q0, &self.initials[chunk_rows.clone()]) {
                            let i = chunk_rows.start + offset;
                            let key = meta_key(meta(i), 0);
                            if !top.can_offer(key) {
                                continue;
                            }
                            let rec = records(i);
                            if rec == NONE || scope.is_some_and(|ancestor| !self.descends_from(rec, ancestor)) {
                                continue;
                            }
                            if !self.folded_at(i, &mut decoder).starts_with(q) {
                                continue;
                            }
                            top.offer(key, rec);
                            if no_outliers && let Some(c) = top.clean_cutoff() {
                                clean_cutoff = Some(c);
                                end = i;
                                chunk_start = chunk_rows.start;
                                chunk_might_match = true;
                                break;
                            }
                        }
                    } else {
                        let mut switched = false;
                        for offset in memrchr_iter(q0, &self.initials[names.start..end]) {
                            let i = names.start + offset;
                            let key = meta_key(meta(i), 0);
                            if !top.can_offer(key) {
                                continue;
                            }
                            let rec = records(i);
                            if rec == NONE || scope.is_some_and(|ancestor| !self.descends_from(rec, ancestor)) {
                                continue;
                            }
                            top.offer(key, rec);
                            if no_outliers && let Some(c) = top.clean_cutoff() {
                                clean_cutoff = Some(c);
                                end = i;
                                switched = true;
                                break;
                            }
                        }
                        if !switched {
                            break;
                        }
                    }
                }
            }
        }
        // A word or inner match ranks after every clean name prefix: skip when those fill the list.
        // Past INNER_CAP inner matches the rest is left out (one-letter queries on a big volume).
        if !top.full_below((1, Reverse(u64::MAX))) {
            let finder = memmem::Finder::new(q);
            let mut seen = 0usize;
            'arenas: for names in indices {
                let mut next = names.start;
                while next < names.end {
                    let chunk = self.name_chunk(next, next..names.end);
                    next = chunk.rows.end;
                    if !chunk.might_match(&needle) {
                        continue;
                    }
                    let mut i = chunk.rows.start;
                    let base = starts.at(i);
                    let end = self.name_range(next - 1).1 + 1;
                    let fold = chunk.read(base..end, &mut decoder);
                    let mut at = 0;
                    while let Some(p) = finder.find(&fold[at..]) {
                        let m = at + p;
                        i = seek(starts, i, next, base + m);
                        at = if i + 1 < next { starts.at(i + 1) - base } else { fold.len() };
                        let rec = records(i);
                        if m + base == starts.at(i) || rec == NONE || scope.is_some_and(|ancestor| !self.descends_from(rec, ancestor)) {
                            continue;
                        }
                        let rank = if word_start(fold[m - 1]) { 1 } else { 2 };
                        top.offer(meta_key(meta(i), rank), rec);
                        seen += 1;
                        if scope.is_none() && seen >= INNER_CAP {
                            break 'arenas;
                        }
                    }
                }
            }
        }
        let mut out: Vec<Found> = top.heap.into_iter().map(|(key, rec)| Found { key, rec }).collect();
        out.sort_unstable();
        out
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn scoped_results_require_their_own_volume_and_filter_before_ranking() {
        let mut table = Table::new();
        table.upsert(11, ROOT, "Projects", true, false, 0);
        table.upsert(12, ROOT, "Projects-old", true, false, 0);
        table.upsert(13, 11, "old report.txt", false, false, 10);
        table.upsert(14, 12, "report.txt", false, false, 20);
        assert_eq!(table.query("report", 1)[0].rec, 14);
        assert!(table.query_scope("report", 1, "D:\\", "D:\\Projects").is_none());
        table.journal_current = true;
        assert!(table.query_scope("report", 1, "D:\\", "D:\\Projects").is_none());
        table.initial_links_complete = true;
        assert_eq!(table.query_scope("report", 1, "D:\\", "d:\\projects\\").unwrap()[0].rec, 13);
        assert!(table.query_scope("report", 1, "C:\\", "D:\\Projects").is_none());
        assert!(table.query_scope("report", 1, "D:\\", "D:\\missing").is_none());
    }

    #[test]
    fn prune_roots_and_their_ancestors_have_incomplete_coverage() {
        let mut table = Table::new();
        table.upsert(11, ROOT, "Windows", true, false, 0);
        table.upsert(12, 11, "WinSxS", true, false, 0);
        table.upsert(13, 11, "System32", true, false, 0);
        table.journal_current = true;
        table.initial_links_complete = true;
        for scope in ["C:\\", "C:\\Windows", "C:\\Windows\\WinSxS", "C:\\Windows\\WinSxS\\sub"] {
            assert!(table.query_scope("foo", 1, "C:\\", scope).is_none(), "{scope}");
        }
        assert!(table.query_scope("foo", 1, "C:\\", "C:\\Windows\\System32").unwrap().is_empty());
    }

    #[test]
    fn case_sensitive_folders_with_the_same_folded_path_are_not_covered() {
        let mut table = Table::new();
        table.upsert(11, ROOT, "Projects", true, false, 0);
        table.upsert(12, ROOT, "projects", true, false, 0);
        table.journal_current = true;
        table.initial_links_complete = true;
        assert!(table.query_scope("report", 1, "D:\\", "D:\\Projects").is_none());
    }

    #[test]
    fn scopes_with_alternate_names_or_unresolved_link_changes_are_uncovered() {
        let mut table = Table::new();
        table.upsert(20, ROOT, "Work", true, false, 0);
        table.upsert(21, 20, "First", true, false, 0);
        table.upsert(22, ROOT, "Second", true, false, 0);
        table.upsert(23, ROOT, "Other", true, false, 0);
        table.upsert(30, 21, "first.txt", false, false, 0);
        table.upsert(30, 22, "second.txt", false, false, 0);
        table.journal_current = true;
        table.initial_links_complete = true;

        table.require_link_lookup(30);
        assert!(table.query_scope("first", 10, "D:\\", "D:\\Other").is_none());
        table.mark_alias_parents([21, 22]);
        table.finish_link_lookup(30);
        for scope in ["D:\\Work", "D:\\Work\\First", "D:\\Second"] {
            assert!(table.query_scope("first", 10, "D:\\", scope).is_none(), "{scope}");
        }
        assert!(table.query_scope("first", 10, "D:\\", "D:\\Other").unwrap().is_empty());
    }
}

/// Inner matches looked at, at most, per query.
const INNER_CAP: usize = 60_000;

/// Find which name contains `pos` by galloping forward from the last match, then binary searching.
#[inline]
fn seek(starts: HalvesRef<'_, false>, from: usize, end: usize, pos: usize) -> usize {
    let (mut lo, mut step) = (from, 1usize);
    let hi = loop {
        if step >= end - lo {
            break end;
        }
        let hi = lo + step;
        if starts.at(hi) > pos {
            break hi;
        }
        lo = hi;
        step *= 2;
    };
    let mut end = hi;
    while lo + 1 < end {
        let mid = lo + (end - lo) / 2;
        if starts.at(mid) <= pos {
            lo = mid;
        } else {
            end = mid;
        }
    }
    lo
}

fn prefix_bit(a: u8, b: u8) -> (usize, u64) {
    let prefix = usize::from(u16::from_be_bytes([a, b]));
    (prefix / 64, 1 << (prefix % 64))
}

fn meta_key(meta: u64, rank: u8) -> SortKey {
    (rank | (((meta >> 63) as u8) << 2), Reverse(meta & !META_NOISY))
}

/// The best `max` keys seen so far (a max-heap: the worst kept on top).
struct Top {
    heap: std::collections::BinaryHeap<(SortKey, u32)>,
    max: usize,
}

impl Top {
    fn new(max: usize) -> Top {
        Top { heap: std::collections::BinaryHeap::with_capacity(max + 1), max }
    }

    fn can_offer(&self, k: SortKey) -> bool {
        self.heap.len() < self.max || self.heap.peek().is_some_and(|&(worst, _)| k <= worst)
    }

    fn offer(&mut self, k: SortKey, rec: u32) {
        let candidate = (k, rec);
        if self.heap.len() < self.max {
            self.heap.push(candidate);
        } else if self.heap.peek().is_some_and(|w| candidate < *w) {
            self.heap.pop();
            self.heap.push(candidate);
        }
    }

    /// Full of keys all better than `k`.
    fn full_below(&self, k: SortKey) -> bool {
        self.heap.len() >= self.max && self.heap.peek().is_some_and(|w| w.0 < k)
    }

    /// When full of clean rank-0 matches, returns `(cutoff_raw, worst_rec)` for raw pruning.
    fn clean_cutoff(&self) -> Option<(u32, u32)> {
        if self.heap.len() < self.max {
            return None;
        }
        let &((rank, Reverse(modified)), rec) = self.heap.peek()?;
        if rank != 0 {
            return None;
        }
        Some((Metadata::clean_raw_for_modified(modified)?, rec))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Table {
        let mut t = Table::new();
        t.upsert(ROOT, ROOT, ".", true, false, 0);
        t.upsert(30, ROOT, "Users", true, false, 10);
        t.upsert(31, 30, "agent", true, false, 10);
        t.upsert(32, 31, "Documents", true, false, 10);
        t.upsert(33, 32, "Rapport final.docx", false, false, 5 << 16);
        t.upsert(34, 32, "final-notes.txt", false, false, 9 << 16);
        t.upsert(35, 31, "AppData", true, true, 10);
        t.upsert(36, 35, "final cache.bin", false, false, 99 << 16);
        t.upsert(37, 32, "unfinalized.md", false, false, 1 << 16);
        t
    }

    #[test]
    fn paths() {
        let t = sample();
        assert_eq!(t.path(33, "C:\\").as_deref(), Some("C:\\Users\\agent\\Documents\\Rapport final.docx"));
        assert_eq!(t.path(30, "C:\\").as_deref(), Some("C:\\Users"));
        assert!(t.is_dir(32));
    }

    #[test]
    fn ranking() {
        let t = sample();
        let got: Vec<(u32, u8, bool)> = t.query("final", 10).iter().map(|f| (f.rec, f.rank(), f.noisy())).collect();
        // Prefix first, then word prefix, then inside; the AppData file last despite being newest.
        assert_eq!(got, vec![(34, 0, false), (33, 1, false), (37, 2, false), (36, 0, true)]);
        assert_eq!(t.query("FINAL", 10).len(), 0, "the caller folds the query");
        assert_eq!(t.query("final", 2).len(), 2);
    }

    #[test]
    fn newest_bucket_wins_and_equal_buckets_break_ties_by_record() {
        let mut t = sample();
        let older = 133_800_000_000_000_000;
        let two_seconds = 20_000_000;
        t.upsert(52, 32, "clock-new.txt", false, false, older + two_seconds + 1);
        t.upsert(50, 32, "clock-later.txt", false, false, older + two_seconds);
        t.upsert(51, 32, "clock-old.txt", false, false, older);
        t.upsert(53, 35, "clock-cache.txt", false, false, older + 2 * two_seconds);
        t.compact();
        assert_eq!(t.query("clock", 1)[0].rec, 50);
        assert_eq!(t.query("clock", 2)[1].modified(), (older + two_seconds) as u64);
        t.remove(50);
        // SetFileTime can move a file backwards. A later rename without a fresh read keeps it.
        assert!(t.set_modified(52, older - 1));
        t.upsert(52, 32, "clock-renamed.txt", false, false, 0);
        let got = t.query("clock", 2);
        assert_eq!(got.iter().map(|f| (f.rec, f.modified())).collect::<Vec<_>>(), vec![(51, older as u64), (52, (older - two_seconds) as u64)]);
    }

    #[test]
    fn rename_delete_compact() {
        let mut t = sample();
        t.upsert(34, 31, "Plan.txt", false, false, 20 << 16);
        assert!(t.query("final-notes", 5).is_empty());
        assert_eq!(t.query("plan", 5)[0].rec, 34);
        assert_eq!(t.path(34, "C:\\").as_deref(), Some("C:\\Users\\agent\\Plan.txt"));
        t.remove(33);
        assert!(t.query("rapport", 5).is_empty());
        let before = t.len();
        t.compact();
        assert_eq!(t.len(), before);
        assert_eq!(t.query("plan", 5)[0].rec, 34);
        assert_eq!(t.path(37, "C:\\").as_deref(), Some("C:\\Users\\agent\\Documents\\unfinalized.md"));
        assert_eq!(t.name(36).as_deref(), Some("final cache.bin"));
        assert_eq!(t.name(32).as_deref(), Some("Documents"));
    }

    #[test]
    fn winsxs_contents_pruned() {
        let mut t = sample();
        t.upsert(40, ROOT, "Windows", true, false, 1);
        // MFT order: a child can come before its folders.
        t.upsert(43, 42, "final.manifest", false, false, 1);
        t.upsert(42, 41, "amd64_final_31bf3856ad364e35", true, false, 1);
        t.upsert(41, 40, "WinSxS", true, false, 1);
        let before = t.len() - 2;
        assert_eq!(t.settle(), 2);
        assert_eq!(t.len(), before);
        assert!(t.name(41).is_some(), "the folder itself stays");
        assert!(t.query("amd64", 5).is_empty());
        // Journal changes inside the pruned tree stay out.
        t.upsert(44, 42, "final2.manifest", false, false, 2);
        t.upsert(45, 41, "x86_final", true, false, 2);
        t.upsert(46, 45, "final3.dll", false, false, 2);
        assert_eq!(t.len(), before);
        assert_eq!(t.query("final", 10).len(), 4);
        // A record moved out of the tree comes back.
        t.upsert(46, 32, "final3.dll", false, false, 3);
        assert_eq!(t.path(46, "C:\\").as_deref(), Some("C:\\Users\\agent\\Documents\\final3.dll"));
    }

    #[test]
    fn hard_link_outside_pruned_tree() {
        let mut t = sample();
        t.upsert(40, ROOT, "Windows", true, false, 1);
        t.upsert(50, 40, "System32", true, false, 1);
        t.upsert(43, 42, "kernelbase.dll", false, false, 1);
        t.upsert(42, 41, "amd64_kernelbase_31bf3856ad364e35", true, false, 1);
        t.upsert(41, 40, "WinSxS", true, false, 1);
        t.settle();
        assert_eq!(t.take_pruned_files(), vec![43], "files only, not the pruned folder");
        assert!(t.take_pruned_files().is_empty());
        // The service found the file's other link, in System32.
        t.upsert(43, 50, "kernelbase.dll", false, false, 0);
        assert_eq!(t.path(43, "C:\\").as_deref(), Some("C:\\Windows\\System32\\kernelbase.dll"));
        // A journal record under its WinSxS name keeps the System32 one.
        t.upsert(43, 42, "kernelbase.dll", false, false, 2);
        assert_eq!(t.path(43, "C:\\").as_deref(), Some("C:\\Windows\\System32\\kernelbase.dll"));
        assert!(t.take_pruned_files().is_empty());
        // A new file inside the tree is reported for the lookup.
        t.upsert(44, 42, "new.dll", false, false, 3);
        assert_eq!(t.take_pruned_files(), vec![44]);
        assert!(t.pruned_parent(42) && t.pruned_parent(41) && !t.pruned_parent(50));
    }

    #[test]
    fn rename_into_pruned_tree_drops_the_gone_name() {
        let mut t = sample();
        t.upsert(40, ROOT, "Windows", true, false, 1);
        t.upsert(42, 40, "WinSxS", true, false, 1);
        t.settle();
        // An ordinary file of Documents renamed into WinSxS: the journal names it there.
        t.upsert(33, 42, "Rapport final.docx", false, false, 2);
        t.recheck_links(33);
        assert_eq!(t.take_pruned_files(), vec![33]);
        let before = t.state(33);
        assert!(matches!(&before, RecState::Named(32, n) if n == "Rapport final.docx"));
        // The lookup found no link outside the tree.
        t.prune(33);
        assert_eq!(t.state(33), RecState::Pruned);
        assert!(t.query("rapport", 5).is_empty());
        assert!(t.path(33, "C:\\").is_none());
        // Folders are never pruned this way; a fresh table has another id.
        t.prune(32);
        assert!(t.name(32).is_some());
        assert_ne!(Table::new().id(), t.id());
    }

    #[test]
    fn journal_changes_during_a_links_lookup_win() {
        let mut t = sample();
        t.upsert(40, ROOT, "Windows", true, false, 1);
        t.upsert(42, 40, "WinSxS", true, false, 1);
        t.upsert(50, 42, "ntdll.dll", false, false, 1);
        t.settle();
        assert_eq!(t.state(50), RecState::Pruned);
        // A lookup snapshots the pruned file, then the journal deletes it.
        t.watch_touches(true);
        let was = t.state(50);
        let since = t.touches();
        t.touch(50);
        t.remove(50);
        assert_ne!(t.state(50), was, "a deleted pruned record is free, not pruned");
        assert!(t.touched_since(50, since) && !t.touched_since(33, since));
        // A lookup that starts after the change reads the new state: not stale for it.
        assert!(!t.touched_since(50, t.touches()));
        t.watch_touches(false);
        assert!(!t.touched_since(50, since), "the set ends with the last lookup");
        t.touch(33);
        assert!(!t.touched_since(33, 0), "no lookup running: nothing kept");
    }

    #[test]
    fn million_names_memory_and_speed() {
        // A synthetic volume: 1 M names in 20 k folders, about Windows' average name length.
        let mut t = Table::new();
        t.upsert(ROOT, ROOT, ".", true, false, 0);
        let words = ["report", "setup", "image", "Microsoft", "config", "data", "readme", "photo", "build", "notes"];
        let exts = ["txt", "dll", "png", "json", "exe", "md"];
        let n = 1_000_000u32;
        for i in 0..n {
            let rec = 16 + i;
            let dir = i < 20_000;
            let parent = if dir { ROOT } else { 16 + (i % 20_000) };
            let name = if dir {
                format!("{} folder {i}", words[i as usize % 10])
            } else {
                format!("{}_{}{}.{}", words[i as usize % 10], words[(i / 10) as usize % 10], i, exts[i as usize % 6])
            };
            t.upsert(rec, parent, &name, dir, false, i as i64 * 1000);
        }
        t.settle();
        t.shrink();
        let mb = t.bytes() as f64 / 1048576.0;
        eprintln!("table: {} names, {:.1} MB", t.len(), mb);
        assert!(mb < 60.0, "{mb} MB");
        let start = std::time::Instant::now();
        for q in ["r", "re", "rep", "repo", "report", "readme_photo5", "photo7"] {
            let tq = std::time::Instant::now();
            let f = t.query(q, 24);
            eprintln!("query {q}: {} in {:.2} ms", f.len(), tq.elapsed().as_secs_f64() * 1000.0);
            assert!(!f.is_empty());
        }
        eprintln!("all queries {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    }

    #[test]
    fn first_journal_update_does_not_double_the_table() {
        let mut t = Table::new();
        for rec in 16..32_784 {
            t.upsert(rec, ROOT, "Some File.txt", false, false, i64::from(rec));
        }
        t.shrink();
        let initial = t.bytes();
        t.upsert(16, ROOT, "Renamed File.txt", false, false, 0);
        t.upsert(32_784, ROOT, "Another File.txt", false, false, 10);
        let updated = t.bytes();
        assert!(updated <= initial + initial / 8, "{initial} bytes grew to {updated}");
        assert_eq!(t.query("renamed", 1)[0].modified(), 16);
        assert_eq!(t.name(32_784).as_deref(), Some("Another File.txt"));
    }

    #[test]
    fn compaction_preserves_inline_and_extended_case_before_the_next_append() {
        let mut t = Table::new();
        t.upsert(16, ROOT, "DELETE-A", false, false, 0);
        t.upsert(17, ROOT, "ÉTÉ-ß.txt", false, false, 11);
        t.upsert(18, ROOT, "remove-another-mixed-case-ALIAS.txt", false, false, 0);
        t.upsert(19, ROOT, "ΣΊΣΥΦΟΣ.txt", false, true, 23);
        t.upsert(20, ROOT, "long-lowercase-name-ÉTÉ.TXT", false, false, 4);
        t.upsert(22, ROOT, "lowercase-name-with-A.txt", false, false, 4);
        t.upsert(23, ROOT, "File-with-a-late-Capital.txt", false, false, 4);
        t.remove(16);
        t.remove(18);
        t.compact();
        t.upsert(21, ROOT, "lower.txt", false, false, 0);
        for (record, name) in [(17, "ÉTÉ-ß.txt"), (19, "ΣΊΣΥΦΟΣ.txt"), (20, "long-lowercase-name-ÉTÉ.TXT"), (21, "lower.txt"), (22, "lowercase-name-with-A.txt"), (23, "File-with-a-late-Capital.txt")] {
            assert_eq!(t.name(record).as_deref(), Some(name));
        }
        let hit = t.query("σίσυφοσ", 1)[0];
        assert_eq!((hit.rec, hit.modified(), hit.noisy()), (19, 23, true));
        t.journal_current = true;
        t.finish_initial_links();
        let mut scan = t.begin_scoped_scan("C:\\", "C:\\").unwrap();
        let mut hits = Vec::new();
        assert_eq!(scan.step(&t, "C:\\", &memmem::Finder::new("été".as_bytes()), 16, &mut hits), Some(true));
        assert_eq!(hits.into_iter().map(|hit| hit.path).collect::<Vec<_>>(), ["C:\\ÉTÉ-ß.txt", "C:\\long-lowercase-name-ÉTÉ.TXT"]);
    }

    #[test]
    fn rename_only_journal_reclaims_old_names() {
        let mut t = Table::new();
        for i in 0..200_010 {
            let name = if i % 2 == 0 { "renamed.txt" } else { "original.txt" };
            t.upsert(16, ROOT, name, false, false, i64::from(i));
        }
        assert!(t.compact_pending_slice().more, "the journal must release the lock before finishing the pass");
        while t.compact_pending_slice().more {}
        assert_eq!(t.starts.len(), 1);
        let retained_bytes = t.bytes();
        for i in 0..200_010 {
            let name = if i % 2 == 0 { "renamed.txt" } else { "original.txt" };
            t.upsert(16, ROOT, name, false, false, i64::from(i));
        }
        while t.compact_pending_slice().more {}
        assert_eq!(t.starts.len(), 1);
        assert_eq!(t.bytes(), retained_bytes);
        assert_eq!(t.name(16).as_deref(), Some("original.txt"));
        assert_eq!(t.query("original", 1)[0].modified(), 200_009);
        assert!(t.query("renamed", 1).is_empty());
    }

    #[test]
    fn searches_and_edits_can_interleave_with_compaction_slices() {
        let mut t = Table::new();
        t.upsert(30, ROOT, "Stale folder", true, false, 1);
        t.upsert(31, ROOT, "Projects", true, false, 2);
        t.upsert(32, 31, "ÉTÉ final.txt", false, false, 3);
        t.upsert(33, 31, "old final.txt", false, false, 4);
        t.upsert(34, 31, "final Plan.txt", false, false, 5);
        t.upsert(35, 31, "unfinished.txt", false, false, 6);
        t.journal_current = true;
        t.initial_links_complete = true;
        t.remove(30);
        t.remove(33);
        let expected = t.query("final", 10);
        assert!(t.compact_slice(4).more);
        assert_eq!(t.query("final", 10), expected);
        assert_eq!(t.query_scope("final", 10, "D:\\", "D:\\Projects").unwrap(), expected);
        assert!(t.query("stale", 10).is_empty());
        assert_eq!(t.path(32, "D:\\").as_deref(), Some("D:\\Projects\\ÉTÉ final.txt"));
        assert!(t.set_modified(34, 20));
        t.upsert(32, 31, "Projet final.txt", false, false, 10);
        t.remove(35);
        let expected = t.query("final", 10);
        assert_eq!(expected.iter().map(|f| (f.rec, f.modified())).collect::<Vec<_>>(), [(34, 20), (32, 10)]);
        assert!(!t.compact_slice(3).more);
        assert_eq!(t.query("final", 10), expected);
        assert_eq!(t.dead, 1, "the rename left a dead name in the compacted prefix");
        t.compact();
        assert_eq!(t.query("final", 10), expected);
        assert_eq!(t.name(32).as_deref(), Some("Projet final.txt"));
        assert_eq!(t.dead, 0);
    }

    #[test]
    #[ignore = "release-mode benchmark with 7.7 million names"]
    fn journal_memory_and_query_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;

        fn memory(label: &str, volumes: &[Table]) {
            let names: usize = volumes.iter().map(Table::len).sum();
            let bytes: usize = volumes.iter().map(Table::bytes).sum();
            eprintln!("{label}: {names} names, {bytes} table bytes ({:.1} B/name)", bytes as f64 / names as f64);
            if let Ok(s) = std::fs::read_to_string("/proc/self/smaps_rollup") {
                for line in s.lines().filter(|s| s.starts_with("Rss:") || s.starts_with("Private_")) {
                    eprintln!("{line}");
                }
            }
            #[cfg(windows)]
            {
                use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
                use windows::Win32::System::Threading::GetCurrentProcess;
                let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: size, ..Default::default() };
                // SAFETY: the API fills the structure size supplied here for this process.
                unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(), size) }.unwrap();
                eprintln!("private bytes {}, commit {}, peak commit {}, working set {}", c.PrivateUsage, c.PagefileUsage, c.PeakPagefileUsage, c.WorkingSetSize);
            }
        }

        let start = Instant::now();
        let mut volumes = Vec::new();
        for count in [4_900_000u32, 2_000_000, 800_000] {
            let mut table = Table::new();
            let folders = count / 100;
            for i in 0..count {
                let rec = 16 + i + i / 8;
                let dir = i < folders;
                let folder = i % folders;
                let parent = if dir { ROOT } else { 16 + folder + folder / 8 };
                let word = ["Report", "setup", "image", "Microsoft", "config", "data", "readme", "photo", "build", "notes"][i as usize % 10];
                let name = if dir { format!("{word} folder {i}") } else { format!("{word}_archive_{:07}_{i:07}.txt", i / 1000) };
                table.upsert(rec, parent, &name, dir, false, 133_800_000_000_000_000 + i64::from(i));
            }
            table.settle();
            table.shrink();
            volumes.push(table);
        }
        eprintln!("build: {:.2} s", start.elapsed().as_secs_f64());
        memory("published", &volumes);
        for table in &mut volumes {
            let count = table.len() as u32;
            table.upsert(16 + count + count / 8, 16, "renamed final archive.txt", false, false, 1);
        }
        memory("after journal insert", &volumes);

        for query in ["r", "rep", "report_archive_0000000", "archive_0004031", "renamed final", "missing file"] {
            let mut samples = [0; 9];
            let mut checksum = 0u64;
            for duration in &mut samples {
                let start = Instant::now();
                checksum = 0;
                for table in &volumes {
                    for hit in table.query(black_box(query), 24) {
                        checksum = checksum.wrapping_add(u64::from(hit.rec) ^ hit.modified());
                    }
                }
                black_box(checksum);
                *duration = start.elapsed().as_micros();
            }
            samples.sort_unstable();
            eprintln!("{query:?}: median {:.2} ms, max {:.2} ms, checksum {checksum}", samples[4] as f64 / 1000.0, samples[8] as f64 / 1000.0);
        }
    }
}
