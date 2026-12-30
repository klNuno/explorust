//! The window's drawing: its buttons, the pages down the left, the miniature desktop on the user's
//! own wallpaper ([`stage`]), the pane with the page's settings ([`pane`]), and the welcome.

use crate::canvas::{Canvas, Font, Image, Wall};
use crate::cover;
use crate::glass::{self, Under as Below, white};
use crate::layout::{self, Rect};
use crate::motion::{Key, Motion};
use crate::update::Update;
use render::kit::{self, Rgba};
use render::style::{Document, Material, Part};
use std::cell::{Cell, RefCell};
use std::ops::Deref;

mod pane;
mod stage;
mod welcome;

pub use pane::KNOB;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Surface(Part),
    Explorust,
    /// The first run, over the whole window.
    Welcome(Step),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Look,
    Keys,
    Done,
}

impl Step {
    pub const ALL: [Self; 3] = [Self::Look, Self::Keys, Self::Done];

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self as usize + 1).copied()
    }
    pub fn back(self) -> Option<Self> {
        (self as usize).checked_sub(1).map(|i| Self::ALL[i])
    }
}

impl Page {
    /// The pages down the left.
    pub const ALL: [Self; 7] = [
        Self::Surface(Part::Taskbar),
        Self::Surface(Part::Start),
        Self::Surface(Part::Notifications),
        Self::Surface(Part::Files),
        Self::Surface(Part::Menus),
        Self::Surface(Part::Switcher),
        Self::Explorust,
    ];

    fn label(self, fr: bool) -> &'static str {
        match self {
            Self::Surface(part) => part_label(part, fr),
            Self::Explorust | Self::Welcome(_) => "explorust",
        }
    }
}

/// A button of the window itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chrome {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A page of [`Page::ALL`], by its place.
    Page(u8),
    Material(Part, Material),
    Opacity(Part),
    /// Gives every surface the look of this one.
    Everywhere(Part),
    Reset(Part),
    /// The switch of a row of [`crate::options`].
    Switch(u8),
    /// One choice of a row.
    Pick(u8, u8),
    RestoreAll,
    /// Brings back the looks the last wide change replaced.
    Undo,
    Fallback,
    Uninstall,
    /// Installs the version offered.
    Update,
    /// Asks again for the latest version.
    Check,
    Welcome,
    /// The welcome: a material for every surface, its next step (the last one ends it), its end.
    Look(Material),
    Next,
    Skip,
    /// Offers the rehearsal of the way out again.
    Rehearse,
    Chrome(Chrome),
    /// The miniature desktop: nothing to click, but its hidden taskbar comes back under the pointer.
    Stage,
}

impl Action {
    pub fn page(self) -> Option<Page> {
        match self {
            Self::Page(i) => Page::ALL.get(i as usize).copied(),
            _ => None,
        }
    }
}

/// The action that shows `page`.
pub fn go_to(page: Page) -> Option<Action> {
    Page::ALL.iter().position(|&p| p == page).map(|i| Action::Page(i as u8))
}

#[derive(Clone, Copy)]
pub struct Hit {
    pub action: Action,
    pub rect: Rect,
    /// The part of the window that shows it (a row scrolls under the pane's edges).
    pub clip: Rect,
}

impl Hit {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.rect.contains(x, y) && self.clip.contains(x, y)
    }
}

/// The rehearsal of the way out, on the welcome's second step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rehearsal {
    /// This guard has none, or cannot be asked: the keys would really leave.
    #[default]
    None,
    /// It can be asked for, and is not now.
    Ready,
    /// The guard listens: the keys do nothing but answer.
    Open,
    /// It heard them.
    Heard,
}

pub struct Model {
    pub doc: Document,
    pub page: Page,
    pub hovered: Option<Action>,
    pub pressed: Option<Action>,
    pub focused: Option<Action>,
    /// The keyboard moved last: the focused control shows its ring.
    pub keyboard: bool,
    pub scroll: f32,
    /// The stored values, one per row of [`crate::options`] (None: its default applies).
    pub values: Vec<Option<u32>>,
    /// What the taskbar leaves to Smooth while it runs ([`bus::yielded`]).
    pub yielded: u32,
    pub fr: bool,
    /// The last change could not be stored.
    pub error: bool,
    /// The button that replaced looks, and the document before it: it offers to undo that until
    /// the page or a look changes.
    pub undo: Option<(Action, Document)>,
    pub accent: (u8, u8, u8),
    /// Windows' light theme, for the surfaces that follow it; Settings itself is always dark.
    pub light: bool,
    pub zoomed: bool,
    pub update: Update,
    pub rehearsal: Rehearsal,
    /// Ctrl, Alt, Shift and F12, held now.
    pub held: [bool; 4],
    /// The time and the date on the miniature's clock.
    pub clock: (String, String),
}

impl Model {
    /// 1 when Smooth has the place of `page`, else 0.
    fn cover(&self, page: Page) -> f32 {
        f32::from(cover::covered(page, self.yielded))
    }

    /// What the button of `action` does now, and its text.
    fn button(&self, action: Action, text: &'static str) -> (Action, &'static str) {
        match &self.undo {
            Some((done, _)) if *done == action => (Action::Undo, tr(self.fr, "Undo", "Annuler")),
            _ => (action, text),
        }
    }

    /// The material every surface has.
    fn look(&self) -> Option<Material> {
        let first = self.doc.get(Part::Taskbar).material;
        surfaces().all(|p| self.doc.get(p).material == first).then_some(first)
    }
}

/// The state of the window a frame is drawn in.
#[derive(Clone, Copy)]
pub struct Ground {
    pub w: f32,
    pub h: f32,
    pub under: Below,
    /// Seconds since the previous frame.
    pub dt: f32,
    pub animate: bool,
}

pub struct Frame {
    pub hits: Vec<Hit>,
    /// Something is still on its way: draw again.
    pub moving: bool,
    /// Where the pane was drawn, on its way to the scroll asked for.
    pub scroll: f32,
}

pub fn tr(fr: bool, en: &'static str, french: &'static str) -> &'static str {
    if fr { french } else { en }
}

pub fn material_label(material: Material, fr: bool) -> &'static str {
    match material {
        Material::Windows => "Windows",
        Material::Acrylic => tr(fr, "Acrylic", "Acrylique"),
        Material::Transparent => "Transparent",
        Material::Mica => "Mica",
        Material::Oled => tr(fr, "OLED black", "Noir OLED"),
    }
}

/// The surfaces a style can be given to. Quick settings is a Windows panel.
pub fn surfaces() -> impl Iterator<Item = Part> {
    Part::ALL.into_iter().filter(|&p| p != Part::QuickSettings)
}

fn part_label(part: Part, fr: bool) -> &'static str {
    match part {
        Part::Taskbar => tr(fr, "Taskbar", "Barre des tâches"),
        Part::Start => tr(fr, "Start", "Démarrer"),
        Part::Notifications => "Notifications",
        Part::QuickSettings => tr(fr, "Quick settings", "Paramètres rapides"),
        Part::Files => tr(fr, "File Explorer", "Explorateur de fichiers"),
        Part::Menus => tr(fr, "Context menus", "Menus contextuels"),
        Part::Switcher => "Alt+Tab",
    }
}

fn part_glyph(part: Part) -> &'static str {
    match part {
        Part::Taskbar => "\u{E90E}",
        Part::Start => "\u{E8FC}",
        Part::Notifications => "\u{EA8F}",
        Part::QuickSettings => "\u{E713}",
        Part::Files => "\u{E8B7}",
        Part::Menus => "\u{E8FD}",
        Part::Switcher => "\u{E7C4}",
    }
}

fn faded(c: Rgba, by: f32) -> Rgba {
    [c[0], c[1], c[2], c[3] * by]
}

/// The accent as Windows draws it on dark ground: lighter, with dark marks on it.
fn light((r, g, b): (u8, u8, u8)) -> Rgba {
    let up = |c: u8| f32::from(c) / 255.0 * 0.6 + 0.4;
    [up(r), up(g), up(b), 1.0]
}

/// What moves in the window, from one frame to the next.
#[derive(Default)]
pub struct Scene {
    motion: RefCell<Motion>,
    /// The page of the previous frame: a new one brings its surface in.
    shown: Cell<Option<Page>>,
}

impl Scene {
    /// The wallpaper was read: it comes in over the plain ground.
    pub fn wallpaper_arrived(&self) {
        self.motion.borrow_mut().set(Key::Wallpaper, 0.0);
    }

    fn pen<'a>(&'a self, canvas: &'a dyn Canvas, m: &'a Model, g: Ground) -> Pen<'a> {
        Pen { canvas, motion: &self.motion, m, g }
    }

    /// Draws a frame, between the canvas's own begin and end.
    pub fn draw(&self, canvas: &dyn Canvas, m: &Model, g: Ground) -> Frame {
        self.motion.borrow_mut().begin(g.dt, g.animate);
        if self.shown.replace(Some(m.page)).is_some_and(|page| page != m.page) {
            let mut motion = self.motion.borrow_mut();
            motion.set(Key::Surface, 0.0);
            motion.set(Key::Scroll, 0.0);
            motion.set(Key::Cover, m.cover(m.page));
        }
        let mut hits = Vec::new();
        let scroll = self.pen(canvas, m, g).window(&mut hits);
        Frame { hits, moving: self.motion.borrow().moving(), scroll }
    }

    /// `m.scroll` kept inside the page as it is laid out in the window of `g` now.
    pub fn clamp_scroll(&self, canvas: &dyn Canvas, m: &Model, g: Ground) -> f32 {
        let pen = self.pen(canvas, m, g);
        let pane = layout::frame(g.w, g.h, pen.wanted()).pane;
        layout::clamp_scroll(m.scroll, layout::page(pane.w, &pen.content(None)).height, pane.h)
    }
}

/// One frame being drawn. The strokes are the canvas's.
struct Pen<'a> {
    canvas: &'a dyn Canvas,
    motion: &'a RefCell<Motion>,
    m: &'a Model,
    g: Ground,
}

impl<'a> Deref for Pen<'a> {
    type Target = dyn Canvas + 'a;
    fn deref(&self) -> &Self::Target {
        self.canvas
    }
}

impl Pen<'_> {
    /// Where `key` is in this frame ([`Motion::to`]).
    fn go(&self, key: Key, target: f32) -> f32 {
        self.motion.borrow_mut().to(key, target)
    }

    /// How lit `action` is: at once under the pointer or a finger, fading after.
    fn lit(&self, action: Action) -> f32 {
        self.motion.borrow_mut().lit(Key::Lit(action), self.m.hovered == Some(action))
    }

    /// The ink of `item`, whose place is taken as far as `cover`: all of it as long as the pointer
    /// or the keyboard is on one of its actions, fading after.
    fn ink(&self, item: Action, least: f32, cover: f32, holds: impl Fn(Action) -> bool) -> f32 {
        let m = self.m;
        let on = m.hovered.is_some_and(&holds) || m.keyboard && m.focused.is_some_and(&holds);
        cover::ink(least, cover, self.motion.borrow_mut().lit(Key::Ink(item), on))
    }

    /// Windows draws no material: the miniature shows none either.
    fn solid(&self) -> bool {
        self.g.under != Below::Backdrop
    }

    fn line(&self, r: Rect, radius: f32, width: f32, color: Rgba) {
        self.edge(r, radius, width, color, color);
    }

    /// The light on the edge of a piece of glass; in High Contrast a line that shows.
    fn rim(&self, r: Rect, radius: f32, [top, bottom]: [Rgba; 2]) {
        match self.g.under {
            Below::Plain(_) => self.line(r, radius, 1.0, white(0.7)),
            _ => self.edge(r, radius, 1.0, top, bottom),
        }
    }

    /// Draws `content` inside `shape`, at `opacity`.
    fn within(&self, shape: Rect, radius: f32, opacity: f32, content: impl FnOnce()) {
        self.push(shape, radius, opacity);
        content();
        self.pop();
    }

    /// A pane of glass on the window's ground.
    fn glass(&self, r: Rect) {
        self.shadow(r);
        self.gradient(r, glass::RADIUS, glass::PANE[0], glass::PANE[1]);
        self.rim(r, glass::RADIUS, glass::RIM);
    }

    /// What a control is made of: glass on glass, brighter under the pointer, pushed in when
    /// pressed. `accent`: the one thing to do here.
    fn plate(&self, r: Rect, action: Action, accent: bool) {
        let lit = self.lit(action);
        let down = self.m.pressed == Some(action) && self.m.hovered == Some(action);
        let strength = if down { 0.6 } else { 1.0 + 0.7 * lit };
        if accent {
            let c = light(self.m.accent);
            let at = |k: f32| [c[0] * k, c[1] * k, c[2] * k, 1.0];
            let k = if down { 0.82 } else { 0.92 + 0.08 * lit };
            self.gradient(r, glass::ROW_RADIUS, at(k), at(k * 0.9));
            self.rim(r, glass::ROW_RADIUS, [white(0.55), white(0.1)]);
        } else {
            self.gradient(r, glass::ROW_RADIUS, white(0.1 * strength), white(0.06 * strength));
            self.rim(r, glass::ROW_RADIUS, glass::SMALL_RIM);
        }
        self.focus_ring(action, r, glass::ROW_RADIUS);
    }

    fn button(&self, r: Rect, text: &str, action: Action, accent: bool, out: &mut Out) {
        self.plate(r, action, accent);
        self.label(text, Font::Middle, r, if accent { [0.0, 0.0, 0.0, 0.92] } else { kit::TEXT });
        out.hit(action, r);
    }

    fn button_width(&self, text: &str) -> f32 {
        self.width(text, Font::Body).ceil() + 2.0 * layout::BUTTON_PAD
    }

    fn focus_ring(&self, action: Action, r: Rect, radius: f32) {
        if self.m.keyboard && self.m.focused == Some(action) {
            self.line(r, radius, 2.0, white(0.9));
        }
    }

    fn window(&self, hits: &mut Vec<Hit>) -> f32 {
        let all = Rect::new(0.0, 0.0, self.g.w, self.g.h);
        match self.g.under {
            Below::Backdrop => self.fill(all, 0.0, glass::GROUND),
            Below::Picture(base) => {
                self.fill(all, 0.0, base);
                let fade = self.go(Key::Wallpaper, 1.0);
                self.wall(Wall::Blurred, all, 0.0, all, fade);
                self.fill(all, 0.0, [glass::GROUND[0], glass::GROUND[1], glass::GROUND[2], 0.78]);
            }
            Below::Plain(base) => self.fill(all, 0.0, base),
        }
        let scroll = match self.m.page {
            Page::Welcome(step) => {
                self.welcome(step, hits);
                0.0
            }
            _ => {
                let f = layout::frame(self.g.w, self.g.h, self.go(Key::Pane, self.wanted()));
                let title = tr(self.m.fr, "Settings", "Paramètres");
                self.label(title, Font::Small, Rect::new(f.nav.x + 14.0, 0.0, 160.0, layout::TITLE_H), kit::TEXT_SECOND);
                self.pages(f.nav, hits);
                self.stage(f.stage);
                hits.push(Hit { action: Action::Stage, rect: f.stage, clip: f.stage });
                self.pane(f.pane, hits)
            }
        };
        self.chrome(hits);
        scroll
    }

    fn chrome(&self, hits: &mut Vec<Hit>) {
        let maximize = if self.m.zoomed { "\u{E923}" } else { "\u{E922}" };
        let buttons = [(Chrome::Minimize, "\u{E921}"), (Chrome::Maximize, maximize), (Chrome::Close, "\u{E8BB}")];
        for ((button, glyph), r) in buttons.into_iter().zip(layout::chrome(self.g.w)) {
            let action = Action::Chrome(button);
            let lit = self.lit(action);
            let color = if button == Chrome::Close { [0.77, 0.17, 0.11, lit] } else { white(0.11 * lit) };
            self.fill(Rect::new(r.x + 3.0, r.y + 5.0, r.w - 6.0, r.h - 10.0), 8.0, color);
            self.label(glyph, Font::Chrome, r, white(0.75 + 0.25 * lit));
            hits.push(Hit { action, rect: r, clip: r });
        }
    }

    fn pages(&self, nav: Rect, hits: &mut Vec<Hit>) {
        let n = Page::ALL.len();
        let mut out = Out { hits, clip: nav };
        if let Some(i) = Page::ALL.iter().position(|&p| p == self.m.page) {
            // One piece of glass that slides from page to page.
            let r = layout::nav_item(nav, i, n);
            let r = Rect { y: self.go(Key::Page, r.y - nav.y) + nav.y, ..r };
            self.gradient(r, glass::ROW_RADIUS, white(0.15), white(0.08));
            self.rim(r, glass::ROW_RADIUS, glass::RIM);
        }
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let r = layout::nav_item(nav, i, n);
            let action = Action::Page(i as u8);
            let selected = page == self.m.page;
            let lit = self.lit(action);
            if !selected {
                self.fill(r, glass::ROW_RADIUS, white(0.06 * lit));
            }
            let cover = self.go(Key::Covered(i as u8), self.m.cover(page));
            let ink = self.ink(action, cover::IN_LIST, cover, |a| a == action);
            let color = faded(if selected { kit::TEXT } else { white(0.72 + 0.28 * lit) }, ink);
            let icon = Rect::new(r.x + 12.0, r.y + 10.0, 20.0, 20.0);
            match page {
                Page::Surface(part) => self.label(part_glyph(part), Font::Glyph, icon, color),
                _ => {
                    self.image(Image::Logo, icon);
                    if matches!(self.m.update, Update::Available { .. }) {
                        self.fill(Rect::new(r.right() - 20.0, r.y + 16.0, 8.0, 8.0), 4.0, light(self.m.accent));
                    }
                }
            }
            self.label(page.label(self.m.fr), Font::Body, Rect::new(r.x + 44.0, r.y, r.w - 52.0, r.h), color);
            self.focus_ring(action, r, glass::ROW_RADIUS);
            out.hit(action, r);
        }
    }

    /// How tall the page is, always with the slider's room: a material picked there must not move
    /// the tiles under the pointer.
    fn wanted(&self) -> f32 {
        let pane = layout::frame(self.g.w, 0.0, 0.0).pane;
        layout::page(pane.w, &self.content(Some(1.0))).height
    }

    /// The five materials, each drawn on the user's own wallpaper. `of`: how each looks on the
    /// surface shown, `picked`: the chosen one.
    fn materials(&self, tiles: &[Rect], part: Part, picked: Option<Material>, action: impl Fn(Material) -> Action, out: &mut Out) {
        if let Some(i) = picked.and_then(|p| Material::ALL.iter().position(|&m| m == p)) {
            // One light that slides to the material chosen.
            let r = Rect { x: self.go(Key::Tile, tiles[i].x - tiles[0].x) + tiles[0].x, ..tiles[i] };
            let c = light(self.m.accent);
            self.gradient(r, glass::TILE_RADIUS, faded(c, 0.42), faded(c, 0.2));
            self.rim(r, glass::TILE_RADIUS, [faded(c, 0.95), faded(c, 0.4)]);
        }
        let opacity = self.m.doc.get(part).opacity.min(20);
        for (material, &tile) in Material::ALL.into_iter().zip(tiles) {
            let action = action(material);
            let selected = picked == Some(material);
            let lit = self.lit(action);
            if !selected {
                self.fill(tile, glass::TILE_RADIUS, white(0.08 * lit));
            }
            let pad = layout::TILE_PAD;
            let sample = Rect::new(tile.x + pad, tile.y + pad, tile.w - 2.0 * pad, tile.h - pad - layout::TILE_NAME);
            // Three times the sample's size, so that a blur shows for what it is.
            let around = Rect::new(sample.x - sample.w, sample.y - 1.6 * sample.h, 3.0 * sample.w, 3.0 * sample.h);
            self.within(sample, 8.0, 1.0, || {
                self.desktop(around);
                let sheet = Rect::new(sample.x + 0.2 * sample.w, sample.y + 16.0 - 3.0 * lit, sample.w, sample.h);
                // A strong tint hides the material: the miniature shows it, the sample keeps to a light one.
                let coat = crate::coat::coat(part, render::style::Style { material, opacity }, self.solid(), self.m.light);
                self.coat(sheet, 8.0, coat, around);
                self.edge(sheet, 8.0, 1.0, coat.ink(white(0.3)), coat.ink(white(0.08)));
                self.fill(Rect::new(sheet.x + 12.0, sheet.y + 14.0, 0.36 * sample.w, 5.0), 2.5, coat.ink(white(0.8)));
                self.fill(Rect::new(sheet.x + 12.0, sheet.y + 26.0, 0.52 * sample.w, 5.0), 2.5, coat.ink(white(0.36)));
            });
            let name = Rect::new(tile.x, tile.bottom() - layout::TILE_NAME, tile.w, layout::TILE_NAME);
            self.label(material_label(material, self.m.fr), Font::Middle, name, if selected { kit::TEXT } else { white(0.72 + 0.28 * lit) });
            self.focus_ring(action, tile, glass::TILE_RADIUS);
            out.hit(action, tile);
        }
    }
}

/// Where the controls are, for the mouse and the keyboard.
struct Out<'a> {
    hits: &'a mut Vec<Hit>,
    clip: Rect,
}

impl Out<'_> {
    fn hit(&mut self, action: Action, rect: Rect) {
        self.hits.push(Hit { action, rect, clip: self.clip });
    }
}
