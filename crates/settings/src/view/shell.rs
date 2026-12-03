//! The Taskbar and Start pages: Windows 11's Personalization rows over Windows' own values.

use super::*;
use settings::layout;
use settings::options::{self, Item, Kind, Section, Status};

const HEADER: f32 = 36.0;
const ITEM: f32 = 62.0;
const GAP: f32 = 4.0;
const SECTION_GAP: f32 = 22.0;
const PICK: f32 = 34.0;

/// Every option of both pages, Taskbar then Start; `Action::Option(i)` indexes this list.
pub fn all() -> impl Iterator<Item = &'static Item> {
    options::TASKBAR.iter().chain(options::START).flat_map(|s| s.items.iter())
}

pub fn item(i: u8) -> Option<&'static Item> {
    all().nth(i as usize)
}

fn sections(page: Page) -> (&'static [Section], usize) {
    match page {
        Page::Start => (options::START, options::TASKBAR.iter().map(|s| s.items.len()).sum()),
        _ => (options::TASKBAR, 0),
    }
}

/// Height of the scrolling rows of an option page.
pub fn content(page: Page) -> f32 {
    let (list, _) = sections(page);
    list.iter().map(|s| HEADER + s.items.len() as f32 * (ITEM + GAP) + SECTION_GAP).sum()
}

fn value_label(item: &Item, raw: Option<u32>, fr: bool) -> &'static str {
    match item.kind {
        Kind::Toggle => {
            if options::is_on(raw, item.default) {
                tr(fr, "On", "Activé")
            } else {
                tr(fr, "Off", "Désactivé")
            }
        }
        Kind::Choices(list) => {
            let c = list[options::choice_index(list, raw, item.default)];
            if fr { c.2 } else { c.1 }
        }
    }
}

impl Scene {
    pub(super) fn options_page(&self, m: &Model, x: f32, width: f32, h: f32, hits: &mut Vec<Hit>) {
        let intro = if m.page == Page::Start {
            tr(m.fr, "Recent apps and items, folders", "Applications et éléments récents, dossiers")
        } else {
            tr(m.fr, "Taskbar items, behaviors", "Éléments et comportements de la barre des tâches")
        };
        self.text(intro, &self.ui, rect(x, 77.0, width, 30.0), MUTED);
        let (list, first) = sections(m.page);
        let mut anchor = None;
        let mut tip = None;
        unsafe {
            self.surface.ctx.PushAxisAlignedClip(
                &rect(x - 1.0, TOP - 2.0, width + 2.0, (h - TOP - FOOTER + 2.0).max(1.0)),
                D2D1_ANTIALIAS_MODE_ALIASED,
            )
        };
        let mut y = TOP - m.scroll;
        let mut index = first;
        for section in list {
            self.text(tr(m.fr, section.en, section.fr), &self.strong, rect(x, y + 6.0, width, 26.0), TEXT);
            y += HEADER;
            for item in section.items {
                let id = index as u8;
                index += 1;
                let r = rect(x, y, width, ITEM);
                y += ITEM + GAP;
                self.box_(r, 6.0, CARD, Some(BORDER));
                let coming = item.status == Status::Coming;
                let raw = m.values.get(id as usize).copied().flatten();
                let (control_w, list_w) = match item.kind {
                    Kind::Toggle => (130.0, 0.0),
                    Kind::Choices(list) => {
                        let widest = list.iter().map(|c| self.width(if m.fr { c.2 } else { c.1 })).fold(0.0, f32::max);
                        let shown = self.width(value_label(item, raw, m.fr));
                        layout::choice_widths(shown, widest, layout::CHOICE_W.min(width * 0.42), width * 0.55)
                    }
                };
                let control = rect(r.right - 16.0 - control_w, y - GAP - ITEM + 15.0, control_w, 32.0);
                let label_w = control.left - x - 30.0 - if coming { 28.0 } else { 0.0 };
                self.text(
                    tr(m.fr, item.en, item.fr),
                    &self.wrap,
                    rect(x + 18.0, r.top + 10.0, label_w.max(40.0), 44.0),
                    if coming { MUTED } else { TEXT },
                );
                if coming {
                    let info = rect(control.left - 34.0, r.top + 19.0, 24.0, 24.0);
                    self.icon("\u{E946}", info.left + 4.0, info.top + 2.0, ACCENT);
                    let action = Action::Info(id);
                    hits.push(Hit { action, rect: info, scrolls: true });
                    if m.hovered == Some(action) {
                        tip = Some(info);
                    }
                }
                let action = Action::Option(id);
                let dim = |c: Color| if coming { Color { a: c.a * 0.45, ..c } } else { c };
                match item.kind {
                    Kind::Toggle => {
                        let on = options::is_on(raw, item.default);
                        let pill = rect(control.right - 40.0, control.top + 6.0, 40.0, 20.0);
                        self.text(value_label(item, raw, m.fr), &self.ui, rect(control.left, control.top + 6.0, control_w - 52.0, 22.0), dim(TEXT));
                        let hover = m.hovered == Some(action) && !coming;
                        let fill = if on { ACCENT } else if hover { HOVER } else { rgba(0, 0, 0, 0.0) };
                        self.box_(pill, 10.0, dim(fill), Some(if m.focused == Some(action) { ACCENT } else { dim(MUTED) }));
                        let knob = if on { pill.right - 15.0 } else { pill.left + 5.0 };
                        self.box_(rect(knob, pill.top + 5.0, 10.0, 10.0), 5.0, dim(if on { rgba(14, 19, 36, 1.0) } else { MUTED }), None);
                        if !coming {
                            hits.push(Hit { action, rect: rect(pill.left - 8.0, r.top, pill.right - pill.left + 16.0, ITEM), scrolls: true });
                        }
                    }
                    Kind::Choices(_) => {
                        if coming {
                            self.box_(control, 6.0, rgba(255, 255, 255, 0.03), Some(rgba(255, 255, 255, 0.07)));
                        } else {
                            self.control(m, control, action);
                            hits.push(Hit { action, rect: control, scrolls: true });
                        }
                        self.text(value_label(item, raw, m.fr), &self.ui, rect(control.left + 10.0, control.top + 7.0, control_w - layout::CHOICE_PAD, 22.0), dim(TEXT));
                        self.icon("\u{E70D}", control.right - 26.0, control.top + 8.0, dim(MUTED));
                        if m.menu == Some(id) {
                            anchor = Some((control, list_w, id, item, raw));
                        }
                    }
                }
            }
            y += SECTION_GAP;
        }
        unsafe { self.surface.ctx.PopAxisAlignedClip() };
        if let Some((r, w, id, item, raw)) = anchor {
            self.choices(m, r, w, id, item, raw, h, hits);
        }
        if let Some(r) = tip {
            let text = tr(m.fr, "Coming to explorust", "Bientôt dans explorust");
            let w = 190.0;
            let t = rect((r.left - w / 2.0).max(x), r.top - 34.0, w, 28.0);
            self.box_(t, 5.0, rgba(32, 39, 60, 1.0), Some(BORDER));
            self.text(text, &self.small, rect(t.left + 10.0, t.top + 6.0, w - 16.0, 20.0), TEXT);
        }
        let caption = if m.error {
            tr(m.fr, "This setting could not be saved.", "Impossible d’enregistrer ce paramètre.")
        } else {
            tr(
                m.fr,
                "These settings are Windows’ own: Windows Explorer keeps them too.",
                "Ces paramètres sont ceux de Windows : l’explorateur Windows les garde aussi.",
            )
        };
        self.text(caption, &self.small, rect(x, h - 27.0, width, 22.0), if m.error { rgba(255, 166, 160, 1.0) } else { MUTED });
    }

    #[allow(clippy::too_many_arguments)]
    fn choices(&self, m: &Model, anchor: D2D_RECT_F, w: f32, id: u8, item: &Item, raw: Option<u32>, h: f32, hits: &mut Vec<Hit>) {
        let Kind::Choices(list) = item.kind else { return };
        let selected = options::choice_index(list, raw, item.default);
        let height = list.len() as f32 * PICK + 12.0;
        let y = if anchor.bottom + height + FOOTER > h { anchor.top - height - 3.0 } else { anchor.bottom + 3.0 };
        let x = anchor.right - w;
        self.box_(rect(x, y, w, height), 8.0, rgba(32, 39, 60, 1.0), Some(BORDER));
        for (i, c) in list.iter().enumerate() {
            let top = y + 6.0 + PICK * i as f32;
            let action = Action::Pick(id, i as u8);
            let r = rect(x + 5.0, top, w - 10.0, PICK - 1.0);
            if i == selected || m.hovered == Some(action) || m.focused == Some(action) {
                self.box_(
                    r,
                    6.0,
                    if i == selected { rgba(148, 171, 245, 0.18) } else { CONTROL },
                    (m.focused == Some(action)).then_some(ACCENT),
                );
            }
            if i == selected {
                self.box_(rect(x + 6.0, top + 10.0, 3.0, 14.0), 1.5, ACCENT, None);
            }
            self.text(if m.fr { c.2 } else { c.1 }, &self.ui, rect(x + 16.0, top + 7.0, w - layout::LIST_PAD, 22.0), TEXT);
            hits.push(Hit { action, rect: r, scrolls: false });
        }
    }
}
