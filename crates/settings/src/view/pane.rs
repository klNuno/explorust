//! The pane under the miniature: a surface's material and tint, the taskbar's options, and what
//! concerns explorust itself. Text on the left, one control on the right, nothing that does
//! nothing.

use super::*;
use render::style::Style;
use settings::coat::coat;
use settings::layout::{Content, Control, Page as Laid, Row, Want};
use settings::options::{self, Kind, TASKBAR};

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

fn asks(m: &Model) -> [Ask; 3] {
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

impl Scene {
    /// What the page of `m` asks the layout for; `tint`: the slider's share of its room, its
    /// final one by default.
    pub(super) fn content(&self, m: &Model, tint: Option<f32>) -> Content {
        match m.page {
            Page::Surface(part) => {
                let takes_tint = m.doc.get(part).material.can_tint();
                let rows = if part == Part::Taskbar { shown(m).map(|id| self.want(m, id)).collect() } else { Vec::new() };
                Content { material: Some(tint.unwrap_or(f32::from(takes_tint))), rows }
            }
            Page::Explorust => Content {
                material: None,
                rows: asks(m)
                    .iter()
                    .map(|a| Want { label: self.width(a.label), hint: true, control: Control::Button(self.width(a.button)) })
                    .collect(),
            },
        }
    }

    fn want(&self, m: &Model, id: u8) -> Want {
        let item = TASKBAR[id as usize];
        let control = match item.kind {
            Kind::Toggle => Control::Switch,
            Kind::Choices(list) => Control::Segments(list.iter().map(|c| self.width(tr(m.fr, c.1, c.2))).collect()),
        };
        Want { label: self.width(tr(m.fr, item.en, item.fr)), hint: false, control }
    }

    /// Returns how far it is scrolled in this frame.
    pub(super) fn pane(&self, m: &Model, pane: Rect, solid: bool, hits: &mut Vec<Hit>) -> f32 {
        self.fill(pane, kit::PANE_RADIUS, kit::PANE);
        let takes_tint = matches!(m.page, Page::Surface(part) if m.doc.get(part).material.can_tint());
        let tint = self.go(Key::Tint, f32::from(takes_tint));
        let page = layout::page(pane.w, &self.content(m, Some(tint)));
        let scroll = self.go(Key::Scroll, m.scroll);
        let (dx, dy) = (pane.x, pane.y - scroll);
        self.within(pane, kit::PANE_RADIUS, 1.0, || {
            let mut out = Out { hits, clip: pane };
            match m.page {
                Page::Surface(part) => {
                    self.header(m, part, page.header.shifted(dx, dy), &mut out);
                    self.materials(m, part, &page, (dx, dy), solid, &mut out);
                    if tint > 0.01 {
                        self.tint(m, part, page.tint.shifted(dx, dy), tint, &mut out);
                    }
                    if part == Part::Taskbar {
                        for (id, row) in shown(m).zip(&page.rows) {
                            self.option(m, id, &moved(row, dx, dy), &mut out);
                        }
                    }
                }
                Page::Explorust => {
                    let title = concat!("explorust ", env!("CARGO_PKG_VERSION"));
                    self.label(title, &self.title, page.header.shifted(dx, dy), kit::TEXT);
                    for (ask, row) in asks(m).iter().zip(&page.rows) {
                        let row = moved(row, dx, dy);
                        self.label(ask.label, &self.body, row.label, kit::TEXT);
                        self.label(ask.hint, &self.small, row.hint, kit::TEXT_SECOND);
                        self.button(m, row.control, ask.button, ask.action, &mut out);
                    }
                }
            }
        });
        if let Some(thumb) = layout::thumb(pane, page.height, scroll) {
            self.fill(thumb, 1.5, white(0.28));
        }
        if m.error {
            let text = tr(m.fr, "This change could not be saved.", "Ce changement n’a pas pu être enregistré.");
            let w = self.width(text) + 36.0;
            let r = Rect::new(pane.x + (pane.w - w) / 2.0, pane.bottom() - 52.0, w, 40.0);
            self.fill(r, kit::ROW_RADIUS, kit::FLOATING);
            self.edge(r, kit::ROW_RADIUS, 1.0, kit::FLOATING_EDGE);
            self.label(text, &self.middle, r, [1.0, 0.72, 0.7, 1.0]);
        }
        scroll
    }

    /// The surface's name, then what can be done with its whole look.
    fn header(&self, m: &Model, part: Part, r: Rect, out: &mut Out) {
        let mut right = r.right();
        let style = m.doc.get(part);
        let differs = surfaces().any(|p| m.doc.get(p) != style);
        for (show, text, action) in [
            (differs, tr(m.fr, "Apply everywhere", "Appliquer partout"), Action::Everywhere(part)),
            (style != part.defaults(), tr(m.fr, "Reset", "Rétablir"), Action::Reset(part)),
        ] {
            let (action, text) = m.button(action, text);
            if show || action == Action::Undo {
                let w = self.width(text).ceil() + 2.0 * layout::BUTTON_PAD;
                self.button(m, Rect::new(right - w, r.y + (r.h - layout::BUTTON_H) / 2.0, w, layout::BUTTON_H), text, action, out);
                right -= w + 8.0;
            }
        }
        self.label(part_label(part, m.fr), &self.title, Rect::new(r.x, r.y, right - r.x, r.h), kit::TEXT);
    }

    fn button(&self, m: &Model, r: Rect, text: &str, action: Action, out: &mut Out) {
        self.fill(r, kit::ROW_RADIUS, white(if m.hovered == Some(action) { 0.14 } else { 0.075 }));
        self.label(text, &self.middle, r, kit::TEXT);
        self.focus_ring(m, action, r, kit::ROW_RADIUS);
        out.hit(action, r);
    }

    /// The five materials, each drawn on the user's own wallpaper.
    fn materials(&self, m: &Model, part: Part, page: &Laid, (dx, dy): (f32, f32), solid: bool, out: &mut Out) {
        let style = m.doc.get(part);
        for (material, tile) in Material::ALL.into_iter().zip(&page.tiles) {
            let tile = tile.shifted(dx, dy);
            let action = Action::Material(part, material);
            let selected = style.material == material;
            let lit = match (selected, m.hovered == Some(action)) {
                (true, _) => kit::highlight(m.accent),
                (false, true) => kit::CURRENT,
                _ => [0.0; 4],
            };
            self.fill(tile, kit::CARD_RADIUS, lit);
            let sample = Rect::new(tile.x + layout::TILE_PAD, tile.y + layout::TILE_PAD, tile.w - 2.0 * layout::TILE_PAD, tile.h - layout::TILE_PAD - layout::TILE_NAME);
            // Three times the sample's size, so that a blur shows for what it is.
            let around = Rect::new(sample.x - sample.w, sample.y - 1.6 * sample.h, 3.0 * sample.w, 3.0 * sample.h);
            self.within(sample, 6.0, 1.0, || {
                self.desktop(around);
                let sheet = Rect::new(sample.x + 0.2 * sample.w, sample.y + 16.0, sample.w, sample.h);
                // A strong tint hides the material: the miniature shows it, the sample keeps to a light one.
                let coat = coat(part, Style { material, opacity: style.opacity.min(20) }, solid, m.light);
                self.coat(sheet, 7.0, coat, around);
                self.fill(Rect::new(sheet.x + 12.0, sheet.y + 14.0, 0.36 * sample.w, 5.0), 2.5, coat.ink(white(0.8)));
                self.fill(Rect::new(sheet.x + 12.0, sheet.y + 26.0, 0.52 * sample.w, 5.0), 2.5, coat.ink(white(0.36)));
            });
            let name = Rect::new(tile.x, tile.bottom() - layout::TILE_NAME, tile.w, layout::TILE_NAME);
            self.label(material_label(material, m.fr), &self.middle, name, if selected { kit::TEXT } else { kit::TEXT_SECOND });
            self.focus_ring(m, action, tile, kit::CARD_RADIUS);
            out.hit(action, tile);
        }
    }

    fn tint(&self, m: &Model, part: Part, r: Rect, visible: f32, out: &mut Out) {
        let style = m.doc.get(part);
        let action = Action::Opacity(part);
        let x = r.x + layout::ROW_PAD;
        let mid = r.y + r.h / 2.0;
        self.label(tint_label(part, style.material, m.fr), &self.body, Rect::new(x, r.y, TINT_LABEL, r.h), faded(kit::TEXT, visible));
        let right = r.right() - layout::ROW_PAD;
        self.label(&format!("{} %", style.opacity), &self.trailing, Rect::new(right - TINT_VALUE, r.y, TINT_VALUE, r.h), faded(kit::TEXT_SECOND, visible));
        let track = Rect::new(x + TINT_LABEL, mid - 2.0, (right - TINT_VALUE - 8.0 - x - TINT_LABEL).max(40.0), 4.0);
        let knob = track.x + KNOB + (track.w - 2.0 * KNOB) * f32::from(style.opacity) / 100.0;
        self.fill(track, 2.0, faded(white(0.24), visible));
        self.fill(Rect { w: knob - track.x, ..track }, 2.0, faded(light(m.accent), visible));
        let disc = |radius: f32| Rect::new(knob - radius, mid - radius, 2.0 * radius, 2.0 * radius);
        self.fill(disc(KNOB), KNOB, faded([0.27, 0.27, 0.27, 1.0], visible));
        let dot = if m.hovered == Some(action) { 6.5 } else { 5.0 };
        self.fill(disc(dot), dot, faded(light(m.accent), visible));
        let hit = Rect::new(track.x, r.y, track.w, r.h);
        self.focus_ring(m, action, disc(KNOB + 4.0), KNOB + 4.0);
        if visible > 0.5 {
            out.hit(action, hit);
        }
    }

    fn option(&self, m: &Model, id: u8, row: &Row, out: &mut Out) {
        let item = TASKBAR[id as usize];
        self.fill(row.rect, kit::ROW_RADIUS, if m.hovered == Some(Action::Switch(id)) { kit::PANE } else { [0.0; 4] });
        self.label(tr(m.fr, item.en, item.fr), &self.body, row.label, kit::TEXT);
        match item.kind {
            Kind::Toggle => {
                let action = Action::Switch(id);
                self.switch(m, id, row.control);
                self.focus_ring(m, action, row.rect, kit::ROW_RADIUS);
                out.hit(action, row.rect);
            }
            Kind::Choices(list) => self.segments(m, id, list, row, out),
        }
    }

    fn switch(&self, m: &Model, id: u8, r: Rect) {
        let t = self.go(Key::Switch(id), f32::from(options::on(id, &m.values)));
        let radius = r.h / 2.0;
        self.edge(r, radius, 1.0, white(0.58 * (1.0 - t)));
        self.fill(r, radius, faded(light(m.accent), t));
        let knob = if m.hovered == Some(Action::Switch(id)) { 7.0 } else { 6.0 };
        let (cx, cy) = (r.x + radius + (r.w - 2.0 * radius) * t, r.y + radius);
        let ink = 0.82 * (1.0 - t);
        self.fill(Rect::new(cx - knob, cy - knob, 2.0 * knob, 2.0 * knob), knob, [ink, ink, ink, 1.0]);
    }

    fn segments(&self, m: &Model, id: u8, list: &[options::Choice], row: &Row, out: &mut Out) {
        self.fill(row.control, kit::ROW_RADIUS, white(0.075));
        let picked = options::picked(id, &m.values);
        let lit = row.segments[picked];
        // From the control's own edge: the lit segment does not lag behind a scroll or a resize.
        let x = self.go(Key::Segment(id), lit.x - row.control.x);
        let w = self.go(Key::SegmentWidth(id), lit.w);
        self.fill(Rect::new(row.control.x + x, row.control.y, w, row.control.h).inset(3.0), kit::ROW_RADIUS - 3.0, kit::highlight(m.accent));
        for (i, (choice, r)) in list.iter().zip(&row.segments).enumerate() {
            let action = Action::Pick(id, i as u8);
            let bright = i == picked || m.hovered == Some(action);
            self.label(tr(m.fr, choice.1, choice.2), &self.middle, *r, if bright { kit::TEXT } else { kit::TEXT_SECOND });
            self.focus_ring(m, action, *r, kit::ROW_RADIUS);
            out.hit(action, *r);
        }
    }
}

/// Where the pane's controls are, for the mouse and the keyboard.
struct Out<'a> {
    hits: &'a mut Vec<Hit>,
    clip: Rect,
}

impl Out<'_> {
    fn hit(&mut self, action: Action, rect: Rect) {
        self.hits.push(Hit { action, rect, clip: self.clip });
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
