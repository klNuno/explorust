//! The pane under the miniature: a surface's material and tint, the taskbar's options, and what
//! concerns explorust itself. Text on the left, one control on the right, nothing that does
//! nothing.

use super::*;
use crate::layout::{Content, Control, Row, Want};
use crate::options::{self, Item, Kind, LANGUAGE, TASKBAR};

/// From the end of the slider's track to the middle of its knob at 0 and at 100.
pub const KNOB: f32 = 9.0;
/// The slider's label, and the number after it.
const TINT_LABEL: f32 = 150.0;
const TINT_VALUE: f32 = 56.0;

struct Ask {
    action: Action,
    label: &'static str,
    hint: &'static str,
    button: &'static str,
}

fn asks(m: &Model) -> [Ask; 4] {
    let fr = m.fr;
    let (reset, reset_text) = m.button(Action::RestoreAll, tr(fr, "Reset", "Rétablir"));
    [
        Ask {
            action: Action::Fallback,
            label: tr(fr, "Go back to Windows Explorer", "Revenir à l’Explorateur Windows"),
            hint: tr(fr, "Until you next sign in. Also Ctrl+Alt+Shift+F12.", "Jusqu’à la prochaine session. Aussi Ctrl+Alt+Maj+F12."),
            button: tr(fr, "Go back", "Revenir"),
        },
        Ask {
            action: Action::Welcome,
            label: tr(fr, "Welcome", "Bienvenue"),
            hint: tr(fr, "The look, the way out and where to find explorust.", "L’apparence, la porte de sortie et où trouver explorust."),
            button: tr(fr, "Show again", "Revoir"),
        },
        Ask {
            action: reset,
            label: tr(fr, "Reset every appearance", "Rétablir toutes les apparences"),
            hint: tr(fr, "Each surface gets its original material back.", "Chaque surface reprend son matériau d’origine."),
            button: reset_text,
        },
        Ask {
            action: Action::Uninstall,
            label: tr(fr, "Uninstall explorust", "Désinstaller explorust"),
            hint: tr(fr, "Windows Explorer takes over again.", "L’Explorateur Windows reprend sa place."),
            button: tr(fr, "Uninstall", "Désinstaller"),
        },
    ]
}

/// What the slider does for a material: an extra tint over Windows' own Acrylic or Mica (0 leaves
/// the material untouched), the tint over what is behind for Transparent. File Explorer keeps
/// Windows' opaque panes, so its tint covers the bars above them only.
fn tint_label(part: Part, material: Material, fr: bool) -> &'static str {
    match (part, material) {
        (Part::Files, _) => tr(fr, "Toolbar tint", "Teinte des barres"),
        (_, Material::Transparent) => tr(fr, "Tint", "Teinte"),
        _ => tr(fr, "Extra tint", "Teinte ajoutée"),
    }
}

/// The rows of the Taskbar page that are shown now.
fn shown(m: &Model) -> impl Iterator<Item = u8> + '_ {
    (0..TASKBAR.len() as u8).filter(|&id| options::shown(id, &m.values))
}

impl Pen<'_> {
    /// What the page asks the layout for; `tint`: the slider's share of its room, its final one by
    /// default.
    pub(super) fn content(&self, tint: Option<f32>) -> Content {
        let m = self.m;
        match m.page {
            Page::Surface(part) => {
                let takes_tint = m.doc.get(part).material.can_tint();
                let rows = if part == Part::Taskbar { shown(m).filter_map(|id| self.want(id)).collect() } else { Vec::new() };
                Content { material: Some(tint.unwrap_or(f32::from(takes_tint))), rows, ..Default::default() }
            }
            Page::Explorust => Content {
                version: true,
                rows: self
                    .want(LANGUAGE)
                    .into_iter()
                    .chain(asks(m).iter().map(|a| Want {
                        label: self.width(a.label, Font::Body),
                        hint: true,
                        control: Control::Button(self.width(a.button, Font::Body)),
                    }))
                    .collect(),
                ..Default::default()
            },
            Page::Welcome(_) => Content::default(),
        }
    }

    fn want(&self, id: u8) -> Option<Want> {
        let (item, fr) = (options::item(id)?, self.m.fr);
        let width = |text| self.width(text, Font::Body);
        let control = match item.kind {
            Kind::Toggle => Control::Switch,
            Kind::Choices(list) => Control::Segments(list.iter().map(|c| width(tr(fr, c.1, c.2))).collect()),
        };
        Some(Want { label: width(tr(fr, item.en, item.fr)), hint: false, control })
    }

    /// Returns how far it is scrolled in this frame.
    pub(super) fn pane(&self, pane: Rect, hits: &mut Vec<Hit>) -> f32 {
        let m = self.m;
        self.glass(pane);
        let takes_tint = matches!(m.page, Page::Surface(part) if m.doc.get(part).material.can_tint());
        let tint = self.go(Key::Tint, f32::from(takes_tint));
        let page = layout::page(pane.w, &self.content(Some(tint)));
        let scroll = self.go(Key::Scroll, m.scroll);
        let cover = self.go(Key::Cover, m.cover(m.page));
        let (dx, dy) = (pane.x, pane.y - scroll);
        // One DIP in: the light on the edge stays over what scrolls under it.
        self.within(pane.inset(1.0), glass::RADIUS - 1.0, 1.0, || {
            let mut out = Out { hits, clip: pane };
            match m.page {
                Page::Surface(part) => {
                    self.header(part, page.header.shifted(dx, dy), cover, &mut out);
                    let tiles: Vec<Rect> = page.tiles.iter().map(|t| t.shifted(dx, dy)).collect();
                    let style = m.doc.get(part);
                    let row = tiles.iter().fold(tiles[0], |all, t| Rect { w: t.right() - all.x, h: t.bottom() - all.y, ..all });
                    let item = Action::Material(part, style.material);
                    self.covered(item, row, cover, |a| matches!(a, Action::Material(..)), || {
                        self.materials(&tiles, part, Some(style.material), |material| Action::Material(part, material), &mut out);
                    });
                    if tint > 0.01 {
                        let (item, r) = (Action::Opacity(part), page.tint.shifted(dx, dy));
                        self.covered(item, r, cover, |a| a == item, || self.tint(part, r, tint, &mut out));
                    }
                    if part == Part::Taskbar {
                        for (id, row) in shown(m).zip(&page.rows) {
                            let row = moved(row, dx, dy);
                            let holds = |a| matches!(a, Action::Switch(i) | Action::Pick(i, _) if i == id);
                            self.covered(Action::Switch(id), row.rect, cover, holds, || self.option(id, &row, &mut out));
                        }
                    }
                }
                _ => {
                    self.version(page.header.shifted(dx, dy), &mut out);
                    let mut rows = page.rows.iter();
                    if let Some(row) = rows.next() {
                        self.option(LANGUAGE, &moved(row, dx, dy), &mut out);
                    }
                    for (ask, row) in asks(m).iter().zip(rows) {
                        let row = moved(row, dx, dy);
                        self.label(ask.label, Font::Body, row.label, kit::TEXT);
                        self.label(ask.hint, Font::Small, row.hint, kit::TEXT_SECOND);
                        self.button(row.control, ask.button, ask.action, false, &mut out);
                    }
                }
            }
        });
        if let Some(thumb) = layout::thumb(pane, page.height, scroll) {
            self.fill(thumb, 1.5, white(0.28));
        }
        if m.error {
            let text = tr(m.fr, "This change could not be saved.", "Ce changement n’a pas pu être enregistré.");
            let w = self.width(text, Font::Body) + 36.0;
            let r = Rect::new(pane.x + (pane.w - w) / 2.0, pane.bottom() - 52.0, w, 40.0);
            self.fill(r, glass::ROW_RADIUS, kit::FLOATING);
            self.rim(r, glass::ROW_RADIUS, glass::RIM);
            self.label(text, Font::Middle, r, [1.0, 0.72, 0.7, 1.0]);
        }
        scroll
    }

    /// Draws `item`, a control inside `r`, with the ink Smooth leaves it.
    fn covered(&self, item: Action, r: Rect, cover: f32, holds: impl Fn(Action) -> bool, draw: impl FnOnce()) {
        let ink = if cover::still_acts(item) { 1.0 } else { self.ink(item, cover::ON_PAGE, cover, holds) };
        if ink < 1.0 {
            // Room for the light on its edge.
            self.within(r.inset(-2.0), glass::TILE_RADIUS + 2.0, ink, draw);
        } else {
            draw();
        }
    }

    /// The version installed, what is known of a newer one, and the one button that gets it.
    fn version(&self, r: Rect, out: &mut Out) {
        let fr = self.m.fr;
        let newer = |v: &str| format!("{} {v}", tr(fr, "Update to", "Passer à la"));
        let (text, button) = match &self.m.update {
            Update::Checking => (tr(fr, "Looking for a newer version", "Recherche d’une nouvelle version").to_string(), None),
            Update::Current(_) => (tr(fr, "This is the latest version.", "C’est la dernière version.").into(), None),
            Update::Available { version, size } => {
                let size = crate::update::size(*size, fr);
                (format!("{version} {}, {size}.", tr(fr, "is available", "est disponible")), Some((newer(version), Action::Update)))
            }
            Update::Working { version, step, done } => {
                use crate::update::Step::*;
                let what = match step {
                    Downloading => tr(fr, "Downloading", "Téléchargement de la"),
                    Verifying => tr(fr, "Checking", "Vérification de la"),
                    Installing => tr(fr, "Installing", "Installation de la"),
                };
                let bar = Rect::new(r.x, r.y + 66.0, r.w, 4.0);
                let done = self.go(Key::Progress, bar.w * done);
                self.fill(bar, 2.0, white(0.14));
                self.fill(Rect { w: done.clamp(4.0, bar.w), ..bar }, 2.0, light(self.m.accent));
                (format!("{what} {version}"), None)
            }
            Update::Updated(version) => (format!("{} {version}.", tr(fr, "Updated to", "Mis à jour en")), None),
            Update::Cancelled(version) => (tr(fr, "Nothing was installed.", "Rien n’a été installé.").into(), Some((newer(version), Action::Update))),
            // Looked for again first: the release may have changed, or be in place after all.
            Update::Failed(Some(why)) => {
                self.label(why, Font::Small, Rect::new(r.x, r.y + 60.0, r.w, 18.0), kit::TEXT_SECOND);
                (
                    tr(fr, "The update did not finish.", "La mise à jour n’a pas abouti.").into(),
                    Some((tr(fr, "Try again", "Réessayer").to_string(), Action::Check)),
                )
            }
            Update::Refused => (
                tr(fr, "GitHub did not give the latest version. Try again later.", "GitHub n’a pas donné la dernière version. Réessayez plus tard.").into(),
                Some((tr(fr, "Try again", "Réessayer").to_string(), Action::Check)),
            ),
            Update::Failed(None) => (
                tr(fr, "The latest version could not be read. Is the network on?", "La dernière version n’a pas pu être lue. Le réseau est-il actif ?").into(),
                Some((tr(fr, "Try again", "Réessayer").to_string(), Action::Check)),
            ),
        };
        let mut right = r.right();
        if let Some((text, action)) = button {
            let w = self.button_width(&text);
            self.button(Rect::new(right - w, r.y + 26.0, w, layout::BUTTON_H), &text, action, action == Action::Update, out);
            right -= w + 16.0;
        }
        let line = |y: f32, h: f32| Rect::new(r.x, r.y + y, right - r.x, h);
        // The program that ran the update stays the old one until its window closes.
        let own = if let Update::Updated(version) | Update::Current(version) = &self.m.update { version } else { env!("CARGO_PKG_VERSION") };
        self.label(&format!("explorust {own}"), Font::Title, line(12.0, 30.0), kit::TEXT);
        self.label(&text, Font::Small, line(42.0, 20.0), kit::TEXT_SECOND);
    }

    /// The surface's name, what can be done with its whole look, and whether Smooth has its place.
    fn header(&self, part: Part, r: Rect, cover: f32, out: &mut Out) {
        let m = self.m;
        let mut right = r.right();
        let style = m.doc.get(part);
        let differs = surfaces().any(|p| m.doc.get(p) != style);
        for (show, text, action) in [
            (differs, tr(m.fr, "Apply everywhere", "Appliquer partout"), Action::Everywhere(part)),
            (style != part.defaults(), tr(m.fr, "Reset", "Rétablir"), Action::Reset(part)),
        ] {
            let (action, text) = m.button(action, text);
            if show || action == Action::Undo {
                let w = self.button_width(text);
                let at = Rect::new(right - w, r.y + (r.h - layout::BUTTON_H) / 2.0, w, layout::BUTTON_H);
                self.covered(action, at, cover, |a| a == action, || self.button(at, text, action, false, out));
                right -= w + 8.0;
            }
        }
        // The name makes room for the line under it.
        self.label(part_label(part, m.fr), Font::Title, Rect::new(r.x, r.y - 9.0 * cover, right - r.x, r.h), kit::TEXT);
        if cover > 0.01 {
            let line = tr(m.fr, "Smooth takes this place while it runs", "Smooth prend cette place tant qu’il tourne");
            self.label(line, Font::Small, Rect::new(r.x, r.y + 33.0, right - r.x, 18.0), faded(kit::TEXT_SECOND, cover));
        }
    }

    fn tint(&self, part: Part, r: Rect, visible: f32, out: &mut Out) {
        let m = self.m;
        let style = m.doc.get(part);
        let action = Action::Opacity(part);
        let x = r.x + layout::ROW_PAD;
        let mid = r.y + r.h / 2.0;
        self.label(tint_label(part, style.material, m.fr), Font::Body, Rect::new(x, r.y, TINT_LABEL, r.h), faded(kit::TEXT, visible));
        let right = r.right() - layout::ROW_PAD;
        self.label(&format!("{} %", style.opacity), Font::Trailing, Rect::new(right - TINT_VALUE, r.y, TINT_VALUE, r.h), faded(kit::TEXT_SECOND, visible));
        let track = Rect::new(x + TINT_LABEL, mid - 2.0, (right - TINT_VALUE - 8.0 - x - TINT_LABEL).max(40.0), 4.0);
        let knob = track.x + KNOB + (track.w - 2.0 * KNOB) * f32::from(style.opacity) / 100.0;
        self.fill(track, 2.0, faded(white(0.24), visible));
        self.fill(Rect { w: knob - track.x, ..track }, 2.0, faded(light(m.accent), visible));
        let disc = |radius: f32| Rect::new(knob - radius, mid - radius, 2.0 * radius, 2.0 * radius);
        self.fill(disc(KNOB), KNOB, faded([0.27, 0.27, 0.28, 1.0], visible));
        self.edge(disc(KNOB), KNOB, 1.0, faded(white(0.35), visible), faded(white(0.05), visible));
        let dot = 5.0 + 1.5 * self.lit(action);
        self.fill(disc(dot), dot, faded(light(m.accent), visible));
        let hit = Rect::new(track.x, r.y, track.w, r.h);
        self.focus_ring(action, disc(KNOB + 4.0), KNOB + 4.0);
        if visible > 0.5 {
            out.hit(action, hit);
        }
    }

    fn option(&self, id: u8, row: &Row, out: &mut Out) {
        let Some(Item { en, fr, kind, .. }) = options::item(id) else { return };
        let action = Action::Switch(id);
        self.fill(row.rect, glass::ROW_RADIUS, white(0.055 * self.lit(action)));
        self.label(tr(self.m.fr, en, fr), Font::Body, row.label, kit::TEXT);
        match kind {
            Kind::Toggle => {
                self.switch(id, row.control);
                self.focus_ring(action, row.rect, glass::ROW_RADIUS);
                out.hit(action, row.rect);
            }
            Kind::Choices(list) => self.segments(id, list, row, out),
        }
    }

    fn switch(&self, id: u8, r: Rect) {
        let m = self.m;
        let t = self.go(Key::Switch(id), f32::from(options::on(id, &m.values)));
        let radius = r.h / 2.0;
        self.fill(r, radius, white(0.1 * (1.0 - t)));
        self.line(r, radius, 1.0, white(0.42 * (1.0 - t)));
        self.fill(r, radius, faded(light(m.accent), t));
        let action = Action::Switch(id);
        let knob = 6.0 + self.lit(action);
        // Pressed, it stretches towards where it will go.
        let reach = if m.pressed == Some(action) { 3.0 } else { 0.0 };
        let (cx, cy) = (r.x + radius + (r.w - 2.0 * radius - reach) * t, r.y + radius);
        let ink = 0.86 * (1.0 - t);
        self.fill(Rect::new(cx - knob, cy - knob, 2.0 * knob + reach, 2.0 * knob), knob, [ink, ink, ink, 1.0]);
    }

    fn segments(&self, id: u8, list: &[options::Choice], row: &Row, out: &mut Out) {
        let m = self.m;
        self.fill(row.control, glass::ROW_RADIUS, [0.0, 0.0, 0.0, 0.22]);
        self.edge(row.control, glass::ROW_RADIUS, 1.0, white(0.04), white(0.12));
        let picked = options::picked(id, &m.values);
        let lit = row.segments[picked];
        // From the control's own edge: the lit segment does not lag behind a scroll or a resize.
        let x = self.go(Key::Segment(id), lit.x - row.control.x);
        let w = self.go(Key::SegmentWidth(id), lit.w);
        let plate = Rect::new(row.control.x + x, row.control.y, w, row.control.h).inset(3.0);
        self.gradient(plate, glass::ROW_RADIUS - 3.0, white(0.2), white(0.12));
        self.rim(plate, glass::ROW_RADIUS - 3.0, glass::SMALL_RIM);
        for (i, (choice, r)) in list.iter().zip(&row.segments).enumerate() {
            let action = Action::Pick(id, i as u8);
            let bright = if i == picked { 1.0 } else { 0.72 + 0.28 * self.lit(action) };
            self.label(tr(m.fr, choice.1, choice.2), Font::Middle, *r, white(bright));
            self.focus_ring(action, *r, glass::ROW_RADIUS);
            out.hit(action, *r);
        }
    }
}

fn moved(row: &Row, dx: f32, dy: f32) -> Row {
    let by = |r: Rect| r.shifted(dx, dy);
    Row {
        rect: by(row.rect),
        label: by(row.label),
        hint: by(row.hint),
        control: by(row.control),
        segments: row.segments.iter().map(|&s| by(s)).collect(),
    }
}
