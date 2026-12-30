//! The results of a query: the best match in large, then one group by kind. The selected one shows
//! what else it can do as buttons at the end of its row.

use super::paint::white;
use super::{GLYPH_FOLDER, GLYPH_PIN, GLYPH_SETTINGS, Start, TEXT, TEXT_FAINT, TEXT_SECOND, View};
use crate::edit::Edit;
use crate::layout::{self as L, Hit, Rect};
use crate::model;
use crate::search::{self, Kind, Row};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

const GLYPH_CALC: &str = "\u{E8EF}";
const GLYPH_DOC: &str = "\u{E8A5}";
const GLYPH_ADMIN: &str = "\u{E7EF}";
const GLYPH_LOCATION: &str = "\u{ED43}";
const GLYPH_COPY: &str = "\u{E8C8}";
pub const GLYPH_UNPIN: &str = "\u{E77A}";
const GLYPH_OPEN: &str = "\u{E8A7}";

/// The best match's icon, and from its row's edge to it.
const HERO_ICON: f32 = 48.0;
const HERO_PAD: f32 = 20.0;

pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub type_text: String,
    pub folder: bool,
    pub icon: Option<ID2D1Bitmap1>,
    /// `search::file_rank` of the name, plus 4 for a noisy place (AppData, Windows): the merge order.
    pub rank: u8,
    /// Last write time (FILETIME ticks), 0 unknown: newer first inside a rank.
    pub modified: u64,
}

/// The results of the current query.
#[derive(Default)]
pub struct Found {
    pub rows: Vec<Row>,
    /// The selected row (an Item): what Enter opens.
    pub sel: Option<usize>,
    pub apps: Vec<(usize, u32)>,
    pub settings: Vec<(usize, u32)>,
    /// (expression, result) when the query is a sum.
    pub calc: Option<(String, String)>,
    pub files: Vec<FileEntry>,
    /// Bumped on every query; file batches of an older one are dropped.
    pub generation: u64,
    /// No batch of the current generation has arrived yet (the old files are still shown).
    pub files_stale: bool,
    pub files_done: bool,
}

impl Found {
    pub fn clear(&mut self) {
        let generation = self.generation;
        *self = Found { generation, ..Default::default() };
    }
}

#[derive(PartialEq, Eq)]
enum VisibleRow {
    BestHeader,
    Header(Kind),
    File(Kind, String, bool),
    Item(Kind, usize),
}

#[derive(PartialEq, Eq)]
struct VisibleSignature {
    sel: Option<usize>,
    empty_done: bool,
    rows: Vec<VisibleRow>,
}

/// What a button of the selected result or its context menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    RunAs,
    Location,
    CopyPath,
    Pin,
    Unpin,
    Copy,
    Calculator,
}

impl Act {
    pub fn glyph(self) -> &'static str {
        match self {
            Act::Open => GLYPH_OPEN,
            Act::RunAs => GLYPH_ADMIN,
            Act::Location => GLYPH_LOCATION,
            Act::CopyPath | Act::Copy => GLYPH_COPY,
            Act::Pin => GLYPH_PIN,
            Act::Unpin => GLYPH_UNPIN,
            Act::Calculator => GLYPH_CALC,
        }
    }
}

/// How a result is shown.
struct Shown<'a> {
    title: String,
    /// Under the best match's name.
    about: &'a str,
    /// The folder of a file, at the end of its row.
    place: &'a str,
    icon: Option<&'a ID2D1Bitmap1>,
    /// Without an icon.
    glyph: &'static str,
}

impl Start {
    /// Draws the search view once while cloaked, so the first key does not pay for font loading.
    pub fn warm(&mut self) {
        if self.shown {
            return;
        }
        let t = std::time::Instant::now();
        self.set_query("a".into());
        let _ = self.draw();
        self.set_query(String::new());
        crate::log::line(&format!("search: view warmed in {:.1} ms", t.elapsed().as_secs_f32() * 1000.0));
    }

    pub fn refresh_uses(&mut self) {
        self.app_uses = self.apps.iter().map(|a| self.usage.iter().find(|(id, _)| id.eq_ignore_ascii_case(&a.aumid)).map_or(0, |u| u.1)).collect();
    }

    /// Counts one more launch of an app (ranks it higher next time); returns the table to save.
    pub fn count_use(&mut self, aumid: &str) -> Vec<(String, u32)> {
        match self.usage.iter_mut().find(|(id, _)| id.eq_ignore_ascii_case(aumid)) {
            Some(u) => u.1 += 1,
            None => self.usage.push((aumid.to_string(), 1)),
        }
        self.usage.sort_by_key(|u| std::cmp::Reverse(u.1));
        self.refresh_uses();
        self.usage.clone()
    }

    /// Empties the field, and the results with it.
    pub(super) fn clear_query(&mut self) {
        self.query.clear();
        self.edit = Edit::default();
        self.search_offset = 0.0;
        self.search_drag = false;
        self.found.clear();
        self.pending_search_keys = None;
        self.focus_search();
    }

    /// Ranks apps and settings and runs the calculator for `q`, all in memory; files come later.
    /// With nothing to look for, the page the query was typed on comes back. Returns the new
    /// generation for the index query.
    pub fn set_query(&mut self, q: String) -> u64 {
        let blank = q.trim().is_empty();
        let apps = self.rank_apps(&q);
        let settings = search::rank(&self.settings_index, |_| 0, &q, 12);
        let calc = search::calc(&q).map(|v| (q.trim().to_string(), search::format_number(v, self.s.french)));
        let f = &mut self.found;
        f.generation += 1;
        f.apps = apps;
        f.settings = settings;
        f.calc = calc;
        f.files_stale = true;
        f.files_done = false;
        // Keep the files of the previous query that still match, until the index answers.
        let words: Vec<String> = q.split_whitespace().map(search::fold).collect();
        f.files.retain(|e| {
            let n = search::fold(&e.name);
            words.iter().all(|w| n.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(w.as_str())))
        });
        self.query = q;
        self.focus_search();
        if blank {
            self.found.clear();
            if self.view == View::Search {
                self.view = self.home;
                self.scroll_at_once(if self.home == View::AllApps { self.list_scroll } else { 0.0 });
            }
            return self.found.generation;
        }
        if self.view == View::AllApps {
            self.list_scroll = self.scroll.target();
        }
        self.view = View::Search;
        self.rebuild_rows(None);
        self.scroll_at_once(0.0);
        self.found.generation
    }

    fn rank_apps(&self, query: &str) -> Vec<(usize, u32)> {
        search::rank(&self.app_index, |i| search::use_bonus(self.app_uses.get(i).copied().unwrap_or(0)), query, 12)
    }

    pub fn refresh_app_results(&mut self) {
        self.found.apps = self.rank_apps(&self.query);
        self.rebuild_rows(None);
        self.scroll_at_once(0.0);
    }

    fn visible_signature(&self) -> VisibleSignature {
        let rows = self
            .found
            .rows
            .iter()
            .map(|r| match *r {
                Row::BestHeader => VisibleRow::BestHeader,
                Row::Header(k) => VisibleRow::Header(k),
                Row::Item(h) if matches!(h.kind, Kind::File | Kind::Folder) => {
                    let (path, icon) = self
                        .found
                        .files
                        .get(h.index)
                        .map_or((String::new(), false), |f| (f.path.clone(), f.icon.is_some()));
                    VisibleRow::File(h.kind, path, icon)
                }
                Row::Item(h) => VisibleRow::Item(h.kind, h.index),
            })
            .collect();
        VisibleSignature { sel: self.found.sel, empty_done: self.found.rows.is_empty() && self.found.files_done, rows }
    }

    /// Adds a batch of files from the index; false when it belongs to an older query or nothing visible changed.
    pub fn add_files(&mut self, generation: u64, mut files: Vec<FileEntry>, done: bool) -> bool {
        if generation != self.found.generation || self.view != View::Search {
            return false;
        }
        // Keep retained matching rows until a non-empty batch or the final empty reply lands.
        if self.found.files_stale && files.is_empty() && !done {
            return false;
        }
        let before = self.visible_signature();
        let keep = self.selected();
        // The first row is the best match and stays the first row; a row the arrows moved to, or
        // one of whose buttons they are on, stays selected by its path, since the merge reorders the
        // files.
        let moved = matches!(self.focus, Hit::Action(_)) || self.found.sel != search::next_item(&self.found.rows, None, 1);
        let keep_path = keep
            .filter(|h| moved && matches!(h.kind, search::Kind::File | search::Kind::Folder))
            .and_then(|h| self.found.files.get(h.index))
            .map(|f| f.path.clone());
        if self.found.files_stale {
            // Carry over already-loaded icons and type names so rows staying on screen do not flash.
            let prior: Vec<(String, Option<ID2D1Bitmap1>, String)> = self
                .found
                .files
                .drain(..)
                .filter(|e| e.icon.is_some() || !e.type_text.is_empty())
                .map(|e| (e.path, e.icon, e.type_text))
                .collect();
            for e in &mut files {
                if let Some((_, icon, type_text)) = prior.iter().find(|(p, _, _)| p.eq_ignore_ascii_case(&e.path)) {
                    if e.icon.is_none() && icon.is_some() {
                        e.icon = icon.clone();
                    }
                    if e.type_text.is_empty() && !type_text.is_empty() {
                        e.type_text = type_text.clone();
                    }
                }
            }
            self.found.files_stale = false;
        }
        // A row shown first without an icon (explorust-index's first batch) takes the icon of the
        // same path from the other source.
        for e in &files {
            if let Some(o) = self.found.files.iter_mut().find(|o| o.icon.is_none() && o.path.eq_ignore_ascii_case(&e.path)) {
                o.icon = e.icon.clone();
                if o.type_text.is_empty() {
                    o.type_text = e.type_text.clone();
                }
            }
        }
        self.found.files.extend(files);
        // The Windows index and explorust's own index answer the same query: one row per path.
        search::merge_files(&mut self.found.files, |f| f.path.as_str(), |f| (f.rank, f.modified), |f, r| f.rank = r);
        let keep = match (keep, keep_path) {
            (Some(h), Some(p)) => self.found.files.iter().position(|f| f.path.eq_ignore_ascii_case(&p)).map(|index| search::Hit { index, ..h }),
            // Unmoved, the selection follows the best match, whatever row the merge puts first.
            (k, _) if moved => k,
            _ => None,
        };
        self.found.files_done = self.found.files_done || done;
        self.rebuild_rows(keep);
        self.keep_in_bounds();
        if self.visible_signature() == before {
            return false;
        }
        self.dirty = true;
        true
    }

    /// Icons and type names for rows already shown (the second batch of a source); false when the
    /// batch belongs to an older query or no row took anything.
    pub fn update_files(&mut self, generation: u64, files: Vec<FileEntry>) -> bool {
        if generation != self.found.generation || self.view != View::Search {
            return false;
        }
        let mut changed = false;
        for u in files {
            if let Some(e) = self.found.files.iter_mut().find(|e| e.path.eq_ignore_ascii_case(&u.path)) {
                if e.icon.is_none() && u.icon.is_some() {
                    e.icon = u.icon;
                    changed = true;
                }
                if e.type_text.is_empty() && !u.type_text.is_empty() {
                    e.type_text = u.type_text;
                    changed = true;
                }
            }
        }
        if changed {
            self.dirty = true;
        }
        changed
    }

    fn rebuild_rows(&mut self, keep: Option<search::Hit>) {
        let f = &self.found;
        let folders: Vec<(usize, u32)> = (0..f.files.len())
            .filter(|&i| f.files[i].folder)
            .map(|i| (i, search::file_score(&f.files[i].name, &self.query, f.files[i].rank >= 4)))
            .collect();
        let files: Vec<(usize, u32)> = (0..f.files.len())
            .filter(|&i| !f.files[i].folder)
            .map(|i| (i, search::file_score(&f.files[i].name, &self.query, f.files[i].rank >= 4)))
            .collect();
        let rows = search::rows(f.calc.is_some(), &f.apps, &f.settings, &folders, &files);
        let sel = keep
            .and_then(|k| rows.iter().position(|r| matches!(r, Row::Item(h) if h.kind == k.kind && h.index == k.index)))
            .or_else(|| search::next_item(&rows, None, 1));
        self.found.rows = rows;
        self.found.sel = sel;
    }

    /// The selected result (the best match until the arrows move).
    pub fn selected(&self) -> Option<search::Hit> {
        match self.found.rows.get(self.found.sel?)? {
            Row::Item(h) => Some(*h),
            _ => None,
        }
    }

    /// Up and down through the results. The keyboard stays in the field.
    pub fn move_selection(&mut self, dir: isize) {
        self.focus_search();
        self.found.sel = search::next_item(&self.found.rows, self.found.sel, dir);
        let Some(i) = self.found.sel else { return };
        let Some(cur) = self.row_rect(i) else { return };
        // With the heading above it, when it is the first of its group.
        let top = if matches!(self.found.rows[i - 1], Row::Item(_)) {
            cur.y
        } else {
            self.row_rect(i - 1).map_or(cur.y, |b| b.y)
        };
        self.reveal(top, cur.bottom());
    }

    fn row_height(i: usize, row: Row) -> f32 {
        match row {
            Row::BestHeader => 0.0,
            Row::Header(_) => L::HEADING_H,
            Row::Item(_) if i == 1 => L::HERO_H,
            Row::Item(_) => L::ROW_H,
        }
    }

    fn row_rect(&self, index: usize) -> Option<Rect> {
        let row = *self.found.rows.get(index)?;
        let y: f32 = self.found.rows[..index].iter().enumerate().map(|(i, &r)| Self::row_height(i, r)).sum();
        Some(Rect::new(0.0, y, L::CONTENT_W, Self::row_height(index, row)))
    }

    pub(super) fn results_height(&self) -> f32 {
        self.found.rows.iter().enumerate().map(|(i, &r)| Self::row_height(i, r)).sum()
    }

    /// Result row `i` where it is drawn now.
    pub fn result_box(&self, i: usize) -> Option<Rect> {
        Some(self.on_screen(self.row_rect(i)?))
    }

    pub(super) fn hit_results(&self, x: f32, y: f32) -> Hit {
        let over = |hit| self.box_of(hit).is_some_and(|b| b.contains(x, y));
        let buttons = (1..self.actions().len()).map(Hit::Action);
        let rows = (0..self.found.rows.len()).filter(|&i| matches!(self.found.rows[i], Row::Item(_))).map(Hit::Row);
        buttons.chain(rows).find(|&hit| over(hit)).unwrap_or(Hit::None)
    }

    pub fn is_pinned(&self, aumid: &str) -> bool {
        self.pins.iter().any(|p| p.eq_ignore_ascii_case(aumid))
    }

    /// What a result can do, in Windows' order. The first is what opening it does.
    pub fn actions_of(&self, h: search::Hit) -> Vec<Act> {
        match h.kind {
            Kind::Calc => vec![Act::Copy, Act::Calculator],
            Kind::App => {
                let Some(a) = self.apps.get(h.index) else { return Vec::new() };
                let mut v = vec![Act::Open];
                if !a.aumid.contains('!') {
                    v.push(Act::RunAs);
                    v.push(Act::Location);
                }
                v.push(if self.is_pinned(&a.aumid) { Act::Unpin } else { Act::Pin });
                v
            }
            Kind::Setting => vec![Act::Open],
            Kind::File | Kind::Folder => vec![Act::Open, Act::Location, Act::CopyPath],
        }
    }

    pub fn actions(&self) -> Vec<Act> {
        self.selected().map_or(Vec::new(), |h| self.actions_of(h))
    }

    pub fn act_label(&self, a: Act) -> &'static str {
        let s = self.s;
        match a {
            Act::Open => s.open,
            Act::RunAs => s.run_as,
            Act::Location => s.location,
            Act::CopyPath => s.copy_path,
            Act::Pin => s.pin,
            Act::Unpin => s.unpin,
            Act::Copy => s.copy,
            Act::Calculator => s.open_calc,
        }
    }

    fn kind_header(&self, k: Kind) -> &'static str {
        match k {
            Kind::Calc => self.s.kind_calc,
            Kind::App => self.s.results,
            Kind::Setting => self.s.settings,
            Kind::Folder => self.s.folders,
            Kind::File => self.s.documents,
        }
    }

    fn show(&self, hit: search::Hit) -> Shown<'_> {
        let (title, about, place, icon, glyph) = match hit.kind {
            Kind::Calc => {
                let (sum, value) = self.found.calc.as_ref().map_or(("", ""), |(s, v)| (s, v));
                (format!("= {value}"), sum, "", None, GLYPH_CALC)
            }
            Kind::App => {
                let app = &self.apps[hit.index];
                (app.name.clone(), self.s.kind_app, "", app.icon.as_ref(), "")
            }
            Kind::Setting => (self.settings[hit.index].name.clone(), self.s.kind_setting, "", None, GLYPH_SETTINGS),
            Kind::File | Kind::Folder => {
                let f = &self.found.files[hit.index];
                let place = model::place(&f.path, &self.home_folder);
                (f.name.clone(), place, place, f.icon.as_ref(), if f.folder { GLYPH_FOLDER } else { GLYPH_DOC })
            }
        };
        Shown { title, about, place, icon, glyph }
    }

    pub(super) fn draw_results(&self) {
        let list = self.geometry.list();
        if self.found.rows.is_empty() && self.found.files_done {
            let x = list.x + L::ROW_PAD;
            self.paint.write(&self.paint.fonts.row, self.s.no_results, x, list.right(), list.y + 27.0, TEXT_SECOND);
        }
        let current = self.current();
        let mut y = 0.0;
        for (i, row) in self.found.rows.iter().enumerate() {
            let h = Self::row_height(i, *row);
            let b = self.on_screen(Rect::new(0.0, y, L::CONTENT_W, h));
            y += h;
            if b.bottom() < list.y || b.y > list.bottom() {
                continue;
            }
            match *row {
                Row::BestHeader => {}
                Row::Header(kind) => {
                    let x = b.x + L::ROW_PAD;
                    self.paint.write(&self.paint.fonts.heading, self.kind_header(kind), x, b.right(), b.bottom() - 11.0, TEXT_FAINT);
                }
                Row::Item(hit) => self.paint.on_highlight(current == Hit::Row(i), || self.draw_result(i, hit, b)),
            }
        }
    }

    fn draw_result(&self, i: usize, hit: search::Hit, b: Rect) {
        let shown = self.show(hit);
        // The buttons come in as the highlight lands on their row.
        let buttons = if self.found.sel == Some(i) { self.actions_of(hit) } else { Vec::new() };
        let near = self.glide.over(b.frame());
        let count = buttons.len().saturating_sub(1);
        for (k, act) in buttons.into_iter().skip(1).enumerate() {
            self.draw_action(act, Hit::Action(k + 1), L::action(b, k, count), near);
        }
        let right = if count > 0 { L::action(b, 0, count).x - 8.0 } else { b.right() - L::ROW_PAD };
        let fonts = &self.paint.fonts;
        if i == 1 {
            let x = b.x + HERO_PAD + HERO_ICON / 2.0;
            match shown.icon {
                Some(icon) => self.paint.icon(icon, x, b.middle(), HERO_ICON),
                None => self.paint.glyph(&fonts.glyph_big, shown.glyph, x, b.middle(), 32.0, TEXT),
            }
            let x = b.x + HERO_PAD + HERO_ICON + 16.0;
            self.paint.write(&fonts.title, &shown.title, x, right, b.y + 42.0, TEXT);
            self.paint.write(&fonts.small, shown.about, x, right, b.y + 62.0, TEXT_SECOND);
            return;
        }
        let x = b.x + L::ROW_PAD + L::LIST_ICON + L::ROW_TEXT;
        let (mut title_end, room) = (right, right - x);
        if !shown.place.is_empty() {
            title_end = x + self.paint.width(&fonts.row, &shown.title).min(room * 0.7);
            self.paint.write(&fonts.path, shown.place, title_end + 24.0, right, b.middle() + 4.5, TEXT_FAINT);
            title_end += 1.0;
        }
        self.draw_row(b, shown.icon, shown.glyph, &shown.title, title_end);
    }

    fn draw_action(&self, act: Act, hit: Hit, b: Rect, opacity: f32) {
        if self.focus == hit {
            self.paint.plate(&Rect::new(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0), 6.0, white(0.14));
        }
        self.paint.glyph(&self.paint.fonts.glyph_small, act.glyph(), b.x + b.w / 2.0, b.middle(), 16.0, white(opacity));
    }
}
