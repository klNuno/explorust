//! Pure control widths of the Settings pages, so a translated value never clips.

/// Design width of an option dropdown (Taskbar and Start pages), and the room its value text
/// does not get: 10 DIPs on the left, the chevron and its gap on the right.
pub const CHOICE_W: f32 = 250.0;
pub const CHOICE_PAD: f32 = 40.0;
/// The material dropdown of the Appearance page: 144 DIPs, the value from 9 DIPs in, the chevron
/// box 24 DIPs from the right edge, a 7 DIP gap before it.
pub const MATERIAL_W: f32 = 144.0;
pub const MATERIAL_CHEVRON: f32 = 24.0;
pub const MATERIAL_PAD: f32 = 40.0;
/// Room an open option list keeps around its values: 16 DIPs on the left, 12 on the right.
pub const LIST_PAD: f32 = 28.0;

/// Width of a dropdown whose widest value measures `widest` DIPs (DirectWrite): the design width
/// `base`, or wider so that value fits beside its padding `pad`, never past `max`.
pub fn dropdown_width(widest: f32, pad: f32, base: f32, max: f32) -> f32 {
    (widest.max(0.0).ceil() + pad).max(base).min(max.max(base))
}

/// Widths of an option dropdown and of its open list: the control fits the value it shows, so a
/// long choice that is not selected does not take the row label's room; the list fits every choice.
pub fn choice_widths(shown: f32, widest: f32, base: f32, max: f32) -> (f32, f32) {
    let control = dropdown_width(shown, CHOICE_PAD, base, max);
    (control, (widest.max(0.0).ceil() + LIST_PAD).max(control).max(200.0))
}

/// An option row of the Taskbar and Start pages: 62 DIPs, the label 18 DIPs in and 10 from the
/// top (two lines in 44 DIPs), the control 32 DIPs tall and 16 DIPs from the right edge.
pub const ROW_H: f32 = 62.0;
pub const CONTROL_H: f32 = 32.0;
pub const TOGGLE_W: f32 = 130.0;
const LABEL_X: f32 = 18.0;
const LABEL_TOP: f32 = 10.0;
const LABEL_BOX: f32 = 44.0;
const RIGHT: f32 = 16.0;
/// Gap between the label and the control, and the room of the info button of a coming option.
const LABEL_GAP: f32 = 30.0;
const INFO_W: f32 = 28.0;
/// The narrowest label kept beside its control; narrower, the control goes under it.
const LABEL_MIN: f32 = 180.0;

/// The control of an option row: a toggle, or a dropdown showing a value `shown` DIPs wide whose
/// widest choice is `widest` DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Toggle,
    Choice { shown: f32, widest: f32 },
}

/// Where an option row puts its label and control, in DIPs from the row's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OptionRow {
    pub height: f32,
    /// The control sits under the label (a long label or value in a narrow window).
    pub stacked: bool,
    /// The label box: from (18, 10), `label_w` wide and `label_h` tall.
    pub label_w: f32,
    pub label_h: f32,
    /// The control box: left, top, width, height.
    pub control: (f32, f32, f32, f32),
    /// Width of the open list of a dropdown.
    pub list_w: f32,
}

/// The row of `row_w` DIPs for `control`. `label_h(w)` and `value_h(w)` are the wrapped heights
/// (DirectWrite) of the label and of the shown value at width `w`. The row grows for a label of
/// more than two lines, and stacks the control under the label when the value or the label
/// would not fit beside each other, so neither clips.
pub fn option_row(row_w: f32, coming: bool, control: Control, label_h: impl Fn(f32) -> f32, value_h: impl Fn(f32) -> f32) -> OptionRow {
    let info = if coming { INFO_W } else { 0.0 };
    let (cw, list_w) = match control {
        Control::Toggle => (TOGGLE_W, 0.0),
        Control::Choice { shown, widest } => choice_widths(shown, widest, CHOICE_W.min(row_w * 0.42), row_w * 0.55),
    };
    let value_fits = match control {
        Control::Toggle => true,
        Control::Choice { shown, .. } => shown.max(0.0).ceil() + CHOICE_PAD <= cw,
    };
    let label_w = row_w - RIGHT - cw - LABEL_GAP - info;
    if value_fits && label_w >= LABEL_MIN {
        // Beside the control: the row grows past two lines, the control stays centered.
        let lh = label_h(label_w).max(LABEL_BOX);
        let height = (LABEL_TOP + lh + 8.0).max(ROW_H);
        return OptionRow {
            height,
            stacked: false,
            label_w,
            label_h: lh,
            control: (row_w - RIGHT - cw, (height - CONTROL_H) / 2.0, cw, CONTROL_H),
            list_w,
        };
    }
    // Stacked: the label takes the row, the control goes under it from the label's left edge.
    let label_w = row_w - LABEL_X - RIGHT - info;
    let lh = label_h(label_w);
    let avail = (row_w - LABEL_X - RIGHT).max(1.0);
    let (cw, ch, list_w) = match control {
        Control::Toggle => (TOGGLE_W.min(avail), CONTROL_H, 0.0),
        Control::Choice { shown, widest } => {
            let cw = (shown.max(0.0).ceil() + CHOICE_PAD).max(CHOICE_W.min(avail)).min(avail);
            let ch = (value_h(cw - CHOICE_PAD) + 10.0).max(CONTROL_H);
            (cw, ch, (widest.max(0.0).ceil() + LIST_PAD).max(cw).max(200.0))
        }
    };
    let top = LABEL_TOP + lh + 8.0;
    OptionRow { height: top + ch + 12.0, stacked: true, label_w, label_h: lh, control: (LABEL_X, top, cw, ch), list_w }
}

/// The header of a section of an option page, the gap under each row, the gap after a section.
pub const SECTION_HEADER: f32 = 36.0;
pub const ROW_GAP: f32 = 4.0;
pub const SECTION_GAP: f32 = 22.0;

/// Height of an option page whose sections hold rows of these heights, as it is drawn.
pub fn page_height<S: IntoIterator<Item = f32>>(sections: impl IntoIterator<Item = S>) -> f32 {
    sections.into_iter().map(|rows| SECTION_HEADER + rows.into_iter().map(|h| h + ROW_GAP).sum::<f32>() + SECTION_GAP).sum()
}

/// `scroll` kept inside a page `content` DIPs tall seen through `view` DIPs.
pub fn clamp_scroll(scroll: f32, content: f32, view: f32) -> f32 {
    scroll.min(content - view).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropdown_grows_to_its_widest_value() {
        // "Quand la barre des tâches est pleine" at Segoe UI Variable Text 14 measures about 232 DIPs.
        let w = dropdown_width(232.0, CHOICE_PAD, CHOICE_W, 360.0);
        assert!(w - CHOICE_PAD >= 232.0, "the value gets {} DIPs", w - CHOICE_PAD);
        // "Choisir le matériau" measures about 125 DIPs.
        let m = dropdown_width(125.0, MATERIAL_PAD, MATERIAL_W, 220.0);
        assert!(m - MATERIAL_PAD >= 125.0, "the material gets {} DIPs", m - MATERIAL_PAD);
        // English values keep the design widths, a huge value stops at the cap.
        assert_eq!(dropdown_width(150.0, CHOICE_PAD, CHOICE_W, 360.0), CHOICE_W);
        assert_eq!(dropdown_width(98.0, MATERIAL_PAD, MATERIAL_W, 220.0), MATERIAL_W);
        assert_eq!(dropdown_width(900.0, CHOICE_PAD, CHOICE_W, 360.0), 360.0);
        // A narrow window caps below the design width: the design width wins.
        assert_eq!(dropdown_width(232.0, CHOICE_PAD, 200.0, 150.0), 200.0);
    }

    #[test]
    fn the_material_value_stops_before_the_chevron() {
        // The value starts 9 DIPs in; it must end 6 DIPs or more before the chevron box.
        assert!(MATERIAL_W - MATERIAL_PAD + 9.0 <= MATERIAL_W - MATERIAL_CHEVRON - 6.0, "the value runs to {} of {}", MATERIAL_W - MATERIAL_PAD + 9.0, MATERIAL_W - MATERIAL_CHEVRON);
    }

    #[test]
    fn a_long_choice_not_shown_leaves_the_label_its_room() {
        // "Toutes les barres des tâches" (about 172 DIPs) shown, a 330 DIP choice in the list.
        let (control, list) = choice_widths(172.0, 330.0, CHOICE_W, 360.0);
        assert_eq!(control, CHOICE_W, "the control grew for a value it does not show");
        assert!(list - LIST_PAD >= 330.0, "the open list gives the long choice {} DIPs", list - LIST_PAD);
        // The shown value still fits.
        let (control, _) = choice_widths(232.0, 232.0, CHOICE_W, 360.0);
        assert!(control - CHOICE_PAD >= 232.0);
    }

    /// Wrapped height of a text `chars` characters long at 14 DIPs (about 6.6 DIPs a character,
    /// 19 DIPs a line), a pessimistic stand-in for DirectWrite.
    fn wrapped(chars: usize) -> impl Fn(f32) -> f32 {
        move |w: f32| (chars as f32 * 6.6 / w.max(1.0)).ceil().max(1.0) * 19.0
    }

    #[test]
    fn the_french_multi_display_row_never_clips_at_the_minimum_width() {
        let title = "Lors de l\u{2019}utilisation de plusieurs \u{e9}crans, afficher mes applications de barre des t\u{e2}ches sur";
        let choices = ["Toutes les barres des t\u{e2}ches", "Barre des t\u{e2}ches principale et barre des t\u{e2}ches o\u{f9} la fen\u{ea}tre est ouverte", "Barre des t\u{e2}ches o\u{f9} la fen\u{ea}tre est ouverte"];
        let widest = choices.iter().map(|c| c.chars().count() as f32 * 6.6).fold(0.0, f32::max);
        // 548 DIPs: the row of the 800 DIP minimum window; 700: a wider one.
        for row_w in [548.0, 700.0] {
            for shown in choices {
                let n = shown.chars().count();
                let r = option_row(row_w, true, Control::Choice { shown: n as f32 * 6.6, widest }, wrapped(title.chars().count()), wrapped(n));
                let (cx, cy, cw, ch) = r.control;
                let label = wrapped(title.chars().count())(r.label_w);
                assert!(label <= r.label_h, "{row_w}: the title needs {label} DIPs in a {} DIP box ({shown})", r.label_h);
                assert!(10.0 + r.label_h <= r.height && (!r.stacked || 10.0 + r.label_h <= cy), "{row_w}: the title runs into the control or out of the row");
                if !r.stacked {
                    assert!(18.0 + r.label_w <= cx, "{row_w}: the title runs under the control");
                }
                let room = cw - CHOICE_PAD;
                assert!(wrapped(n)(room) <= ch - 10.0 && (ch > CONTROL_H || n as f32 * 6.6 <= room), "{row_w}: '{shown}' clips in {room} DIPs");
                assert!(cx >= 18.0 && cx + cw <= row_w - 16.0 && cy + ch <= r.height, "{row_w}: the control leaves the row: {:?} in {}", r.control, r.height);
            }
        }
    }

    #[test]
    fn a_short_row_keeps_windows_layout() {
        let r = option_row(700.0, false, Control::Choice { shown: 80.0, widest: 120.0 }, wrapped(40), wrapped(12));
        assert_eq!((r.height, r.stacked), (ROW_H, false));
        assert_eq!(r.control, (700.0 - 16.0 - CHOICE_W, 15.0, CHOICE_W, CONTROL_H));
        let t = option_row(548.0, false, Control::Toggle, wrapped(70), wrapped(8));
        assert_eq!((t.height, t.stacked, t.control.2), (ROW_H, false, TOGGLE_W));
    }

    #[test]
    fn every_row_fits_at_the_minimum_width_in_both_languages_with_each_value() {
        use crate::options::{self, Kind, Status};
        let toggles = ["On", "Off", "Activ\u{e9}", "D\u{e9}sactiv\u{e9}"];
        for item in options::TASKBAR.iter().chain(options::START).flat_map(|s| s.items.iter()) {
            for fr in [false, true] {
                let title = if fr { item.fr } else { item.en };
                let values: Vec<&str> = match item.kind {
                    Kind::Toggle => toggles.to_vec(),
                    Kind::Choices(list) => list.iter().map(|c| if fr { c.2 } else { c.1 }).collect(),
                };
                let widest = values.iter().map(|v| v.chars().count() as f32 * 6.6).fold(0.0, f32::max);
                for v in &values {
                    let n = v.chars().count();
                    let control = match item.kind {
                        Kind::Toggle => Control::Toggle,
                        Kind::Choices(_) => Control::Choice { shown: n as f32 * 6.6, widest },
                    };
                    let r = option_row(548.0, item.status == Status::Coming, control, wrapped(title.chars().count()), wrapped(n));
                    let (cx, cy, cw, ch) = r.control;
                    assert!(wrapped(title.chars().count())(r.label_w) <= r.label_h, "'{title}' clips");
                    if let Control::Choice { .. } = control {
                        assert!(wrapped(n)(cw - CHOICE_PAD) <= ch - 10.0, "'{v}' clips in '{title}'");
                    }
                    assert!(cx + cw <= 548.0 - 16.0 && cy + ch <= r.height, "'{title}': the control leaves its row");
                }
            }
        }
    }

    #[test]
    fn widening_while_scrolled_to_the_bottom_keeps_the_page_inside_its_new_end() {
        use crate::options::{self, Kind, Status};
        // The French Taskbar page with the longest multi-display value shown: some rows stack in
        // the 548 DIP row of the minimum window and go back inline at 700.
        let rows = |row_w: f32| -> Vec<Vec<f32>> {
            options::TASKBAR.iter().map(|section| section.items.iter().map(|item| {
                let (control, n) = match item.kind {
                    Kind::Toggle => (Control::Toggle, 10),
                    Kind::Choices(list) => {
                        let v = list.iter().map(|c| c.2.chars().count()).max().unwrap_or(0);
                        let widest = v as f32 * 6.6;
                        (Control::Choice { shown: widest, widest }, v)
                    }
                };
                option_row(row_w, item.status == Status::Coming, control, wrapped(item.fr.chars().count()), wrapped(n)).height
            }).collect()).collect()
        };
        let view = 720.0 - 32.0 - 120.0 - 38.0;
        let narrow = page_height(rows(548.0));
        let wide = page_height(rows(700.0));
        assert!(wide < narrow, "widening did not shorten the page: {narrow} then {wide}");
        // Scrolled to the bottom of the narrow page, then widened.
        let bottom = narrow - view;
        let after = clamp_scroll(bottom, wide, view);
        assert!(after <= (wide - view).max(0.0), "the page stays scrolled {} DIPs past its new end", after - (wide - view).max(0.0));
        assert_eq!(after, (wide - view).max(0.0));
        assert_eq!(clamp_scroll(f32::MAX, narrow, view), bottom);
        assert_eq!(clamp_scroll(-5.0, wide, view), 0.0);
        assert_eq!(page_height([[62.0, 62.0]]), 36.0 + 66.0 * 2.0 + 22.0);
    }
}
