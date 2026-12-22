//! The miniature desktop: the user's own wallpaper with the taskbar as it is set now, and the
//! surface of the page over it. Everything is drawn at its real size in DIPs, under a scale, so
//! the proportions are those of the shell; a large window shows it life-size.

use super::*;
use settings::coat::{Coat, Under, coat};
use settings::options;

const BAR_H: f32 = 48.0;
const CELL: f32 = 44.0;
/// Apps on the miniature taskbar.
const APPS: usize = 6;
/// The ground while the wallpaper is being read.
const BLANK: Rgba = [0.13, 0.14, 0.17, 1.0];
/// Windows' blue of the Start logo.
const LOGO: Rgba = [0.33, 0.75, 1.0, 1.0];
const BADGE: Rgba = [0.77, 0.17, 0.11, 1.0];

#[derive(Clone, Copy, PartialEq)]
enum App {
    Closed,
    Open,
    Active,
}

/// The taskbar's look in this frame, every value on its way to the option it shows.
struct Bar {
    coat: Coat,
    centred: f32,
    hidden: f32,
    badges: f32,
    flash: f32,
    corner: f32,
    jump: f32,
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Scene {
    /// Fills `r` with what `coat` shows of the wallpaper covering `area`, then its tints.
    pub(super) fn coat(&self, r: Rect, radius: f32, coat: Coat, area: Rect) {
        let fill = self.wall.as_ref().and_then(|w| match coat.under {
            Under::Sharp => None,
            Under::Blurred => Some(&w.blurred),
            Under::Hue => Some(&w.hue),
            Under::Nothing => None,
        });
        match fill {
            Some(fill) => self.wallpaper(fill, r, radius, area, 1.0),
            None if coat.under == Under::Sharp || coat.under == Under::Nothing => {}
            None => self.fill(r, radius, BLANK),
        }
        for tint in coat.tints {
            self.fill(r, radius, tint);
        }
    }

    fn wallpaper(&self, fill: &Fill, r: Rect, radius: f32, area: Rect, opacity: f32) {
        let (k, x, y) = layout::cover(fill.size, area);
        let shape = D2D1_ROUNDED_RECT { rect: d2d(r), radiusX: radius, radiusY: radius };
        // SAFETY: a brush of the surface's own context, between begin and end.
        unsafe {
            fill.brush.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y });
            fill.brush.SetOpacity(opacity);
            self.surface.ctx.FillRoundedRectangle(&shape, &fill.brush);
        }
    }

    /// The bare desktop over `area`.
    pub(super) fn desktop(&self, area: Rect) {
        self.fill(area, 0.0, BLANK);
        if let Some(wall) = &self.wall {
            self.wallpaper(&wall.sharp, area, 0.0, area, 1.0);
        }
    }

    pub(super) fn stage(&self, m: &Model, at: Rect, solid: bool) {
        let on = |id| f32::from(options::on(id, &m.values));
        let part = match m.page {
            Page::Surface(part) => Some(part),
            Page::Explorust => None,
        };
        let taskbar = part == Some(Part::Taskbar);
        // The jump list shows what the row under the pointer changes in it.
        let row = m.focused.filter(|_| m.keyboard).or(m.hovered);
        let jump = matches!(row, Some(Action::Switch(options::RECENT | options::END_TASK)));
        // An auto-hidden taskbar is up under Start, as the real one. Its own page shows it too, but for
        // the row that hides it.
        let shown = match part {
            None | Some(Part::Start) => true,
            Some(Part::Taskbar) => row != Some(Action::Switch(options::HIDE)),
            _ => false,
        };
        let visible = shown || jump || m.hovered == Some(Action::Stage);
        let bar = Bar {
            coat: coat(Part::Taskbar, m.doc.get(Part::Taskbar), solid, m.light),
            centred: self.go(Key::Align, options::picked(options::ALIGN, &m.values) as f32),
            hidden: self.go(Key::Hide, if visible { 0.0 } else { on(options::HIDE) }),
            badges: self.go(Key::Badges, on(options::BADGES)),
            flash: self.go(Key::Flash, if taskbar { on(options::FLASH) } else { 0.0 }),
            corner: self.go(Key::Corner, on(options::CORNER)),
            jump: self.go(Key::JumpList, f32::from(jump)),
        };
        let both = taskbar && options::on(options::DISPLAYS, &m.values);
        let split = self.go(Key::Displays, f32::from(both));
        // The part of a desktop, in its own DIPs, that each display has to hold.
        let (need_w, need_h) = match part {
            Some(Part::Taskbar) if both => (700.0, 460.0),
            Some(Part::Taskbar) => (800.0, 264.0),
            Some(Part::Menus | Part::Notifications) => (880.0, 500.0),
            Some(Part::Switcher) => (1480.0, 540.0),
            Some(Part::Files) => (1240.0, 595.0),
            Some(_) => (1000.0, 595.0),
            None => (1504.0, 625.0),
        };
        let enter = self.go(Key::Surface, 1.0);
        let fade = if self.wall.is_some() { self.go(Key::Wallpaper, 1.0) } else { 0.0 };

        let w = mix(at.w, (at.w - kit::INSET) / 2.0, split);
        let k = (w / self.go(Key::WorldWidth, need_w)).min(at.h / self.go(Key::WorldHeight, need_h)).min(1.0);
        let mode = if both { options::picked(options::EACH_APP, &m.values) } else { 0 };
        let first = Rect { w, ..at };
        self.within(at, kit::PANE_RADIUS, 1.0, || {
            self.screen(first, k, fade, |world| {
                if split > 0.01 {
                    self.window(world, 0, split);
                }
                self.shown_surface(m, part, world, solid, enter, &bar);
                self.jump_list(m, world, &bar, solid);
                self.bar(world, &bar, |app| match app {
                    0 => Some(App::Active),
                    1 if mode < 2 => Some(App::Open),
                    _ => Some(App::Closed),
                });
            });
            if split > 0.01 {
                self.screen(first.shifted(w + kit::INSET, 0.0), k, fade, |world| {
                    self.window(world, 1, split);
                    let bar = Bar { jump: 0.0, ..bar };
                    self.bar(world, &bar, |app| match (app, mode) {
                        (1, _) => Some(App::Active),
                        (0, 0) => Some(App::Open),
                        (_, 0) => Some(App::Closed),
                        _ => None,
                    });
                });
            }
        });
    }

    /// One display in `r`: its wallpaper, then `content` in the display's own DIPs.
    fn screen(&self, r: Rect, k: f32, fade: f32, content: impl FnOnce(Rect)) {
        self.within(r, kit::PANE_RADIUS, 1.0, || {
            self.fill(r, 0.0, BLANK);
            if let Some(wall) = &self.wall {
                self.wallpaper(&wall.sharp, r, 0.0, r, fade);
            }
            self.scaled(r, k, || content(Rect::new(0.0, 0.0, r.w / k, r.h / k)));
        });
    }

    /// Runs `content` with its origin at `r`'s corner and `k` DIPs of the window for one of its own.
    fn scaled(&self, r: Rect, k: f32, content: impl FnOnce()) {
        let ctx = &self.surface.ctx;
        // SAFETY: the context's transform, put back after `content`.
        unsafe {
            ctx.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: r.x, M32: r.y });
            content();
            ctx.SetTransform(&Matrix3x2::identity());
        }
    }

    fn app_icon(&self, i: usize, r: Rect) {
        match self.icons.get(i) {
            Some(icon) => self.picture(icon, r),
            None => self.fill(r, r.w * 0.22, white(0.2)),
        }
    }

    /// The taskbar of a display; `state` says which apps it shows, and how.
    fn bar(&self, world: Rect, b: &Bar, state: impl Fn(usize) -> Option<App>) {
        // Hidden, it leaves the two pixels that bring it back.
        let r = Rect::new(0.0, world.h - BAR_H + (BAR_H - 2.0) * b.hidden, world.w, BAR_H);
        self.coat(r, 0.0, b.coat, world);
        let ink = |c| b.coat.ink(c);
        let apps: Vec<(usize, App)> = (0..self.apps()).filter_map(|i| Some((i, state(i)?))).collect();
        let x = self.first_cell(world, b, apps.len());
        let square = 9.5;
        for (cx, cy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let at = Rect::new(x + CELL / 2.0 - 10.0 + cx * (square + 1.0), r.y + 14.0 + cy * (square + 1.0), square, square);
            self.fill(at, 1.0, LOGO);
        }
        for (slot, &(i, app)) in apps.iter().enumerate() {
            let cell = Rect::new(x + (slot + 1) as f32 * CELL, r.y + 4.0, CELL, 40.0).inset(2.0);
            let flashing = i == 2 && app == App::Closed;
            if app == App::Active {
                self.fill(cell, 4.0, white(if b.coat.dark { 0.1 } else { 0.6 }));
            } else if flashing {
                self.fill(cell, 4.0, [0.95, 0.45, 0.35, 0.5 * b.flash]);
            }
            self.app_icon(i, Rect::new(cell.x + 8.0, r.y + 12.0, 24.0, 24.0));
            let mark = match app {
                App::Active => 16.0,
                App::Open => 6.0,
                App::Closed if flashing => 6.0 * b.flash,
                App::Closed => 0.0,
            };
            if mark > 0.5 {
                let color = if app == App::Active { LOGO } else { ink(white(0.6)) };
                self.fill(Rect::new(cell.x + (cell.w - mark) / 2.0, r.y + 41.0, mark, 3.0), 1.5, color);
            }
            if i == 3 && b.badges > 0.01 {
                let size = 16.0 * b.badges;
                let dot = Rect::new(cell.right() - 10.0 - size / 2.0, r.y + 31.0 - size / 2.0, size, size);
                self.fill(dot, size / 2.0, BADGE);
                if b.badges > 0.9 {
                    self.label("2", &self.middle, dot, kit::TEXT);
                }
            }
        }
        let (time, date) = shelldata::clock::now();
        let right = world.w - 14.0;
        self.label(&time, &self.trailing, Rect::new(right - 90.0, r.y + 5.0, 90.0, 20.0), ink(kit::TEXT));
        self.label(&date, &self.trailing, Rect::new(right - 90.0, r.y + 23.0, 90.0, 20.0), ink(kit::TEXT));
        for (i, glyph) in ["\u{E767}", "\u{E701}"].into_iter().enumerate() {
            self.label(glyph, &self.glyph, Rect::new(right - 126.0 - 26.0 * i as f32, r.y + 14.0, 20.0, 20.0), ink(kit::TEXT));
        }
        self.fill(Rect::new(world.w - 6.0, r.y + 15.0, 1.5, 18.0), 0.5, ink(white(0.6 * b.corner)));
    }

    fn apps(&self) -> usize {
        if self.icons.is_empty() { APPS } else { self.icons.len().min(APPS) }
    }

    /// The left edge of the Start button.
    fn first_cell(&self, world: Rect, b: &Bar, apps: usize) -> f32 {
        let w = (apps + 1) as f32 * CELL;
        mix(6.0, (world.w - w) / 2.0, b.centred)
    }

    /// The right-click menu of the first app, with the lines the taskbar's options add to it.
    fn jump_list(&self, m: &Model, world: Rect, b: &Bar, solid: bool) {
        if b.jump < 0.01 {
            return;
        }
        let files: &[&str] = if m.fr { &["Budget.xlsx", "Vacances.jpg", "Notes.txt"] } else { &["Budget.xlsx", "Holidays.jpg", "Notes.txt"] };
        let mut rows: Vec<(&str, &str)> = Vec::new();
        if options::on(options::RECENT, &m.values) {
            rows.extend(files.iter().map(|&f| ("\u{E8A5}", f)));
        }
        rows.push(("\u{E8BB}", tr(m.fr, "Close window", "Fermer la fenêtre")));
        if options::on(options::END_TASK, &m.values) {
            rows.push(("\u{E733}", tr(m.fr, "End task", "Terminer la tâche")));
        }
        let (w, h) = (250.0, rows.len() as f32 * 36.0 + 12.0);
        let x = self.first_cell(world, b, self.apps()) + 1.5 * CELL - w / 2.0;
        let r = Rect::new(x.max(10.0), world.h - BAR_H - 10.0 - h + 14.0 * (1.0 - b.jump), w, h);
        self.within(r.inset(-2.0), 9.0, b.jump, || {
            self.floating(r, coat(Part::Menus, m.doc.get(Part::Menus), solid, m.light), world);
            for (i, (glyph, text)) in rows.iter().enumerate() {
                let row = Rect::new(r.x + 6.0, r.y + 6.0 + 36.0 * i as f32, w - 12.0, 36.0);
                self.label(glyph, &self.glyph, Rect::new(row.x + 10.0, row.y + 8.0, 20.0, 20.0), kit::TEXT_SECOND);
                self.label(text, &self.body, Rect::new(row.x + 42.0, row.y, row.w - 48.0, row.h), kit::TEXT);
            }
        });
    }

    /// A popup's ground: its material and Windows' thin edge.
    fn floating(&self, r: Rect, coat: Coat, world: Rect) {
        self.coat(r, 8.0, coat, world);
        self.edge(r, 8.0, 1.0, white(0.13));
    }

    fn shown_surface(&self, m: &Model, part: Option<Part>, world: Rect, solid: bool, enter: f32, bar: &Bar) {
        let look = |part| coat(part, m.doc.get(part), solid, m.light);
        let from = world.shifted(0.0, 40.0 * (1.0 - enter));
        self.within(world, 0.0, enter.clamp(0.0, 1.0), || match part {
            Some(Part::Start) => {
                self.start(m, from, world, look(Part::Start), bar.centred);
            }
            Some(Part::Notifications) => self.notifications(m, from, world, look(Part::Notifications), bar.hidden, 0.0),
            Some(Part::Files) => self.files(from, world, look(Part::Files)),
            Some(Part::Menus) => self.menu(m, from, world, look(Part::Menus)),
            Some(Part::Switcher) => self.switcher(m, from, world, look(Part::Switcher)),
            Some(Part::Taskbar | Part::QuickSettings) => {}
            None => {
                let start = self.start(m, from, world, look(Part::Start), bar.centred);
                self.notifications(m, from, world, look(Part::Notifications), bar.hidden, start);
            }
        });
    }

    /// Start, open over the taskbar. Returns its right edge.
    fn start(&self, m: &Model, at: Rect, world: Rect, coat: Coat, centred: f32) -> f32 {
        const W: f32 = 720.0;
        const H: f32 = 442.0;
        let r = Rect::new(mix(12.0, (at.w - W) / 2.0, centred), at.bottom() - BAR_H - 12.0 - H, W, H);
        self.floating(r, coat, world);
        for (i, glyph) in ["\u{E718}", "\u{E71D}"].into_iter().enumerate() {
            let cell = Rect::new(r.x + 10.0, r.y + 14.0 + 48.0 * i as f32, 44.0, 44.0);
            self.fill(cell, 8.0, if i == 0 { kit::CURRENT } else { [0.0; 4] });
            self.label(glyph, &self.glyph, cell, kit::TEXT);
        }
        for (i, glyph) in ["\u{E7E8}", "\u{E77B}", "\u{E713}", "\u{E8B7}"].into_iter().enumerate() {
            self.label(glyph, &self.glyph, Rect::new(r.x + 10.0, r.bottom() - 58.0 - 48.0 * i as f32, 44.0, 44.0), kit::TEXT_SECOND);
        }
        self.fill(Rect::new(r.x + 64.0, r.y + 8.0, W - 72.0, H - 16.0), kit::PANE_RADIUS, kit::PANE);
        self.label("\u{E721}", &self.glyph, Rect::new(r.x + 90.0, r.y + 26.0, 20.0, 20.0), kit::TEXT_SECOND);
        self.label(tr(m.fr, "Search", "Rechercher"), &self.body, Rect::new(r.x + 122.0, r.y + 12.0, 300.0, 48.0), kit::TEXT_FAINT);
        for i in 0..15 {
            let (col, line) = ((i % 5) as f32, (i / 5) as f32);
            let card = Rect::new(r.x + 82.0 + 124.0 * col, r.y + 68.0 + 120.0 * line, 116.0, 112.0);
            if i == 0 {
                self.fill(card, kit::CARD_RADIUS, kit::highlight(m.accent));
            }
            if i < self.icons.len() || self.icons.is_empty() {
                self.app_icon(i, Rect::new(card.x + 34.0, card.y + 19.0, 48.0, 48.0));
                self.fill(Rect::new(card.x + 32.0, card.y + 84.0, 52.0, 6.0), 3.0, white(0.5));
            }
        }
        r.right()
    }

    /// Two notification cards, unless they would cover what ends at `after`. They stand on the bar, or
    /// on the edge of the screen when it is `hidden`.
    fn notifications(&self, m: &Model, at: Rect, world: Rect, coat: Coat, hidden: f32, after: f32) {
        const W: f32 = 364.0;
        const H: f32 = 104.0;
        let x = at.right() - 16.0 - W;
        if x < after + 4.0 {
            return;
        }
        let cards = if m.fr {
            [("Calendrier", "Dentiste", "Demain à 14 h 30"), ("Messages", "Léa", "On se retrouve à 19 h ?")]
        } else {
            [("Calendar", "Dentist", "Tomorrow at 2:30 PM"), ("Messages", "Lea", "See you at 7?")]
        };
        for (i, (app, title, body)) in cards.into_iter().enumerate() {
            let r = Rect::new(x, at.bottom() - BAR_H * (1.0 - hidden) - 14.0 - (H + 8.0) * (i + 1) as f32 + 8.0, W, H);
            self.floating(r, coat, world);
            self.app_icon(i + 3, Rect::new(r.x + 16.0, r.y + 14.0, 16.0, 16.0));
            self.label(app, &self.small, Rect::new(r.x + 40.0, r.y + 12.0, 200.0, 20.0), coat.ink(kit::TEXT_SECOND));
            self.label(title, &self.strong, Rect::new(r.x + 16.0, r.y + 44.0, W - 32.0, 20.0), coat.ink(kit::TEXT));
            self.label(body, &self.body, Rect::new(r.x + 16.0, r.y + 66.0, W - 32.0, 20.0), coat.ink(kit::TEXT_SECOND));
        }
    }

    /// The menu of a right-click on an icon of the desktop.
    fn menu(&self, m: &Model, at: Rect, world: Rect, coat: Coat) {
        const W: f32 = 290.0;
        let rows: [(&str, &str, &str); 6] = [
            ("\u{E8E5}", tr(m.fr, "Open", "Ouvrir"), tr(m.fr, "Enter", "Entrée")),
            ("\u{E8C6}", tr(m.fr, "Cut", "Couper"), "Ctrl+X"),
            ("\u{E8C8}", tr(m.fr, "Copy", "Copier"), "Ctrl+C"),
            ("\u{E8AC}", tr(m.fr, "Rename", "Renommer"), "F2"),
            ("\u{E74D}", tr(m.fr, "Delete", "Supprimer"), tr(m.fr, "Del", "Suppr")),
            ("\u{E946}", tr(m.fr, "Properties", "Propriétés"), tr(m.fr, "Alt+Enter", "Alt+Entrée")),
        ];
        let h = rows.len() as f32 * 36.0 + 12.0;
        let r = Rect::new((at.w - W) / 2.0 + 30.0, at.y + ((at.h - BAR_H - h) / 2.0).max(8.0), W, h);
        let icon = Rect::new(r.x - 92.0, r.y - 2.0, 76.0, 84.0);
        self.fill(icon, 4.0, white(0.16));
        self.app_icon(0, Rect::new(icon.x + 14.0, icon.y + 8.0, 48.0, 48.0));
        self.fill(Rect::new(icon.x + 14.0, icon.y + 66.0, 48.0, 6.0), 3.0, white(0.8));
        self.floating(r, coat, world);
        for (i, (glyph, text, key)) in rows.into_iter().enumerate() {
            let row = Rect::new(r.x + 6.0, r.y + 6.0 + 36.0 * i as f32, W - 12.0, 36.0);
            if i == 0 {
                self.fill(row.inset(1.0), 4.0, white(0.09));
            }
            self.label(glyph, &self.glyph, Rect::new(row.x + 10.0, row.y + 8.0, 20.0, 20.0), kit::TEXT_SECOND);
            self.label(text, &self.body, Rect::new(row.x + 42.0, row.y, row.w - 60.0, row.h), kit::TEXT);
            self.label(key, &self.trailing, Rect::new(row.right() - 130.0, row.y, 120.0, row.h), kit::TEXT_FAINT);
        }
    }

    /// A window of File Explorer: its bars take the material, its panes stay opaque.
    fn files(&self, at: Rect, world: Rect, coat: Coat) {
        const BARS: f32 = 88.0;
        let (w, h) = ((at.w - 220.0).min(1080.0), at.h - BAR_H - 76.0);
        let r = Rect::new((at.w - w) / 2.0, at.y + 38.0, w, h);
        self.within(r, 8.0, 1.0, || {
            self.coat(r, 0.0, coat, world);
            self.fill(Rect::new(r.x, r.y + BARS, w, h - BARS), 0.0, [0.1, 0.1, 0.1, 1.0]);
        });
        self.edge(r, 8.0, 1.0, white(0.16));
        self.fill(Rect::new(r.x + 8.0, r.y + 8.0, 240.0, 34.0), 8.0, white(0.09));
        self.folder(Rect::new(r.x + 20.0, r.y + 17.0, 18.0, 15.0));
        self.label("Documents", &self.body, Rect::new(r.x + 46.0, r.y + 8.0, 160.0, 34.0), kit::TEXT);
        for (i, glyph) in ["\u{E8BB}", "\u{E922}", "\u{E921}"].into_iter().enumerate() {
            self.label(glyph, &self.glyph, Rect::new(r.right() - 40.0 - 44.0 * i as f32, r.y + 12.0, 24.0, 24.0), kit::TEXT_SECOND);
        }
        for (i, glyph) in ["\u{E72B}", "\u{E72A}", "\u{E74A}"].into_iter().enumerate() {
            self.label(glyph, &self.glyph, Rect::new(r.x + 14.0 + 40.0 * i as f32, r.y + 53.0, 24.0, 24.0), kit::TEXT_SECOND);
        }
        self.fill(Rect::new(r.x + 144.0, r.y + 50.0, w - 144.0 - 262.0, 30.0), 5.0, white(0.07));
        self.fill(Rect::new(r.right() - 250.0, r.y + 50.0, 238.0, 30.0), 5.0, white(0.07));
        self.label("Documents", &self.body, Rect::new(r.x + 160.0, r.y + 50.0, 200.0, 30.0), kit::TEXT);
        let (top, end) = (r.y + BARS + 14.0, r.bottom() - 10.0);
        for i in 0..((end - top) / 34.0) as usize {
            let y = top + 34.0 * i as f32;
            self.folder(Rect::new(r.x + 24.0, y + 4.0, 18.0, 15.0));
            self.fill(Rect::new(r.x + 54.0, y + 9.0, [84.0, 60.0, 104.0, 72.0][i % 4], 6.0), 3.0, white(0.42));
        }
        let (left, step) = (r.x + 220.0, 128.0);
        for line in 0..((end - top) / 118.0) as usize {
            for col in 0..((r.right() - left - 20.0) / step) as usize {
                let (x, y) = (left + step * col as f32, top + 118.0 * line as f32);
                self.folder(Rect::new(x + 30.0, y + 8.0, 64.0, 52.0));
                self.fill(Rect::new(x + 26.0, y + 78.0, [72.0, 56.0, 64.0][(line + col) % 3], 6.0), 3.0, white(0.42));
            }
        }
    }

    fn folder(&self, r: Rect) {
        let radius = r.w * 0.08;
        self.fill(Rect::new(r.x, r.y, r.w * 0.46, r.h * 0.5), radius, [0.88, 0.62, 0.2, 1.0]);
        self.fill(Rect::new(r.x, r.y + r.h * 0.16, r.w, r.h * 0.84), radius, [1.0, 0.8, 0.36, 1.0]);
    }

    /// Alt+Tab, its second window picked, as a first Alt+Tab does.
    fn switcher(&self, m: &Model, at: Rect, world: Rect, coat: Coat) {
        const PAD: f32 = 18.0;
        const CARD: (f32, f32) = (256.0, 196.0);
        let n = (((at.w - 100.0) / (CARD.0 + 10.0)) as usize).clamp(2, 5);
        let w = n as f32 * (CARD.0 + 10.0) - 10.0 + 2.0 * PAD;
        let h = CARD.1 + 2.0 * PAD;
        let r = Rect::new((at.w - w) / 2.0, at.y + (at.h - BAR_H - h) / 2.0, w, h);
        self.floating(r, coat, world);
        for i in 0..n {
            let card = Rect::new(r.x + PAD + (CARD.0 + 10.0) * i as f32, r.y + PAD, CARD.0, CARD.1);
            self.app_icon(i, Rect::new(card.x + 10.0, card.y + 8.0, 18.0, 18.0));
            self.fill(Rect::new(card.x + 38.0, card.y + 14.0, [96.0, 130.0, 72.0, 110.0, 88.0][i], 6.0), 3.0, white(0.6));
            self.page_of(i, Rect::new(card.x + 8.0, card.y + 34.0, CARD.0 - 16.0, CARD.1 - 42.0));
            if i == 1 {
                self.edge(card.inset(-4.0), 9.0, 3.0, light(m.accent));
            }
        }
    }

    /// The window of app `i` on a display.
    fn window(&self, world: Rect, i: usize, opacity: f32) {
        let area = Rect { h: world.h - BAR_H, ..world };
        let r = Rect::new(area.w * 0.18, area.h * 0.16, area.w * 0.64, area.h * 0.66);
        self.within(r.inset(-1.0), 9.0, opacity, || {
            self.fill(r, 8.0, [0.15, 0.15, 0.16, 1.0]);
            self.app_icon(i, Rect::new(r.x + 14.0, r.y + 10.0, 18.0, 18.0));
            self.fill(Rect::new(r.x + 42.0, r.y + 16.0, 90.0, 6.0), 3.0, white(0.5));
            self.page_of(i, Rect::new(r.x + 8.0, r.y + 38.0, r.w - 16.0, r.h - 46.0));
            self.edge(r, 8.0, 1.0, white(0.2));
        });
    }

    /// What an open window shows: a text, some code, a picture or a table.
    fn page_of(&self, i: usize, r: Rect) {
        let line = |x: f32, y: f32, w: f32, color: Rgba| {
            if y + 6.0 < r.bottom() {
                self.fill(Rect::new(r.x + x, y, (r.w - x - 14.0) * w, 6.0), 3.0, color);
            }
        };
        match i % 4 {
            0 => {
                self.fill(r, 5.0, [0.95, 0.95, 0.96, 1.0]);
                for (n, w) in [0.45, 0.94, 0.88, 0.96, 0.7, 0.92, 0.9, 0.5].into_iter().enumerate() {
                    line(14.0, r.y + 14.0 + 17.0 * n as f32, w, [0.0, 0.0, 0.0, if n == 0 { 0.55 } else { 0.22 }]);
                }
            }
            1 => {
                self.fill(r, 5.0, [0.08, 0.09, 0.12, 1.0]);
                let colors = [[0.5, 0.75, 1.0, 0.8], [0.62, 0.87, 0.65, 0.8], [0.95, 0.75, 0.5, 0.8], white(0.45)];
                for (n, (indent, w)) in [(0.0, 0.4), (16.0, 0.62), (16.0, 0.5), (32.0, 0.45), (32.0, 0.6), (16.0, 0.24), (0.0, 0.1), (0.0, 0.5)].into_iter().enumerate() {
                    line(14.0 + indent, r.y + 14.0 + 17.0 * n as f32, w, colors[n % 4]);
                }
            }
            2 => {
                self.fill(r, 5.0, BLANK);
                if let Some(wall) = &self.wall {
                    self.wallpaper(&wall.sharp, r, 5.0, r, 1.0);
                }
            }
            _ => {
                self.fill(r, 5.0, [0.12, 0.13, 0.14, 1.0]);
                for (n, h) in [0.35, 0.55, 0.42, 0.7, 0.86, 0.62].into_iter().enumerate() {
                    let (w, tall) = ((r.w - 28.0) / 6.0, (r.h - 28.0) * h);
                    self.fill(Rect::new(r.x + 14.0 + w * n as f32, r.bottom() - 14.0 - tall, w - 8.0, tall), 3.0, [0.36, 0.7, 0.62, 0.9]);
                }
            }
        }
    }
}
