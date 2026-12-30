//! Start's state and its frame: the rail, the pane with the search field, and the page shown in it.

use crate::apps::{App, TaskbarApp};
use crate::edit::Edit;
use crate::layout::{self as L, Hit, RAIL, Rect};
use crate::model::{self, Line};
use crate::strings::Strings;
use crate::{all_apps, avatar, paging};
use paint::{Paint, white};
use render::kit::{self, CARD_RADIUS, CURRENT, FLOATING, FLOATING_EDGE, PANE, PANE_RADIUS, ROW_RADIUS, TEXT, TEXT_FAINT, TEXT_SECOND};
use render::motion::{Glide, Spring};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;
use windows_core::Result;

mod flyout;
mod letters;
mod nav;
mod paint;
mod results;
mod search_field;
pub use flyout::Choice;
pub use results::{Act, FileEntry, Found, GLYPH_UNPIN};

pub(super) const GLYPH_SEARCH: &str = "\u{E721}";
pub const GLYPH_PIN: &str = "\u{E718}";
const GLYPH_ALL_APPS: &str = "\u{E71D}";
const GLYPH_FOLDER: &str = "\u{E8B7}";
const GLYPH_SETTINGS: &str = "\u{E713}";
const GLYPH_POWER: &str = "\u{E7E8}";

/// The timer of a button's name, and how long the pointer rests on a button before it shows.
pub const TIP_TIMER: usize = 1;
const TIP_MS: u32 = 400;
/// How far a page rises as it appears.
const ENTER_RISE: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// The pinned apps.
    Main,
    AllApps,
    /// The letter picker of All apps.
    Letters,
    Search,
}

pub struct AppEntry {
    pub name: String,
    pub aumid: String,
    pub icon: Option<ID2D1Bitmap1>,
    pub installed: Option<i64>,
    pub taskbar: Option<TaskbarApp>,
}

pub struct Start {
    pub hwnd: HWND,
    pub scale: f32,
    pub geometry: L::Geometry,
    paint: Paint,
    accent: (u8, u8, u8),
    pub s: &'static Strings,
    user: String,
    picture: Option<ID2D1Bitmap1>,
    /// The user's own folder, left out of the places shown.
    home_folder: String,
    pub apps: Vec<AppEntry>,
    pub lines: Vec<Line>,
    pub pins: Vec<String>,
    pub view: View,
    /// The page a cleared query goes back to: `Main` or `AllApps`.
    home: View,
    pub page: usize,
    pub query: String,
    pub edit: Edit,
    search_offset: f32,
    pub search_drag: bool,
    pub found: Found,
    /// Count and oldest message time of text keys waiting for a frame.
    pub pending_search_keys: Option<(u32, u32)>,
    /// Search entries of `apps` (same order), their use counts, and the Settings pages.
    pub app_index: Vec<crate::search::Entry>,
    pub app_uses: Vec<u32>,
    pub usage: Vec<(String, u32)>,
    pub settings: Vec<crate::sources::Setting>,
    pub settings_index: Vec<crate::search::Entry>,
    /// What the pointer or the keyboard reached last. The results keep their own selected row
    /// ([`Found::sel`]): with them, only a button takes the focus.
    pub focus: Hit,
    /// `focus` follows the pointer; the keyboard is then still in the search field.
    pub by_pointer: bool,
    /// The pointer over the window, in DIPs, once it moved.
    pub pointer: Option<(f32, f32)>,
    /// Opened, or called back, by Win+S.
    pub by_search: bool,
    glide: Glide,
    scroll: Spring,
    /// Where All apps was scrolled to when the letter picker or the results replaced it.
    list_scroll: f32,
    /// How far the pages have slid, in DIPs.
    page_y: Spring,
    /// Notches of the wheel not yet worth a page: a touchpad sends fractions.
    wheel_rest: f32,
    /// 1 as a page appears, 0 once in place.
    enter: Spring,
    /// The button whose name shows, and the one it shows for or is about to.
    tip: Option<Hit>,
    tip_for: Option<Hit>,
    /// Windows' animations are on.
    pub animate: bool,
    pub shown: bool,
    flyout: Option<flyout::Flyout>,
    pub prev_fg: HWND,
    pub dirty: bool,
    pub loaded: bool,
    app_icon_px: i32,
    pub surface_size: (u32, u32),
}

impl Start {
    pub fn new(hwnd: HWND, scale: f32, geometry: L::Geometry, s: &'static Strings, user: String) -> Result<Self> {
        Ok(Self {
            hwnd,
            scale,
            geometry,
            paint: Paint::new(hwnd)?,
            accent: kit::accent(),
            s,
            user,
            picture: None,
            home_folder: std::env::var("USERPROFILE").unwrap_or_default(),
            apps: Vec::new(),
            lines: Vec::new(),
            pins: Vec::new(),
            view: View::Main,
            home: View::Main,
            page: 0,
            query: String::new(),
            edit: Edit::default(),
            search_offset: 0.0,
            search_drag: false,
            found: Found::default(),
            pending_search_keys: None,
            app_index: Vec::new(),
            app_uses: Vec::new(),
            usage: Vec::new(),
            settings: Vec::new(),
            settings_index: Vec::new(),
            focus: Hit::None,
            by_pointer: false,
            pointer: None,
            by_search: false,
            glide: Glide::default(),
            scroll: Spring::default(),
            list_scroll: 0.0,
            page_y: Spring::default(),
            wheel_rest: 0.0,
            enter: Spring::default(),
            tip: None,
            tip_for: None,
            animate: true,
            shown: false,
            flyout: None,
            prev_fg: HWND::default(),
            dirty: true,
            loaded: false,
            app_icon_px: 0,
            surface_size: (1, 1),
        })
    }

    pub fn bitmap(&self, img: &shelldata::Image) -> Option<ID2D1Bitmap1> {
        self.paint.surface.bitmap(img.width, img.height, &img.to_premultiplied_bgra()).ok()
    }

    pub fn resize_surface(&mut self, width: u32, height: u32) -> Result<()> {
        let size = (width.max(1), height.max(1));
        self.paint.surface.resize(size.0, size.1)?;
        self.surface_size = size;
        Ok(())
    }

    pub fn refresh_accent(&mut self) {
        self.accent = kit::accent();
        self.dirty = true;
    }

    pub fn set_picture(&mut self, picture: Option<&shelldata::Image>) {
        self.picture = picture.and_then(|p| self.bitmap(p));
        self.dirty = true;
    }

    pub fn set_apps(&mut self, apps: Vec<App>, icon_px: i32) {
        let highlighted = self.highlighted_app();
        if self.app_icon_px == icon_px && self.apps.len() == apps.len()
            && self.apps.iter().zip(&apps).all(|(old, new)| {
                old.name == new.name && old.aumid == new.aumid && old.installed == new.installed
                    && old.icon.is_some() == new.icon.is_some() && old.taskbar == new.taskbar
            })
        {
            return;
        }
        self.app_icon_px = icon_px;
        self.apps = apps
            .into_iter()
            .map(|a| AppEntry {
                icon: a.icon.as_ref().and_then(|i| self.bitmap(i)),
                name: a.name,
                aumid: a.aumid,
                installed: a.installed,
                taskbar: a.taskbar,
            })
            .collect();
        let names: Vec<&str> = self.apps.iter().map(|a| a.name.as_str()).collect();
        self.lines = model::all_apps_lines(&names);
        self.app_index = self.apps.iter().map(|a| crate::search::Entry::new(&a.name, &crate::sources::app_keywords(&a.aumid))).collect();
        self.refresh_uses();
        if self.view == View::Search {
            self.refresh_app_results();
        }
        self.keep_in_bounds();
        self.highlight_again(highlighted);
        self.dirty = true;
    }

    /// Indices into `apps` of the pins whose app is installed, in pin order.
    pub fn pinned(&self) -> Vec<usize> {
        self.pins
            .iter()
            .filter_map(|p| self.apps.iter().position(|a| a.aumid.eq_ignore_ascii_case(p)))
            .collect()
    }

    pub fn pages(&self) -> usize {
        paging::pages(self.pinned().len(), self.geometry.per_page())
    }

    /// The app under a card of the current page.
    pub fn tile_app(&self, slot: usize) -> Option<usize> {
        self.pinned().get(self.page * self.geometry.per_page() + slot).copied()
    }

    /// The app of a row of All apps or of the results.
    pub fn row_app(&self, row: usize) -> Option<usize> {
        match self.view {
            View::AllApps => match self.lines.get(row)? {
                Line::App(i) => Some(*i),
                Line::Letter(_) => None,
            },
            View::Search => match self.found.rows.get(row)? {
                crate::search::Row::Item(h) if h.kind == crate::search::Kind::App => Some(h.index),
                _ => None,
            },
            View::Main | View::Letters => None,
        }
    }

    /// The size of a new screen: the page and the highlight follow it before the next frame.
    pub fn resized(&mut self, scale: f32, geometry: L::Geometry) {
        let old = self.geometry.per_page();
        self.scale = scale;
        self.geometry = geometry;
        (self.page, self.focus) = paging::reconcile(self.pinned().len(), old, geometry.per_page(), self.page, self.focus);
        self.page_y.jump(self.page as f32 * geometry.page_step());
        self.keep_in_bounds();
        self.dirty = true;
    }

    /// Back to the pinned apps, as Start opens every time.
    pub fn reset(&mut self) {
        self.clear_query();
        self.view = View::Main;
        self.home = View::Main;
        self.page = 0;
        self.page_y.jump(0.0);
        self.enter.jump(0.0);
        self.list_scroll = 0.0;
        self.wheel_rest = 0.0;
        self.pointer = None;
        self.by_search = false;
        self.glide = Glide::default();
        (self.tip, self.tip_for) = (None, None);
        self.flyout = None;
        self.dirty = true;
    }

    // Drawing.

    pub fn draw(&mut self) -> Result<()> {
        self.aim();
        if !(self.shown && self.animate) {
            self.settle();
        }
        if self.follow_tip() {
            // SAFETY: a timer of our own window, on its thread.
            unsafe { SetTimer(Some(self.hwnd), TIP_TIMER, TIP_MS, None) };
        }
        self.paint.begin(self.scale);
        self.paint.plate(&self.geometry.pane(), PANE_RADIUS, PANE);
        let highlight = self.glide.shown().map(|([x, y, w, h], opacity)| (Rect::new(x, y, w, h), opacity));
        let on_page = highlight.is_some_and(|(b, _)| b.x + b.w / 2.0 > L::RAIL_W);
        if !on_page {
            self.draw_highlight(highlight);
        }
        self.draw_rail();
        self.draw_search();
        let (above, below) = self.hidden();
        let enter = self.enter.value();
        self.paint.offset(ENTER_RISE * enter);
        self.paint.faded(&self.geometry.list(), above, below, 1.0 - enter, || {
            if on_page {
                self.draw_highlight(highlight);
            }
            match self.view {
                View::Main => self.draw_pins(),
                View::AllApps => self.draw_all_apps(),
                View::Letters => self.draw_letters(),
                View::Search => self.draw_results(),
            }
        });
        self.paint.offset(0.0);
        if self.view == View::Main {
            self.draw_page_dots();
        }
        self.draw_tip();
        self.draw_flyout();
        self.paint.surface.end()?;
        self.dirty = false;
        self.pending_search_keys = None;
        Ok(())
    }

    fn draw_highlight(&self, highlight: Option<(Rect, f32)>) {
        let Some((b, opacity)) = highlight else { return };
        // Rounder on a card than on a row, and in between on the way.
        let tall = ((b.h - L::ROW_H) / L::ROW_H).clamp(0.0, 1.0);
        let radius = ROW_RADIUS + (CARD_RADIUS - ROW_RADIUS) * tall;
        self.paint.highlight(&b, radius, kit::highlight(self.accent), opacity);
    }

    fn draw_rail(&self) {
        let shown = match self.view {
            View::Main => Hit::Pinned,
            View::AllApps | View::Letters => Hit::AllApps,
            View::Search => Hit::None,
        };
        for button in RAIL {
            let Some(b) = self.geometry.rail(button) else { continue };
            let lit = self.current() == button;
            if button == shown && !lit {
                self.paint.plate(&b, ROW_RADIUS, CURRENT);
            }
            let (x, y) = (b.x + b.w / 2.0, b.middle());
            let color = if lit || button == shown { TEXT } else { TEXT_SECOND };
            let glyph = match button {
                Hit::Pinned => GLYPH_PIN,
                Hit::AllApps => GLYPH_ALL_APPS,
                Hit::Files => GLYPH_FOLDER,
                Hit::Settings => GLYPH_SETTINGS,
                Hit::User => {
                    self.draw_user(x, y, lit);
                    continue;
                }
                _ => GLYPH_POWER,
            };
            self.paint.on_highlight(lit, || self.paint.glyph(&self.paint.fonts.glyph, glyph, x, y, 20.0, color));
        }
    }

    fn draw_user(&self, x: f32, y: f32, lit: bool) {
        if let Some(picture) = &self.picture {
            self.paint.icon(picture, x, y, L::AVATAR);
            return;
        }
        self.paint.disc(x, y, L::AVATAR / 2.0, white(0.14));
        let initial = avatar::initial(&self.user);
        self.paint.on_highlight(lit, || {
            self.paint.write(&self.paint.fonts.initial, &initial, x - 14.0, x + 14.0, y + 4.5, TEXT);
        });
    }

    fn draw_pins(&self) {
        let pinned = self.pinned();
        if pinned.is_empty() {
            if self.loaded {
                let x = L::CONTENT_X + L::ROW_PAD;
                self.paint.write(&self.paint.fonts.row, self.s.no_pins, x, L::CONTENT_X + L::CONTENT_W, L::CONTENT_Y + 27.0, TEXT_SECOND);
            }
            return;
        }
        let (per_page, step) = (self.geometry.per_page(), self.geometry.page_step());
        let slid = self.page_y.value();
        let current = self.current();
        let first = (slid / step).floor().max(0.0) as usize;
        let last = ((slid / step).ceil().max(0.0) as usize).min(self.pages() - 1);
        for page in first..=last {
            let here = page == self.page;
            for (slot, &app) in pinned.iter().skip(page * per_page).take(per_page).enumerate() {
                let card = self.geometry.card(slot).down(page as f32 * step - slid);
                let near = if here { self.glide.over(card.frame()) } else { 0.0 };
                self.paint.on_highlight(here && current == Hit::Tile(slot), || self.draw_card(&self.apps[app], card, near));
            }
        }
    }

    /// A pinned app; `near` is how much of the highlight is on it.
    fn draw_card(&self, app: &AppEntry, card: Rect, near: f32) {
        if let Some(icon) = &app.icon {
            let size = L::TILE_ICON + (L::TILE_ICON_LIT - L::TILE_ICON) * near;
            self.paint.icon(icon, card.x + card.w / 2.0, card.y + L::TILE_ICON_MID, size);
        }
        self.paint.label(&app.name, card.x + 6.0, card.w - 12.0, card.y + L::TILE_LABEL);
    }

    fn draw_page_dots(&self) {
        let pages = self.pages();
        if pages < 2 {
            return;
        }
        let at = self.page_y.value() / self.geometry.page_step();
        for page in 0..pages {
            let (x, y) = self.geometry.page_dot(page, pages);
            let near = (1.0 - (at - page as f32).abs()).clamp(0.0, 1.0);
            let alpha = TEXT_FAINT[3] + (1.0 - TEXT_FAINT[3]) * near;
            self.paint.dot(x, y, (2.5, 2.5 + 3.0 * near), white(alpha));
        }
    }

    /// An app, a setting or a file on a row: its picture, and its name up to `right`.
    fn draw_row(&self, b: Rect, icon: Option<&ID2D1Bitmap1>, glyph: &str, title: &str, right: f32) {
        let x = b.x + L::ROW_PAD + L::LIST_ICON / 2.0;
        match icon {
            Some(icon) => self.paint.icon(icon, x, b.middle(), L::LIST_ICON),
            None => self.paint.glyph(&self.paint.fonts.glyph, glyph, x, b.middle(), 20.0, TEXT_SECOND),
        }
        self.paint.write(&self.paint.fonts.row, title, x + L::LIST_ICON / 2.0 + L::ROW_TEXT, right, b.middle() + 5.0, TEXT);
    }

    fn draw_all_apps(&self) {
        let list = self.geometry.list();
        let current = self.current();
        for (i, (line, b)) in self.lines.iter().zip(all_apps::boxes(&self.lines)).enumerate() {
            let b = Rect::new(list.x + b.x, list.y + b.y - self.scroll.value(), b.w, b.h);
            if b.bottom() < list.y || b.y > list.bottom() {
                continue;
            }
            match *line {
                Line::Letter(letter) => self.paint.on_highlight(current == Hit::Letter(letter), || {
                    self.paint.write(&self.paint.fonts.letter, &letter.to_string(), b.x, b.right(), b.middle() + 7.0, TEXT_FAINT);
                }),
                Line::App(app) => self.paint.on_highlight(current == Hit::Row(i), || {
                    let app = &self.apps[app];
                    self.draw_row(b, app.icon.as_ref(), "", &app.name, b.right() - L::ROW_PAD);
                }),
            }
        }
    }

    /// Whether the name of row `i` of All apps is cut short.
    pub(super) fn is_cut(&self, i: usize) -> bool {
        const START: f32 = L::ROW_PAD + L::LIST_ICON + L::ROW_TEXT;
        let Some(&Line::App(app)) = self.lines.get(i).filter(|_| self.view == View::AllApps) else { return false };
        self.paint.width(&self.paint.fonts.row, &self.apps[app].name) > all_apps::COL_W - START - L::ROW_PAD
    }

    /// The name of a button or of a row whose own is cut, for its tip.
    fn name_of(&self, button: Hit) -> Option<&str> {
        Some(match button {
            Hit::Pinned => self.s.pinned,
            Hit::AllApps => self.s.all_apps,
            Hit::Files => self.s.files,
            Hit::Settings => self.s.settings,
            Hit::User => self.user.as_str(),
            Hit::Power => self.s.power,
            Hit::Action(i) => self.act_label(*self.actions().get(i)?),
            Hit::Row(i) => match *self.lines.get(i)? {
                Line::App(app) => self.apps[app].name.as_str(),
                Line::Letter(_) => return None,
            },
            _ => return None,
        })
    }

    /// The highlighted item's name: beside the rail, above an action, under a row (above the last
    /// ones).
    fn draw_tip(&self) {
        const H: f32 = 30.0;
        const PAD: f32 = 11.0;
        let Some(button) = self.tip else { return };
        let (Some(name), Some(at)) = (self.name_of(button), self.box_of(button)) else { return };
        let w = self.paint.width(&self.paint.fonts.small, name).ceil() + 2.0 * PAD;
        let b = if matches!(button, Hit::Action(_)) {
            let x = (at.x + (at.w - w) / 2.0).min(self.geometry.pane().right() - 6.0 - w);
            Rect::new(x, at.y - H - 4.0, w, H)
        } else if matches!(button, Hit::Row(_)) {
            let x = (at.x + L::ROW_PAD + L::LIST_ICON + L::ROW_TEXT - PAD).min(self.geometry.pane().right() - 6.0 - w);
            let under = at.bottom() - 4.0;
            let fits = under + H <= self.geometry.list().bottom();
            Rect::new(x, if fits { under } else { at.y + 4.0 - H }, w, H)
        } else {
            Rect::new(at.right() + 8.0, at.middle() - H / 2.0, w, H)
        };
        self.paint.fill(&b, 6.0, FLOATING);
        self.paint.stroke(&b, 6.0, if self.paint.contrast() { TEXT } else { FLOATING_EDGE });
        self.paint.write(&self.paint.fonts.small, name, b.x + PAD, b.right(), b.middle() + 4.0, TEXT);
    }
}
