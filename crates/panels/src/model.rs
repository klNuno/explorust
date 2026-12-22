//! The panel's state without a window: its two pages, what each key and click does, the layout,
//! the scroll and the highlight. Sizes are in DIPs.

mod keys;
mod layout;
#[cfg(test)]
mod tests;

use crate::clip::{self, Body};
use crate::table::{self, Group, Tones};
use render::motion::{FOLLOW, Frame, Glide, Spring};

pub use keys::Key;
pub use layout::{COLUMN, H, HEADER, PANE, STRIP, W, group_frame, rail_frame};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Clipboard,
    Emoji,
}

/// What the highlight can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Page(Page),
    /// Clears the history, at the bottom of the rail.
    Clear,
    /// Turns Windows' clipboard history on.
    Enable,
    /// A cell of the page, by its place.
    Item(usize),
    /// A group of the strip, by its place in `Group::ALL`.
    Group(usize),
    /// A skin tone of the open choice.
    Tone(usize),
}

/// What the window must do.
#[derive(Clone, PartialEq)]
pub enum Effect {
    None,
    Close,
    /// Paste the history entry of this id.
    Paste(String),
    Delete(String),
    Clear,
    Enable,
    /// Type this text, the panel stays open.
    Insert(String),
}

/// What Windows said about its history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    /// Not answered yet: the page stays blank rather than claim it is empty.
    Unknown,
    Off,
    Denied,
    On,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// An entry of `Model::entries`.
    Clip(usize),
    /// An emoji of `Model::table`.
    Emoji(usize),
    /// A recent pick, toned or not.
    Recent(usize),
}

/// One item of the page. Its frame does not count the scroll.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub frame: Frame,
    pub what: What,
}

/// The open choice of skin tones.
pub struct ToneChoice {
    /// The cell it belongs to.
    pub cell: usize,
    pub frame: Frame,
    pub options: Vec<String>,
}

pub struct Model {
    pub page: Page,
    pub query: String,
    pub history: History,
    pub entries: Vec<clip::Entry>,
    /// Every emoji the installed font draws.
    pub table: Vec<table::Entry>,
    /// The last picks. The page shows the ones it had when it was laid out, so that a pick does
    /// not move the grid under the pointer.
    pub recents: Vec<String>,
    pub cells: Vec<Cell>,
    pub headings: Vec<(Group, f32)>,
    /// Recent picks as laid out.
    pub shown_recents: Vec<String>,
    height: f32,
    scroll: Spring,
    pub selected: Option<Target>,
    pub glide: Glide,
    pub tones: Option<ToneChoice>,
    /// Where the pointer is, None since the keyboard moved the highlight.
    pointer: Option<(f32, f32)>,
    /// Where the pointer was last seen. Windows also sends a move when the panel opens under a
    /// pointer that rests: that one must not take the highlight from the first item.
    last_seen: Option<(f32, f32)>,
    pub animate: bool,
}

pub fn inside(frame: Frame, x: f32, y: f32) -> bool {
    x >= frame[0] && x < frame[0] + frame[2] && y >= frame[1] && y < frame[1] + frame[3]
}

impl Model {
    pub fn new() -> Model {
        Model {
            page: Page::Clipboard,
            query: String::new(),
            history: History::Unknown,
            entries: Vec::new(),
            table: Vec::new(),
            recents: Vec::new(),
            cells: Vec::new(),
            headings: Vec::new(),
            shown_recents: Vec::new(),
            height: 0.0,
            scroll: Spring::at(0.0),
            selected: None,
            glide: Glide::default(),
            tones: None,
            pointer: None,
            last_seen: None,
            animate: true,
        }
    }

    /// Shows `page` from its top, without a filter, its first item highlighted.
    pub fn open(&mut self, page: Page) {
        self.page = page;
        self.query.clear();
        self.pointer = None;
        self.last_seen = None;
        self.refill();
    }

    /// Lets go of what only an open panel needs.
    pub fn close(&mut self) {
        self.query.clear();
        self.tones = None;
        self.cells = Vec::new();
        self.headings = Vec::new();
        self.selected = None;
        self.glide = Glide::default();
        self.pointer = None;
    }

    /// Windows' history changed. The highlight stays on its place in the list.
    pub fn set_history(&mut self, history: History, entries: Vec<clip::Entry>) {
        self.history = history;
        self.entries = entries;
        if self.page == Page::Clipboard {
            let was = self.selected;
            self.layout();
            self.scroll.to(self.scroll.target().min(self.max_scroll()));
            let kept = match was {
                Some(Target::Item(i)) if !self.cells.is_empty() => Some(Target::Item(i.min(self.cells.len() - 1))),
                Some(Target::Page(_)) => was,
                Some(Target::Clear) if self.can_clear() => was,
                _ => self.first(),
            };
            self.select(kept);
        }
    }

    /// The emojis the font draws are known.
    pub fn set_table(&mut self, table: Vec<table::Entry>) {
        self.table = table;
        if self.page == Page::Emoji {
            self.refill();
        }
    }

    pub fn type_char(&mut self, c: char) {
        if !c.is_control() && !(c == ' ' && self.query.is_empty()) && self.query.chars().count() < 60 {
            self.query.push(c);
            self.refill();
        }
    }

    fn refill(&mut self) {
        self.tones = None;
        self.layout();
        self.scroll.jump(0.0);
        self.select(self.first());
    }

    fn first(&self) -> Option<Target> {
        if self.page == Page::Clipboard && self.history == History::Off {
            return Some(Target::Enable);
        }
        (!self.cells.is_empty()).then_some(Target::Item(0))
    }

    pub fn can_clear(&self) -> bool {
        self.page == Page::Clipboard && self.history == History::On && !self.entries.is_empty()
    }

    pub fn scroll(&self) -> f32 {
        self.scroll.value()
    }

    fn max_scroll(&self) -> f32 {
        (self.height - self.view()[3]).max(0.0)
    }

    /// The part of the pane that scrolls.
    pub fn view(&self) -> Frame {
        layout::view(self.page)
    }

    /// A frame of the page's content, on the panel.
    pub fn on_panel(&self, frame: Frame) -> Frame {
        [frame[0], frame[1] - self.scroll.value(), frame[2], frame[3]]
    }

    pub fn frame_of(&self, target: Target) -> Option<Frame> {
        match target {
            Target::Item(i) => self.cells.get(i).map(|c| self.on_panel(c.frame)),
            Target::Tone(i) => self.tones.as_ref().map(|t| layout::tone_frame(t.frame, i)),
            Target::Page(page) => Some(rail_frame(page as usize)),
            Target::Clear => Some(layout::CLEAR),
            Target::Enable => Some(layout::ENABLE),
            Target::Group(i) => Some(group_frame(i)),
        }
    }

    fn select(&mut self, target: Option<Target>) {
        self.selected = target;
        self.glide.to(target.and_then(|t| self.frame_of(t)));
        self.settle_if_still();
    }

    fn settle_if_still(&mut self) {
        if !self.animate {
            let by = self.scroll.target() - self.scroll.value();
            self.scroll.jump(self.scroll.target());
            self.glide.shift(0.0, -by);
            self.glide.settle();
        }
    }

    /// The group at the top of the page.
    pub fn current_group(&self) -> Option<Group> {
        let top = self.scroll.target() + self.view()[1] + 1.0;
        self.headings.iter().rev().find(|(_, y)| *y <= top).or(self.headings.first()).map(|(g, _)| *g)
    }

    /// One frame of `dt` seconds; false once at rest.
    pub fn tick(&mut self, dt: f32) -> bool {
        let before = self.scroll.value();
        let mut moving = self.scroll.tick(dt, FOLLOW);
        let by = self.scroll.value() - before;
        if by != 0.0 {
            if matches!(self.selected, Some(Target::Item(_))) {
                self.glide.shift(0.0, -by);
            }
            self.follow_pointer();
        }
        moving |= self.glide.tick(dt);
        moving
    }

    /// What is under a point of the panel.
    pub fn hit(&self, x: f32, y: f32) -> Option<Target> {
        if let Some(t) = &self.tones {
            return (0..t.options.len()).map(Target::Tone).find(|t| self.frame_of(*t).is_some_and(|f| inside(f, x, y)));
        }
        let fixed = [Target::Page(Page::Clipboard), Target::Page(Page::Emoji)]
            .into_iter()
            .chain(self.can_clear().then_some(Target::Clear))
            .chain((self.page == Page::Clipboard && self.history == History::Off).then_some(Target::Enable))
            .chain((0..self.groups_shown()).map(Target::Group));
        if let Some(t) = fixed.into_iter().find(|t| self.frame_of(*t).is_some_and(|f| inside(f, x, y))) {
            return Some(t);
        }
        inside(self.view(), x, y).then(|| (0..self.cells.len()).find(|&i| inside(self.on_panel(self.cells[i].frame), x, y)).map(Target::Item))?
    }

    pub fn groups_shown(&self) -> usize {
        if self.page == Page::Emoji { Group::ALL.len() } else { 0 }
    }

    /// The pointer moved: the highlight goes to what is under it, and stays when that is nothing.
    /// True when it went to something else.
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        let (before, selected) = (self.last_seen.replace((x, y)), self.selected);
        if before.is_some_and(|b| b != (x, y)) {
            self.pointer = Some((x, y));
            self.follow_pointer();
        }
        self.selected != selected
    }

    fn follow_pointer(&mut self) {
        if let Some((x, y)) = self.pointer
            && let Some(t) = self.hit(x, y)
            && self.selected != Some(t)
        {
            self.select(Some(t));
        }
    }

    /// Scrolls by `by` DIPs, down when positive.
    pub fn wheel(&mut self, by: f32) {
        if self.tones.is_none() {
            self.scroll.to((self.scroll.target() + by).clamp(0.0, self.max_scroll()));
            self.settle_if_still();
            if !self.animate {
                self.follow_pointer();
            }
        }
    }

    /// Whether the highlighted entry shows its delete button at this point.
    pub fn on_delete(&self, x: f32, y: f32) -> bool {
        self.delete_frame().is_some_and(|f| inside(f, x, y)) && inside(self.view(), x, y)
    }

    /// The delete button of the highlighted clipboard entry.
    pub fn delete_frame(&self) -> Option<Frame> {
        let Some(Target::Item(i)) = self.selected else { return None };
        if self.page != Page::Clipboard {
            return None;
        }
        let [x, y, w, _] = self.frame_of(Target::Item(i))?;
        Some([x + w - 38.0, y + 6.0, 32.0, 32.0])
    }

    pub fn click(&mut self, x: f32, y: f32) -> Effect {
        let Some(target) = self.hit(x, y) else {
            self.close_tones();
            return Effect::None;
        };
        if self.selected != Some(target) {
            self.select(Some(target));
        }
        if self.on_delete(x, y) { self.delete() } else { self.activate() }
    }

    /// Opens the choice of tones of the emoji at a point (a right click, a long press).
    pub fn choose_tone_at(&mut self, x: f32, y: f32) -> bool {
        self.close_tones();
        let Some(target @ Target::Item(_)) = self.hit(x, y) else { return false };
        self.select(Some(target));
        self.choose_tone()
    }

    /// Opens the choice of tones of the highlighted emoji. False when it has none.
    fn choose_tone(&mut self) -> bool {
        let Some(Target::Item(cell)) = self.selected else { return false };
        let Some(entry) = self.entry_at(cell).filter(|e| e.tones != Tones::None) else { return false };
        let Some(at) = self.frame_of(Target::Item(cell)) else { return false };
        let options = entry.toned();
        self.tones = Some(ToneChoice { cell, frame: layout::tone_choice(at, options.len()), options });
        self.pointer = None;
        self.select(Some(Target::Tone(0)));
        true
    }

    fn entry_at(&self, cell: usize) -> Option<table::Entry> {
        match self.cells.get(cell)?.what {
            What::Emoji(i) => self.table.get(i).copied(),
            What::Recent(i) => self.table.iter().find(|e| e.text == self.shown_recents[i]).copied(),
            What::Clip(_) => None,
        }
    }

    /// Closes the choice of tones. False when none was open.
    fn close_tones(&mut self) -> bool {
        let Some(t) = self.tones.take() else { return false };
        self.select(Some(Target::Item(t.cell)));
        true
    }

    /// The text of an emoji cell.
    pub fn text_of(&self, what: &What) -> &str {
        match what {
            What::Emoji(i) => self.table.get(*i).map_or("", |e| e.text),
            What::Recent(i) => self.shown_recents.get(*i).map_or("", |t| t),
            What::Clip(_) => "",
        }
    }

    /// The name of the highlighted emoji, shown while nothing is typed.
    pub fn name(&self, french: bool) -> &'static str {
        let cell = match (self.selected, &self.tones) {
            (_, Some(t)) => t.cell,
            (Some(Target::Item(i)), None) => i,
            _ => return "",
        };
        self.entry_at(cell).map_or("", |e| e.name(french))
    }

    fn activate(&mut self) -> Effect {
        match self.selected {
            Some(Target::Page(page)) => {
                self.query.clear();
                if self.page != page {
                    self.page = page;
                    self.tones = None;
                    self.layout();
                    self.scroll.jump(0.0);
                }
                Effect::None
            }
            Some(Target::Clear) => Effect::Clear,
            Some(Target::Enable) => Effect::Enable,
            Some(Target::Group(i)) => {
                self.jump_to(Group::ALL[i]);
                Effect::None
            }
            Some(Target::Tone(i)) => {
                let text = self.tones.as_ref().and_then(|t| t.options.get(i).cloned());
                self.close_tones();
                text.map_or(Effect::None, Effect::Insert)
            }
            Some(Target::Item(i)) => match self.cells.get(i).map(|c| c.what.clone()) {
                Some(What::Clip(e)) => Effect::Paste(self.entries[e].id.clone()),
                Some(what) => Effect::Insert(self.text_of(&what).to_string()),
                None => Effect::None,
            },
            None => Effect::None,
        }
    }

    fn delete(&mut self) -> Effect {
        let Some(Target::Item(i)) = self.selected else { return Effect::None };
        let Some(What::Clip(e)) = self.cells.get(i).map(|c| c.what.clone()) else { return Effect::None };
        // Gone at once: an Enter right behind it is for the next one. Windows' own list follows.
        let entry = self.entries.remove(e);
        let left = std::mem::take(&mut self.entries);
        self.set_history(self.history, left);
        Effect::Delete(entry.id)
    }

    /// Scrolls to a group, out of a search if one is on.
    fn jump_to(&mut self, group: Group) {
        if !self.query.is_empty() {
            self.query.clear();
            self.layout();
        }
        if let Some((_, y)) = self.headings.iter().find(|(g, _)| *g == group) {
            self.scroll.to((y - self.view()[1]).clamp(0.0, self.max_scroll()));
            self.settle_if_still();
        }
    }

    /// The size an image of the history is drawn at.
    pub fn image_size(body: &Body) -> (f32, f32) {
        let Body::Image { width, height, .. } = body else { return (0.0, 0.0) };
        let (w, h) = clip::fit(*width, *height, layout::IMAGE.0, layout::IMAGE.1);
        (w as f32, h as f32)
    }
}

impl Default for Model {
    fn default() -> Self {
        Model::new()
    }
}
