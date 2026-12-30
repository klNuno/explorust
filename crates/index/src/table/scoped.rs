//! Files streams bounded batches. If compaction moves names between batches, resume by NTFS
//! record number so the service can release the table lock before sending each page.

use super::{
    DIR, Decoder, IDX, NONE, Needle, ROOT, SEP, Slots, Table, fold, meta_key, seek, slots,
    word_start,
};
use crate::proto::Hit;
use memchr::memmem;
use std::ops::Range;

pub(super) struct Alias {
    parent: u32,
    name: String,
    folded: String,
}

pub struct ScopedScan {
    table: u64,
    scope: u32,
    records: Range<usize>,
    arena: Option<ArenaScan>,
    parents: Option<ScopedParents>,
    seen: Vec<u64>,
    alias: (u32, usize),
}

struct ArenaScan {
    revision: u64,
    next: usize,
    end: usize,
}

#[derive(Default)]
pub(super) struct RecordOrder {
    pub end: usize,
    next_record: u32,
}

impl RecordOrder {
    pub fn push(&mut self, row: usize, record: u32) -> bool {
        if row != self.end || record != NONE && record < self.next_record {
            return false;
        }
        if record != NONE {
            self.next_record = record + 1;
        }
        self.end += 1;
        true
    }
}

#[derive(Default)]
struct ScopedParents {
    revision: u64,
    len: usize,
    /// Two bits per MFT record: 0 unknown, 1 outside scope, 2 inside scope.
    status: Vec<u64>,
}

impl ScopedParents {
    fn track(&mut self, table: &Table, scope: u32) {
        let slots_len = table.slots.len();
        let words = slots_len.div_ceil(32);
        if self.status.is_empty() {
            self.status.resize(words, 0);
            self.len = slots_len;
            self.set(scope, 2);
        } else if self.revision != table.tree_revision {
            self.status.resize(words, 0);
            self.status.fill(0);
            self.len = slots_len;
            self.set(scope, 2);
        }
        self.revision = table.tree_revision;
    }

    #[inline]
    fn get(&self, rec: u32) -> u8 {
        let idx = rec as usize;
        if idx >= self.len {
            return 0;
        }
        ((self.status[idx >> 5] >> ((idx & 31) << 1)) & 3) as u8
    }

    #[inline]
    fn set(&mut self, rec: u32, state: u8) {
        let idx = rec as usize;
        if idx < self.len {
            let shift = (idx & 31) << 1;
            let word = &mut self.status[idx >> 5];
            *word = (*word & !(3u64 << shift)) | (u64::from(state) << shift);
        }
    }

    #[inline]
    fn contains(&mut self, parent: u32, scope: u32, table: &Table) -> bool {
        match self.get(parent) {
            1 => false,
            2 => true,
            _ => self.resolve(parent, scope, table),
        }
    }

    #[cold]
    fn resolve(&mut self, parent: u32, scope: u32, table: &Table) -> bool {
        if parent == scope {
            return true;
        }
        if parent == ROOT {
            self.set(ROOT, 1);
            return false;
        }
        let slot_at = table.slots.reader();
        let mut cur = parent;
        let mut path = [0u32; 255];
        let mut depth = 0usize;
        let mut directories_only = true;
        let mut inside = false;
        // The caller already consumed the file's first parent link.
        for _ in 0..255 {
            if cur == scope {
                inside = true;
                break;
            }
            if cur == ROOT {
                break;
            }
            match self.get(cur) {
                1 => break,
                2 => {
                    inside = true;
                    break;
                }
                _ => {}
            }
            let Some(slot) = slot_at(cur as usize).filter(|s| s.name != NONE) else {
                // A path observed during catch-up can have a missing link.
                // Do not cache a result that a later file update could change.
                return false;
            };
            directories_only &= slot.name & DIR != 0;
            path[depth] = cur;
            depth += 1;
            cur = slot.parent;
        }
        if directories_only {
            let state = 1 + u8::from(inside);
            for &p in &path[..depth] {
                self.set(p, state);
            }
        }
        inside
    }
}

const SLICE: usize = 32_768;

impl Table {
    /// Keep long names that the table cannot already guarantee. When several links remain
    /// outside pruned folders, keep the primary too: the journal may report a different one.
    pub fn set_aliases(&mut self, rec: u32, mut names: Vec<(u32, String)>) {
        if names.len() > 1 {
            names.retain(|(parent, _)| !self.pruned_parent(*parent));
        } else {
            names.clear();
        }
        names.sort_unstable();
        names.dedup();
        if names.is_empty()
            || names.len() == 1 && self.is_primary_alias(rec, names[0].0, &names[0].1)
        {
            self.aliases.remove(&rec);
        } else {
            self.aliases.insert(
                rec,
                names
                    .into_iter()
                    .map(|(parent, name)| Alias {
                        parent,
                        folded: fold::fold(&name),
                        name,
                    })
                    .collect(),
            );
        }
    }

    fn is_primary_alias(&self, rec: u32, parent: u32, name: &str) -> bool {
        self.slots
            .get(rec as usize)
            .is_some_and(|slot| slot.parent == parent)
            && self.name(rec).as_deref() == Some(name)
    }

    pub fn begin_scoped_scan(&self, root: &str, path: &str) -> Option<ScopedScan> {
        if !self.journal_current || !self.initial_links_complete || !self.pending_links.is_empty() {
            return None;
        }
        let path = path.trim_end_matches('\\');
        let scope = if path.eq_ignore_ascii_case(root.trim_end_matches('\\')) {
            ROOT
        } else {
            self.scoped_record(root, path)?
        };
        // A small subtree can visit its files without inflating blocks full of unrelated names.
        let use_parents = self.fold.packed && scope != ROOT;
        Some(ScopedScan {
            table: self.id(),
            scope,
            records: 0..self.slots.len(),
            arena: Some(ArenaScan {
                revision: self.arena_revision,
                next: 0,
                end: self.starts.len(),
            }),
            parents: use_parents.then(ScopedParents::default),
            seen: Vec::new(),
            alias: (0, 0),
        })
    }

    pub(super) fn scoped_record(&self, root: &str, path: &str) -> Option<u32> {
        let leaf = fold::fold(path.rsplit_once('\\')?.1);
        if leaf.is_empty() || leaf.as_bytes().contains(&SEP) {
            return None;
        }
        let needle = [leaf.as_bytes(), &[SEP]].concat();
        let finder = memmem::Finder::new(&needle);
        let needle = Needle::new(&needle);
        let lower = path.to_lowercase();
        let mut scope = None;
        let starts = self.starts.reader();
        let record = self.recs.reader();
        let mut decoder = Decoder::default();
        for names in self.name_indices() {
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
                let bytes = chunk.read(base..end, &mut decoder);
                let mut at = 0;
                while let Some(pos) = finder.find(&bytes[at..]) {
                    let matched = at + pos;
                    i = seek(starts, i, next, base + matched);
                    at = matched + finder.needle().len();
                    let rec = record(i);
                    if base + matched == starts.at(i)
                        && rec != NONE
                        && self.is_dir(rec)
                        && self
                            .path(rec, root)
                            .is_some_and(|p| p.to_lowercase() == lower)
                        && scope.replace(rec).is_some()
                    {
                        // A case-sensitive folder can contain both spellings.
                        return None;
                    }
                }
            }
        }
        scope
    }
}

impl ScopedScan {
    /// The index deliberately omits WinSxS descendants. Search just those subtrees, including
    /// the scope itself when it is one of the pruned roots.
    pub fn gaps(&self, table: &Table, root: &str) -> Vec<String> {
        table
            .prune_roots
            .iter()
            .copied()
            .filter(|&rec| {
                table.is_dir(rec) && (rec == self.scope || table.descends_from(rec, self.scope))
            })
            .filter_map(|rec| table.path(rec, root))
            .collect()
    }

    /// Returns `None` if this volume was reloaded; otherwise `true` after exhausting the scan.
    /// Each call visits a bounded number of records and appends at most `limit` hits in total.
    pub fn step(
        &mut self,
        table: &Table,
        root: &str,
        finder: &memmem::Finder<'_>,
        limit: usize,
        hits: &mut Vec<Hit>,
    ) -> Option<bool> {
        if table.id() != self.table || !table.journal_current {
            return None;
        }
        if let Some(mut arena) = self
            .arena
            .take()
            .filter(|arena| arena.revision == table.arena_revision)
        {
            if self.arena_step(&mut arena, table, root, finder, limit, hits) {
                self.records.start = self.records.end;
                self.seen = Vec::new();
            } else {
                self.arena = Some(arena);
                return Some(false);
            }
        }
        // If a compaction moved the name arena between slices, resume by record number.
        // The bitmap prevents emitting records the fast scan already returned.
        self.record_step(table, root, finder, limit, hits);
        if !self.records.is_empty() || hits.len() == limit {
            return Some(false);
        }
        let mut remaining = SLICE;
        for (&rec, aliases) in table.aliases.range(self.alias.0..) {
            let start = if rec == self.alias.0 { self.alias.1 } else { 0 };
            for (i, alias) in aliases.iter().enumerate().skip(start) {
                if remaining == 0 || hits.len() == limit {
                    return Some(false);
                }
                remaining -= 1;
                self.alias = (rec, i + 1);
                let name = alias.folded.as_bytes();
                if let Some(at) = finder.find(name)
                    && !table.pruned_parent(alias.parent)
                    && (alias.parent == self.scope || table.descends_from(alias.parent, self.scope))
                    && let Some(mut path) = table.path(alias.parent, root)
                {
                    let rank = rank(name, 0, at);
                    let primary = table
                        .slots
                        .get(rec as usize)
                        .filter(|slot| slot.name != NONE);
                    if !path.ends_with('\\') {
                        path.push('\\');
                    }
                    path.push_str(&alias.name);
                    let meta = primary.map_or(0, |slot| table.meta.get((slot.name & IDX) as usize));
                    let key = meta_key(meta, rank);
                    hits.push(Hit {
                        path,
                        folder: false,
                        noisy: key.0 >= 4,
                        rank,
                        modified: key.1.0,
                    });
                }
            }
        }
        Some(true)
    }

    fn record_step(
        &mut self,
        table: &Table,
        root: &str,
        finder: &memmem::Finder<'_>,
        limit: usize,
        hits: &mut Vec<Hit>,
    ) {
        let end = self.records.end.min(self.records.start + SLICE);
        let descends = table.ancestry(self.scope);
        let slot_at = table.slots.reader();
        let mut decoder = Decoder::default();
        if let Some(parents) = &mut self.parents {
            parents.track(table, self.scope);
        }
        while self.records.start < end && hits.len() < limit {
            let rec = self.records.next().unwrap();
            let slot = slot_at(rec).unwrap();
            if slot.name == NONE
                || rec as u32 == self.scope
                || self
                    .seen
                    .get(rec / 64)
                    .is_some_and(|word| word & (1 << (rec % 64)) != 0)
            {
                continue;
            }
            if self.scope != ROOT
                && !self.parents.as_mut().map_or_else(
                    || slot.parent == self.scope || descends(slot.parent),
                    |parents| parents.contains(slot.parent, self.scope, table),
                )
            {
                continue;
            }
            let i = (slot.name & IDX) as usize;
            let name = table.folded_at(i, &mut decoder);
            if let Some(at) = finder.find(name)
                && let Some(hit) =
                    self.primary_hit(table, root, rec as u32, i, || rank(name, 0, at), |_| true)
            {
                hits.push(hit);
            }
        }
    }

    fn arena_step(
        &mut self,
        arena: &mut ArenaScan,
        table: &Table,
        root: &str,
        finder: &memmem::Finder<'_>,
        limit: usize,
        hits: &mut Vec<Hit>,
    ) -> bool {
        if arena.next >= arena.end {
            return true;
        }
        let query = finder.needle();
        if query.len() > 1
            && table
                .substrings
                .as_ref()
                .is_some_and(|substrings| !substrings.might_match(query))
        {
            arena.next = arena.end;
            return true;
        }
        let Some(names) = table
            .name_indices()
            .into_iter()
            .find(|range| range.end > arena.next && range.start < arena.end && !range.is_empty())
        else {
            return true;
        };
        let first = arena.next.max(names.start);
        let mut end = arena.end.min(names.end).min(first + SLICE);
        if self.parents.is_some() {
            let ordered = table.compaction.is_none() && first < table.ordered_names;
            if ordered {
                end = end.min(table.ordered_names);
            }
            arena.next = self.packed_step(table, root, finder, limit, hits, first..end);
            return hits.len() < limit && arena.next == arena.end;
        }
        let starts = table.starts.reader();
        let record = table.recs.reader();
        let descends = table.ancestry(self.scope);
        let needle = Needle::new(query);
        let mut decoder = Decoder::default();
        let mut next = first;
        while next < end {
            let chunk = table.name_chunk(next, next..end);
            next = chunk.rows.end;
            if !chunk.might_match(&needle) {
                continue;
            }
            let mut i = chunk.rows.start;
            let base = starts.at(i);
            let byte_end = table.name_range(next - 1).1 + 1;
            let bytes = chunk.read(base..byte_end, &mut decoder);
            let mut at = 0;
            while let Some(offset) = finder.find(&bytes[at..]) {
                let matched = at + offset;
                i = seek(starts, i, next, base + matched);
                at = if i + 1 < next {
                    starts.at(i + 1) - base
                } else {
                    bytes.len()
                };
                let rec = record(i);
                if let Some(hit) = self.primary_hit(
                    table,
                    root,
                    rec,
                    i,
                    || rank(bytes, starts.at(i) - base, matched),
                    &descends,
                ) {
                    self.mark_seen(rec);
                    hits.push(hit);
                    if hits.len() == limit {
                        arena.next = i + 1;
                        return false;
                    }
                }
                i += 1;
            }
        }
        arena.next = end;
        arena.next == arena.end
    }

    fn packed_step(
        &mut self,
        table: &Table,
        root: &str,
        finder: &memmem::Finder<'_>,
        limit: usize,
        hits: &mut Vec<Hit>,
        rows: Range<usize>,
    ) -> usize {
        let mut parents = self.parents.take().unwrap();
        parents.track(table, self.scope);
        let next = self.packed_runs(&mut parents, table, root, finder, limit, hits, rows);
        self.parents = Some(parents);
        next
    }

    #[allow(clippy::too_many_arguments)]
    fn packed_runs(
        &mut self,
        parents: &mut ScopedParents,
        table: &Table,
        root: &str,
        finder: &memmem::Finder<'_>,
        limit: usize,
        hits: &mut Vec<Hit>,
        rows: Range<usize>,
    ) -> usize {
        let needle = Needle::new(finder.needle());
        let record = table.recs.reader();
        let mut decoder = Decoder::default();
        let mut cursor = rows.start;
        while cursor < rows.end {
            let mut run_start = cursor;
            while run_start < rows.end {
                let chunk = table.name_chunk(run_start, run_start..rows.end);
                if chunk.might_match(&needle) {
                    break;
                }
                run_start = chunk.rows.end;
            }
            if run_start >= rows.end {
                break;
            }
            let mut run_end = run_start;
            while run_end < rows.end {
                let chunk = table.name_chunk(run_end, run_end..rows.end);
                if !chunk.might_match(&needle) {
                    break;
                }
                run_end = chunk.rows.end;
            }
            let run = run_start..run_end;
            let ordered_span = if table.compaction.is_none() && run.end <= table.ordered_names {
                run.clone().map(&record).find(|&rec| rec != NONE).and_then(|first| {
                    let last = run
                        .clone()
                        .rev()
                        .map(&record)
                        .find(|&rec| rec != NONE)
                        .unwrap();
                    // Sparse MFT numbers could otherwise make the work per slice unbounded.
                    ((last - first) as usize <= SLICE * 2).then_some((first as usize, last as usize))
                })
            } else {
                None
            };
            if let Some((first, last)) = ordered_span {
                match &table.slots {
                    Slots::Packed(packed) => {
                        let stop = (last + 1).min(packed.len());
                        for (offset, &raw) in packed[first..stop].iter().enumerate() {
                            let parent = slots::decode_parent(raw);
                            let st = parents.get(parent);
                            if st == 1 {
                                continue;
                            }
                            let slot = slots::decode(raw);
                            if slot.name == NONE {
                                continue;
                            }
                            let rec = (first + offset) as u32;
                            if rec == self.scope || rec == ROOT {
                                continue;
                            }
                            if st == 0 && !parents.resolve(slot.parent, self.scope, table) {
                                continue;
                            }
                            let i = (slot.name & IDX) as usize;
                            // A USN rename can leave this MFT record pointing to an appended row.
                            if !run.contains(&i) {
                                continue;
                            }
                            let name = table.folded_at(i, &mut decoder);
                            if let Some(at) = finder.find(name)
                                && let Some(hit) = self.primary_hit(
                                    table,
                                    root,
                                    rec,
                                    i,
                                    || rank(name, 0, at),
                                    |_| true,
                                )
                            {
                                self.mark_seen(rec);
                                hits.push(hit);
                                if hits.len() == limit {
                                    return i + 1;
                                }
                            }
                        }
                    }
                    Slots::Wide(wide) => {
                        let stop = (last + 1).min(wide.len());
                        for (offset, &slot) in wide[first..stop].iter().enumerate() {
                            let st = parents.get(slot.parent);
                            if st == 1 || slot.name == NONE {
                                continue;
                            }
                            let rec = (first + offset) as u32;
                            if rec == self.scope || rec == ROOT {
                                continue;
                            }
                            if st == 0 && !parents.resolve(slot.parent, self.scope, table) {
                                continue;
                            }
                            let i = (slot.name & IDX) as usize;
                            if !run.contains(&i) {
                                continue;
                            }
                            let name = table.folded_at(i, &mut decoder);
                            if let Some(at) = finder.find(name)
                                && let Some(hit) = self.primary_hit(
                                    table,
                                    root,
                                    rec,
                                    i,
                                    || rank(name, 0, at),
                                    |_| true,
                                )
                            {
                                self.mark_seen(rec);
                                hits.push(hit);
                                if hits.len() == limit {
                                    return i + 1;
                                }
                            }
                        }
                    }
                }
            } else {
                let parent_at = table.slots.parent_reader();
                for i in run {
                    let rec = record(i);
                    let Some(parent) = parent_at(rec as usize) else {
                        continue;
                    };
                    if rec == self.scope || rec == ROOT || !parents.contains(parent, self.scope, table)
                    {
                        continue;
                    }
                    let name = table.folded_at(i, &mut decoder);
                    if let Some(at) = finder.find(name)
                        && let Some(hit) = self.primary_hit(
                            table,
                            root,
                            rec,
                            i,
                            || rank(name, 0, at),
                            |_| true,
                        )
                    {
                        self.mark_seen(rec);
                        hits.push(hit);
                        if hits.len() == limit {
                            return i + 1;
                        }
                    }
                }
            }
            cursor = run_end;
        }
        rows.end
    }

    fn mark_seen(&mut self, rec: u32) {
        let rec = rec as usize;
        if self.seen.len() <= rec / 64 {
            self.seen.resize(rec / 64 + 1, 0);
        }
        self.seen[rec / 64] |= 1 << (rec % 64);
    }

    fn primary_hit(
        &self,
        table: &Table,
        root: &str,
        rec: u32,
        i: usize,
        rank: impl FnOnce() -> u8,
        descends: impl Fn(u32) -> bool,
    ) -> Option<Hit> {
        if rec == NONE
            || rec == self.scope
            || (self.scope != ROOT && !descends(rec))
            // The link list owns every retained name of a known multi-name record, including
            // whichever name the journal currently puts in the primary arena slot.
            || table.aliases.contains_key(&rec)
        {
            return None;
        }
        let path = table.path(rec, root)?;
        let rank = rank();
        let (key, modified) = meta_key(table.meta.get(i), rank);
        Some(Hit {
            path,
            folder: table.is_dir(rec),
            noisy: key >= 4,
            rank,
            modified: modified.0,
        })
    }
}

fn rank(name: &[u8], start: usize, matched: usize) -> u8 {
    if matched == start {
        0
    } else if word_start(name[matched - 1]) {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn ready_table() -> Table {
        let mut table = Table::new();
        table.journal_current = true;
        table.finish_initial_links();
        table
    }

    fn drain(scan: &mut ScopedScan, table: &Table, query: &str, limit: usize) -> BTreeSet<String> {
        let finder = memmem::Finder::new(query);
        let mut paths = BTreeSet::new();
        loop {
            let mut hits = Vec::new();
            let done = scan.step(table, "C:\\", &finder, limit, &mut hits).unwrap();
            assert!(hits.len() <= limit);
            for hit in hits {
                assert!(paths.insert(hit.path), "duplicate hit");
            }
            if done {
                return paths;
            }
        }
    }

    #[test]
    fn indexed_pages_include_known_aliases_and_only_delegate_pruned_subtrees() {
        let mut table = ready_table();
        table.upsert(16, ROOT, "Work", true, false, 0);
        table.upsert(17, ROOT, "Work-old", true, false, 0);
        table.upsert(18, 16, "WinSxS", true, false, 0);
        table.upsert(19, 17, "report-primary.txt", false, false, 0);
        table.upsert(20, 16, "REPORT-local.txt", false, false, 0);
        table.mark_alias_parents([16, 17, 18]);
        table.set_aliases(
            19,
            vec![
                (17, "report-primary.txt".into()),
                (16, "report-alias.txt".into()),
                (18, "report-pruned.txt".into()),
            ],
        );
        table.set_aliases(
            20,
            vec![
                (16, "REPORT-local.txt".into()),
                (16, "report-local-alias.txt".into()),
            ],
        );
        let mut scan = table.begin_scoped_scan("C:\\", r"c:\work").unwrap();
        assert_eq!(scan.gaps(&table, "C:\\"), [r"C:\Work\WinSxS"]);
        assert_eq!(
            drain(&mut scan, &table, "report", 1),
            [
                r"C:\Work\REPORT-local.txt",
                r"C:\Work\report-alias.txt",
                r"C:\Work\report-local-alias.txt"
            ]
            .map(String::from)
            .into_iter()
            .collect()
        );

        let mut scan = table.begin_scoped_scan("C:\\", r"C:\Work\WinSxS").unwrap();
        assert_eq!(scan.gaps(&table, "C:\\"), [r"C:\Work\WinSxS"]);
        assert!(drain(&mut scan, &table, "report", 200).is_empty());
    }

    #[test]
    fn switching_the_primary_link_between_pages_keeps_both_names_once() {
        for first_page_size in [1, 2] {
            let mut table = ready_table();
            table.upsert(16, ROOT, "match-first.txt", false, false, 0);
            table.upsert(17, ROOT, "match-a.txt", false, false, 0);
            table.set_aliases(
                17,
                vec![(ROOT, "match-a.txt".into()), (ROOT, "match-b.txt".into())],
            );
            let mut scan = table.begin_scoped_scan("C:\\", "C:\\").unwrap();
            let finder = memmem::Finder::new("match-");
            let mut hits = Vec::new();
            while hits.len() < first_page_size {
                assert_eq!(
                    scan.step(&table, "C:\\", &finder, first_page_size, &mut hits),
                    Some(false)
                );
            }

            table.upsert(17, ROOT, "match-b.txt", false, false, 0);
            let mut paths = drain(&mut scan, &table, "match-", 1);
            for hit in hits {
                assert!(paths.insert(hit.path), "repeated name after primary switch");
            }
            assert_eq!(
                paths,
                [r"C:\match-first.txt", r"C:\match-a.txt", r"C:\match-b.txt"]
                    .map(String::from)
                    .into_iter()
                    .collect()
            );
        }
    }

    #[test]
    fn more_than_two_pages_survive_index_compaction_between_chunks() {
        let mut table = ready_table();
        table.upsert(16, ROOT, "Folder", true, false, 0);
        table.upsert(17, 16, "delete me", false, false, 0);
        for i in 20..451 {
            table.upsert(i, 16, &format!("Report-{i}.txt"), false, false, 0);
        }
        table.compress_names();
        let mut scan = table.begin_scoped_scan("C:\\", r"C:\Folder").unwrap();
        let mut first = Vec::new();
        assert_eq!(
            scan.step(
                &table,
                "C:\\",
                &memmem::Finder::new("report"),
                200,
                &mut first
            ),
            Some(false)
        );
        assert_eq!(first.len(), 200);
        table.remove(17);
        table.compact();
        let rest = drain(&mut scan, &table, "report", 200);
        assert_eq!(rest.len(), 231);
        assert!(first.iter().all(|hit| !rest.contains(&hit.path)));
    }

    #[test]
    fn a_moved_ancestor_invalidates_cached_scope_membership_between_pages() {
        let mut table = ready_table();
        table.upsert(16, ROOT, "Folder", true, false, 0);
        table.upsert(17, ROOT, "Movable", true, false, 0);
        table.upsert(18, 17, "Report-old.txt", false, false, 0);
        table.upsert(19, 16, "Report-first.txt", false, false, 0);
        for rec in 20..350 {
            table.upsert(rec, 17, &format!("document-{rec}.txt"), false, false, 0);
        }
        table.upsert(350, 17, "Report-moved.txt", false, false, 0);
        table.compress_names();
        let mut scan = table.begin_scoped_scan("C:\\", r"C:\Folder").unwrap();
        let mut hits = Vec::new();
        assert_eq!(
            scan.step(&table, "C:\\", &memmem::Finder::new("report"), 1, &mut hits),
            Some(false)
        );
        assert_eq!(hits[0].path, r"C:\Folder\Report-first.txt");
        table.upsert(17, 16, "Movable", true, false, 0);
        assert_eq!(
            drain(&mut scan, &table, "report", 1),
            [String::from(r"C:\Folder\Movable\Report-moved.txt")]
                .into_iter()
                .collect()
        );
    }

    #[test]
    fn packed_pages_visit_names_in_the_same_order_after_a_folder_moves() {
        fn next_page_after_move(packed: bool) -> BTreeSet<String> {
            let mut table = ready_table();
            table.upsert(16, ROOT, "Scope", true, false, 0);
            table.upsert(18, ROOT, "Moved", true, false, 0);
            // USN inserts and renames need not arrive in MFT record order.
            table.upsert(100, 16, "Report first.txt", false, false, 0);
            table.upsert(17, 18, "Report second.txt", false, false, 0);
            for rec in 101..400 {
                table.upsert(
                    rec,
                    ROOT,
                    &format!("unrelated-document-{rec}.txt"),
                    false,
                    false,
                    0,
                );
            }
            if packed {
                table.compress_names();
                assert!(table.fold.packed);
            }
            let mut scan = table.begin_scoped_scan("C:\\", r"C:\Scope").unwrap();
            let mut hits = Vec::new();
            let finder = memmem::Finder::new("report");
            assert_eq!(
                scan.step(&table, "C:\\", &finder, 1, &mut hits),
                Some(false)
            );
            assert_eq!(hits[0].path, r"C:\Scope\Report first.txt");
            table.upsert(18, 16, "Moved", true, false, 0);
            drain(&mut scan, &table, "report", 1)
        }
        let raw = next_page_after_move(false);
        assert_eq!(
            raw,
            [String::from(r"C:\Scope\Moved\Report second.txt")].into()
        );
        assert_eq!(next_page_after_move(true), raw);
    }

    #[test]
    fn ordered_scan_excludes_renames_appended_after_it_started() {
        let mut table = ready_table();
        table.upsert(16, ROOT, "Scope", true, false, 0);
        for rec in 17..400 {
            table.upsert(rec, 16, &format!("doc-{rec}.txt"), false, false, 0);
        }
        table.compress_names();
        assert_eq!(table.ordered_names, table.starts.len());
        let mut scan = table.begin_scoped_scan("C:\\", r"C:\Scope").unwrap();
        let mut hits = Vec::new();
        let finder = memmem::Finder::new("doc-");
        assert_eq!(
            scan.step(&table, "C:\\", &finder, 1, &mut hits),
            Some(false)
        );
        assert_eq!(hits[0].path, r"C:\Scope\doc-17.txt");

        table.upsert(19, 16, "doc-renamed.txt", false, false, 0);
        let rest = drain(&mut scan, &table, "doc-", 100);
        assert_eq!(rest.len(), 381);
        assert!(rest.contains(r"C:\Scope\doc-18.txt"));
        assert!(!rest.contains(r"C:\Scope\doc-19.txt"));
        assert!(!rest.contains(r"C:\Scope\doc-renamed.txt"));
    }

    #[test]
    fn ancestry_cache_survives_file_changes_and_tracks_directory_changes() {
        let mut table = ready_table();
        table.upsert(16, ROOT, "Scope", true, false, 0);
        table.upsert(17, 16, "Child", true, false, 0);
        let mut parents = ScopedParents::default();
        parents.track(&table, 16);
        assert!(parents.contains(17, 16, &table));
        let cached = parents.status.len();

        table.upsert(100, ROOT, "Unrelated.txt", false, false, 0);
        table.upsert(100, ROOT, "Other.txt", false, false, 0);
        table.remove(100);
        table.set_modified(17, 42);
        parents.track(&table, 16);
        assert_eq!(parents.status.len(), cached);
        assert_eq!(parents.get(17), 2);

        table.upsert(17, ROOT, "Child", true, false, 0);
        parents.track(&table, 16);
        assert_eq!(parents.get(17), 0);
        assert!(!parents.contains(17, 16, &table));
    }

    #[test]
    fn a_normal_timestamp_update_preserves_aliases_and_old_layout_cannot_overwrite_renames() {
        let mut table = ready_table();
        table.initial_links_complete = false;
        table.watch_touches(true);
        table.upsert(16, ROOT, "Report.txt", false, false, 0);
        table.touch(16);
        table.set_initial_aliases(
            16,
            vec![
                (ROOT, "Report.txt".into()),
                (ROOT, "Report-alias.txt".into()),
            ],
        );
        table.upsert(17, ROOT, "Report-new.txt", false, false, 0);
        table.require_link_lookup(17);
        table.set_aliases(
            17,
            vec![
                (ROOT, "Report-new.txt".into()),
                (ROOT, "Report-new-alias.txt".into()),
            ],
        );
        table.finish_link_lookup(17);
        table.set_initial_aliases(
            17,
            vec![
                (ROOT, "Report-old.txt".into()),
                (ROOT, "Report-old-alias.txt".into()),
            ],
        );
        table.finish_initial_links();
        let mut scan = table.begin_scoped_scan("C:\\", "C:\\").unwrap();
        assert_eq!(
            drain(&mut scan, &table, "report", 200),
            [
                r"C:\Report.txt",
                r"C:\Report-alias.txt",
                r"C:\Report-new.txt",
                r"C:\Report-new-alias.txt"
            ]
            .map(String::from)
            .into_iter()
            .collect()
        );
    }
}
