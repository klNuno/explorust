//! The chrome above Windows' view, drawn like his File Explorer (dark, MicaBar): tab strip with
//! the caption buttons, navigation bar with the breadcrumb (or its edit box) and the search box,
//! command bar. The window's material shows through under Explorer's own row layers; the native
//! panes below keep Windows' opaque fill, as in Windows 11's File Explorer.

use crate::contextual::Extra;
use crate::edit::LineEdit;
use crate::layout::{self as L, Cmd, Hit};
use crate::stops::{self, Stop};
use crate::text::{self, Strings};
use crate::win::gfx::{Canvas, Ink, rect};
use render::{Color, rgba};
use render::style::Material;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

const TITLE_LAYER: Color = rgba(25, 27, 30, 0.70);
const LAYER: Color = rgba(39, 42, 46, 0.62);
const TAB_ACTIVE: Color = rgba(255, 255, 255, 0.11);
const CMDBAR_LINE: Color = rgba(255, 255, 255, 0.09);
const CONTROL_FILL: Color = rgba(255, 255, 255, 0.0588);
const CONTROL_FOCUS: Color = rgba(30, 30, 30, 0.85);
const FOCUS_LINE: Color = rgba(96, 205, 255, 1.0);
const HOVER: Color = rgba(255, 255, 255, 0.0605);
const PRESSED: Color = rgba(255, 255, 255, 0.0419);
const CLOSE_HOVER: Color = rgba(196, 43, 28, 1.0);
const TEXT: Color = rgba(255, 255, 255, 1.0);
const TEXT_DIM: Color = rgba(207, 207, 207, 1.0);
const TEXT_INACTIVE: Color = rgba(255, 255, 255, 0.55);
const TEXT_DISABLED: Color = rgba(255, 255, 255, 0.36);
const CAPTION_GLYPH: Color = rgba(152, 152, 152, 1.0);
const CMD_SEP: Color = rgba(255, 255, 255, 0.08);
const ACCENT_ICON: Color = rgba(96, 205, 255, 1.0);
const SELECTION: Color = rgba(0, 120, 212, 0.75);
const EDIT_PAD: f32 = 11.0;

pub struct TabView<'a> {
    pub title: &'a str,
    pub icon: Option<&'a ID2D1Bitmap1>,
}

pub struct View<'a> {
    pub w: f32,
    /// The canvas bottom in DIPs ([`L::chrome_bottom`]), under the command bar's divider.
    pub bottom: f32,
    pub material: Material,
    /// The window's base layer ([`render::style::plan_base`]), `None` when nothing is added.
    pub base: Option<Color>,
    /// High Contrast: every row is the window colour, the brushes take the system colours.
    pub contrast: bool,
    pub tabs: Vec<TabView<'a>>,
    pub active: usize,
    pub can_back: bool,
    pub can_forward: bool,
    pub can_up: bool,
    pub crumbs: Vec<&'a str>,
    pub address: Option<&'a LineEdit>,
    pub address_scroll: Option<f32>,
    pub search: &'a LineEdit,
    pub search_focus: bool,
    pub hover: Hit,
    pub pressed: Hit,
    /// The keyboard stop with the focus.
    pub focus: Option<Hit>,
    pub selection: bool,
    pub share: bool,
    pub paste: bool,
    pub create: bool,
    pub ready: bool,
    pub details: bool,
    /// The buttons that come with the folder and the selection, then See more after them.
    pub extras: &'a [L::HitSpan],
    pub window_active: bool,
    pub maximized: bool,
    pub s: &'static Strings,
}

impl View<'_> {
    /// A chrome row over the window's backdrop ([`crate::chrome_look`]): Explorer's own row
    /// layer over the style's extra tint, the native panes below keep Windows' opaque fill.
    fn layer(&self, color: Color) -> Ink {
        use crate::chrome_look::{self as look, Paint, Rgba};
        let material = match self.material {
            Material::Windows => look::Material::Windows,
            Material::Acrylic => look::Material::Acrylic,
            Material::Mica => look::Material::Mica,
            Material::Transparent => look::Material::Transparent,
            Material::Oled => look::Material::Oled,
        };
        let rgba = |c: Color| Rgba { r: c.r, g: c.g, b: c.b, a: c.a };
        // High Contrast's window colour is drawn as it is, never recoloured as a recipe colour.
        match look::row(material, self.base.map(rgba), rgba(color), self.contrast) {
            Paint::Resolved(c) => Ink::Resolved([c.r, c.g, c.b, c.a]),
            Paint::Recipe(c) => Ink::Recipe(Color { r: c.r, g: c.g, b: c.b, a: c.a }),
        }
    }

    fn state(&self, h: Hit) -> Option<Color> {
        if self.pressed == h {
            Some(PRESSED)
        } else if self.hover == h {
            Some(HOVER)
        } else {
            None
        }
    }

    /// Where Tab stops in the chrome.
    pub fn stops(&self) -> Vec<Stop> {
        stops::stops(self.w, self.tabs.len(), self.active, self.share, self.extras, |hit| match hit {
            Hit::Back => self.can_back,
            Hit::Forward => self.can_forward,
            Hit::Up => self.can_up,
            Hit::Cmd(Cmd::Details) => true,
            Hit::Cmd(Cmd::New) => self.ready && self.create,
            Hit::Cmd(Cmd::Paste) => self.paste,
            Hit::Cmd(Cmd::Sort | Cmd::View | Cmd::More | Cmd::Extra(_)) => self.ready,
            Hit::Cmd(_) => self.selection,
            _ => true,
        })
    }

    fn text_color(&self) -> Color {
        if self.window_active { TEXT } else { TEXT_INACTIVE }
    }
}

/// Draws the chrome; returns the x spans of the breadcrumb items (empty for hidden ones).
pub fn draw(c: &Canvas, v: &View) -> Vec<L::HitSpan> {
    tab_strip(c, v);
    let spans = nav_bar(c, v);
    command_bar(c, v);
    if let Some(stop) = v.focus.and_then(|hit| v.stops().into_iter().find(|stop| stop.hit == hit)) {
        c.outline(rect(stop.left, stop.top, stop.width, stop.height), 5.0, 2.0, TEXT);
    }
    spans
}

/// Where the buttons of `extras` go after View, and See more after them. The ones with no room are
/// left out: See more lists them.
pub fn extra_spans(c: &Canvas, w: f32, s: &Strings, extras: &[Extra]) -> Vec<L::HitSpan> {
    let widths = extras.iter().map(|&extra| {
        if L::compact_commands(w) {
            L::CMD_BTN_W
        } else {
            L::EXTRA_TEXT + c.measure(&c.sh.fonts.ui12, s.extras[extra as usize]).ceil() + L::EXTRA_PAD
        }
    });
    L::extra_spans(w, extras, widths)
}

fn tab_strip(c: &Canvas, v: &View) {
    c.fill(rect(0.0, 0.0, v.w, L::TABSTRIP_H), v.layer(TITLE_LAYER));
    let strip = L::tab_strip(v.w, v.tabs.len(), v.active);
    let width = strip.width - L::TAB_GAP;
    for (slot, i) in strip.visible.enumerate() {
        let t = &v.tabs[i];
        let x = L::TAB_X + slot as f32 * strip.width;
        let background = v.state(Hit::Tab(i)).or_else(|| (i == v.active).then_some(TAB_ACTIVE));
        if let Some(fill) = background {
            c.round(rect(x, L::TAB_Y, width, L::TABSTRIP_H - L::TAB_Y - 4.0), L::TAB_RADIUS, fill);
        }
        if let Some(icon) = t.icon {
            c.image(icon, x + L::TAB_ICON_DX, L::TAB_CY - 8.0, 16.0);
        } else {
            c.glyph(&c.sh.fonts.glyph14, '\u{E8B7}', x + L::TAB_ICON_DX + 8.0, L::TAB_CY, 14.0, TEXT_DIM);
        }
        let close = x + width - L::TAB_CLOSE_FROM_RIGHT;
        let b = L::baseline(L::TAB_CY, 12.0);
        let title = if t.title.is_empty() { v.s.home } else { t.title };
        c.text(&c.sh.fonts.ui12, title, x + L::TAB_TEXT_DX, close - 13.0, b, v.text_color());
        tab_button(c, v, Hit::TabClose(i), '\u{E8BB}', close, 24.0);
    }
    tab_button(c, v, Hit::NewTab, '\u{E710}', strip.plus, 30.0);
    if let Some(x) = strip.left {
        tab_button(c, v, Hit::TabsBack, '\u{E76B}', x, 26.0);
    }
    if let Some(x) = strip.right {
        tab_button(c, v, Hit::TabsForward, '\u{E76C}', x, 26.0);
    }
    let max_glyph = if v.maximized { '\u{E923}' } else { '\u{E922}' };
    for (i, (g, h)) in [('\u{E921}', Hit::Min), (max_glyph, Hit::Max), ('\u{E8BB}', Hit::Close)].into_iter().enumerate() {
        let cx = v.w - L::CAPTION_CX[i];
        let mut glyph = if v.window_active { TEXT } else { CAPTION_GLYPH };
        if v.hover == h || v.pressed == h {
            let fill = if h == Hit::Close { CLOSE_HOVER } else if v.pressed == h { PRESSED } else { HOVER };
            c.fill(rect(cx - L::CAPTION_W / 2.0, 0.0, L::CAPTION_W, L::TABSTRIP_H - 8.0), fill);
            glyph = TEXT;
        }
        c.glyph(&c.sh.fonts.glyph10, g, cx, L::CAPTION_CY, 10.0, glyph);
    }
}

fn tab_button(c: &Canvas, v: &View, hit: Hit, glyph: char, x: f32, width: f32) {
    if let Some(fill) = v.state(hit) {
        c.round(rect(x - width / 2.0, L::TAB_CY - 12.0, width, 24.0), 5.0, fill);
    }
    c.glyph(&c.sh.fonts.glyph10, glyph, x, L::TAB_CY, 10.0, v.text_color());
}

fn nav_bar(c: &Canvas, v: &View) -> Vec<L::HitSpan> {
    let w = v.w;
    c.fill(rect(0.0, L::TABSTRIP_H, w, L::NAVBAR_BOTTOM - L::TABSTRIP_H), v.layer(LAYER));
    let buttons = [
        ('\u{E72B}', Hit::Back, v.can_back),
        ('\u{E72A}', Hit::Forward, v.can_forward),
        ('\u{E74A}', Hit::Up, v.can_up),
        ('\u{E72C}', Hit::Refresh, true),
    ];
    for (i, (g, h, on)) in buttons.into_iter().enumerate() {
        let cx = L::NAV_BTN_CX[i];
        if on {
            if let Some(f) = v.state(h) {
                c.round(rect(cx - 18.0, L::BOX_TOP, 36.0, L::BOX_H), 4.0, f);
            }
        }
        c.glyph(&c.sh.fonts.glyph14, g, cx, L::NAV_CY, 14.0, if on { TEXT } else { TEXT_DISABLED });
    }
    let ax = L::ADDR_X;
    let sl = L::search_left(w);
    let ar = sl - 8.0;
    let b = L::baseline(L::NAV_CY, 14.0);
    let f14 = &c.sh.fonts.ui14;
    let mut spans = Vec::new();
    if let Some(edit) = v.address {
        editor(c, edit, ax, ar, b, "", 0.0, v.address_scroll);
    } else {
        let fill = if v.hover == Hit::Address { rgba(255, 255, 255, 0.0837) } else { CONTROL_FILL };
        c.round(rect(ax, L::BOX_TOP, ar - ax, L::BOX_H), L::BOX_RADIUS, fill);
        c.glyph(&c.sh.fonts.glyph16, '\u{E8B7}', L::ADDR_ICON_CX, L::NAV_CY, 16.0, TEXT);
        let layouts: Vec<_> = v.crumbs.iter().map(|s| c.text_layout(f14, s, 1_000_000.0)).collect();
        let widths: Vec<f32> = layouts.iter().map(|l| l.as_ref().map_or(0.0, |l| l.width())).collect();
        spans = L::breadcrumb_targets(&widths, ar);
        for &L::HitSpan { left, right, hit } in &spans {
            if let Some(f) = v.state(hit) {
                c.round(rect(left, L::BOX_TOP + 3.0, right - left, L::BOX_H - 6.0), 4.0, f);
            }
            if let Hit::Crumb(i) = hit {
                if let Some(layout) = &layouts[i] {
                    layout.set_max_width((right - 6.0) - (left + 6.0));
                    c.draw_layout(f14, layout, left + 6.0, b, TEXT);
                }
            } else {
                let glyph = if matches!(hit, Hit::CrumbAncestors(_)) { '\u{E76B}' } else { '\u{E76C}' };
                c.glyph(&c.sh.fonts.glyph10, glyph, (left + right) * 0.5, L::NAV_CY, 10.0, TEXT);
            }
        }
    }
    let sr = w - L::RIGHT_PAD;
    let title = v.crumbs.last().copied().unwrap_or("");
    if v.search_focus {
        editor(c, v.search, sl, sr, b, &text::search_hint(v.s, title), 30.0, None);
    } else {
        let fill = if v.hover == Hit::Search { rgba(255, 255, 255, 0.0837) } else { CONTROL_FILL };
        c.round(rect(sl, L::BOX_TOP, sr - sl, L::BOX_H), L::BOX_RADIUS, fill);
        let shown = if v.search.is_empty() { text::search_hint(v.s, title) } else { v.search.text() };
        let color = if v.search.is_empty() { TEXT_DIM } else { TEXT };
        c.text(f14, &shown, sl + L::SEARCH_TEXT_PAD, w - L::SEARCH_GLYPH_FROM_RIGHT - 12.0, b, color);
    }
    c.glyph(&c.sh.fonts.glyph12, '\u{E721}', w - L::SEARCH_GLYPH_FROM_RIGHT, L::NAV_CY, 12.0, TEXT);
    spans
}

/// A focused text box in [x0, x1]: darker fill, accent underline, the text (or its hint), the
/// selection or the caret.
fn editor(c: &Canvas, e: &LineEdit, x0: f32, x1: f32, baseline: f32, hint: &str, trailing: f32, scroll: Option<f32>) {
    let f = &c.sh.fonts.ui14;
    c.round(rect(x0, L::BOX_TOP, x1 - x0, L::BOX_H), L::BOX_RADIUS, CONTROL_FOCUS);
    c.fill(rect(x0 + 1.0, L::BOX_TOP + L::BOX_H - 2.0, x1 - x0 - 2.0, 2.0), FOCUS_LINE);
    let (left, right) = editor_bounds(x0, x1, trailing);
    let s = e.text();
    if s.is_empty() && !hint.is_empty() {
        c.text(f, hint, left, right, baseline, TEXT_DIM);
    }
    let layout = c.text_layout(f, &s, 1_000_000.0);
    let caret = layout.as_ref().map_or(0.0, |l| l.caret_x(e.caret_utf16()));
    let origin = left - scroll.unwrap_or_else(|| scroll_for_caret(caret, right - left));
    c.with_clip(rect(left, L::BOX_TOP, right - left, L::BOX_H), || {
        let selection = e.selection_utf16();
        // The selection pair, resolved: selected text over the selection fill, the rest of the
        // text in the text colour ([`render::style::roles::Roles::selection`]).
        let (fill, selected) = c.roles().selection(rgba_of(SELECTION), rgba_of(TEXT));
        let band = (!selection.is_empty()).then(|| {
            let a = layout.as_ref().map_or(0.0, |l| l.caret_x(selection.start));
            let b = layout.as_ref().map_or(0.0, |l| l.caret_x(selection.end));
            rect(origin + a.min(b), L::BOX_TOP + 7.0, (a - b).abs(), L::BOX_H - 14.0)
        });
        if let Some(band) = band {
            c.fill(band, Ink::Resolved(fill));
        }
        if let Some(layout) = &layout {
            c.draw_layout(f, layout, origin, baseline, TEXT);
            if let Some(band) = band {
                c.with_clip(band, || c.draw_layout(f, layout, origin, baseline, Ink::Resolved(selected)));
            }
        }
        if selection.is_empty() {
            c.fill(rect((origin + caret).round(), L::BOX_TOP + 8.0, 1.0, L::BOX_H - 16.0), TEXT);
        }
    });
}

fn rgba_of(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

fn scroll_for_caret(caret: f32, width: f32) -> f32 {
    (caret - (width - 1.0).max(0.0)).max(0.0)
}

fn editor_bounds(x0: f32, x1: f32, trailing: f32) -> (f32, f32) {
    let left = x0 + EDIT_PAD;
    (left, (x1 - trailing - 8.0).max(left + 1.0))
}

pub fn address_hit(c: &Canvas, e: &LineEdit, width: f32, scroll: Option<f32>, x: f32, drag: bool) -> (usize, f32, bool) {
    let (left, right) = editor_bounds(L::ADDR_X, L::search_left(width) - 8.0, 0.0);
    let text = e.text();
    let font = &c.sh.fonts.ui14;
    let layout = c.text_layout(font, &text, 1_000_000.0);
    let scroll = scroll.unwrap_or_else(|| scroll_for_caret(layout.as_ref().map_or(0.0, |l| l.caret_x(e.caret_utf16())), right - left));
    let edge = x.clamp(left, right);
    let (scroll, keep_scrolling) = if drag && x != edge {
        let last = scroll_for_caret(layout.as_ref().map_or(0.0, |l| l.width()), right - left);
        let limit = if x < left { 0.0 } else { last };
        let step = (x - edge).abs().clamp(8.0, 48.0).copysign(x - edge);
        let next = (scroll + step).clamp(0.0, last);
        (next, next != limit)
    } else {
        (scroll, false)
    };
    (layout.as_ref().map_or(0, |l| l.hit(edge - left + scroll)), scroll, keep_scrolling)
}

fn command_bar(c: &Canvas, v: &View) {
    let w = v.w;
    // The fill reaches the canvas bottom, so the divider is drawn over it, never over the bare
    // backdrop, at 100 and in the solid fallback too.
    c.fill(rect(0.0, L::NAVBAR_BOTTOM, w, v.bottom - L::NAVBAR_BOTTOM), v.layer(LAYER));
    c.fill(rect(0.0, L::CMDBAR_BOTTOM, w, 1.0), CMDBAR_LINE);
    let cy = L::CMD_CY;
    let b = L::baseline(cy, 12.0);
    let labels = [v.s.new, v.s.sort, v.s.view];
    for ((cmd, g, gx, tx, chev, l, r), label) in L::CMD_LABELLED.into_iter().zip(labels) {
        let (gx, l, r) = L::label_bounds(w, cmd, gx, l, r);
        let on = v.ready && (cmd != Cmd::New || v.create);
        if on {
            if let Some(f) = v.state(Hit::Cmd(cmd)) {
                c.round(rect(l, cy - L::CMD_H / 2.0, r - l, L::CMD_H), 5.0, f);
            }
        }
        let color = if !on { TEXT_DISABLED } else if cmd == Cmd::New { ACCENT_ICON } else { TEXT };
        c.glyph(&c.sh.fonts.glyph16, g, gx, cy, 16.0, color);
        if cmd == Cmd::New || !L::compact_commands(w) {
            c.text(&c.sh.fonts.ui12, label, tx, chev - 7.0, b, if on { TEXT } else { TEXT_DISABLED });
            c.glyph(&c.sh.fonts.glyph10, '\u{E70D}', chev, cy, 8.0, if on { TEXT_DIM } else { TEXT_DISABLED });
        }
    }
    for x in L::CMD_SEPS {
        c.fill(rect(x, cy - 16.0, 1.0, 32.0), CMD_SEP);
    }
    for (cmd, g, cx) in L::command_icons(v.share) {
        let on = match cmd {
            Cmd::Paste => v.paste,
            _ => v.selection,
        };
        if on {
            if let Some(f) = v.state(Hit::Cmd(cmd)) {
                c.round(rect(cx - L::CMD_BTN_W / 2.0, cy - L::CMD_H / 2.0, L::CMD_BTN_W, L::CMD_H), 4.0, f);
            }
        }
        let color = if !on { TEXT_DISABLED } else if cmd == Cmd::Delete { TEXT } else { ACCENT_ICON };
        c.glyph(&c.sh.fonts.glyph16, g, cx, cy, 16.0, color);
    }
    for span in v.extras {
        let Hit::Cmd(Cmd::Extra(extra)) = span.hit else { continue };
        if let Some(f) = v.state(span.hit) {
            c.round(rect(span.left, cy - L::CMD_H / 2.0, span.right - span.left, L::CMD_H), 5.0, f);
        }
        let color = if extra == Extra::EmptyBin { TEXT } else { ACCENT_ICON };
        c.glyph(&c.sh.fonts.glyph16, extra.glyph(), span.left + L::EXTRA_GLYPH, cy, 16.0, color);
        if !L::compact_commands(w) {
            c.text(&c.sh.fonts.ui12, v.s.extras[extra as usize], span.left + L::EXTRA_TEXT, span.right, b, TEXT);
        }
    }
    let more = L::more_x(w, v.extras);
    if let Some(first) = v.extras.iter().find(|span| matches!(span.hit, Hit::Cmd(Cmd::Extra(_)))) {
        c.fill(rect(first.left - 4.0, cy - 16.0, 1.0, 32.0), CMD_SEP);
    }
    if v.ready {
        if let Some(f) = v.state(Hit::Cmd(Cmd::More)) {
            c.round(rect(more - 17.0, cy - 16.0, 34.0, 32.0), 5.0, f);
        }
    }
    c.glyph(&c.sh.fonts.glyph16, '\u{E712}', more, cy, 16.0, if v.ready { TEXT } else { TEXT_DISABLED });
    let (mut gx, tx, mut l) = L::CMD_DETAILS;
    if L::compact_commands(w) {
        gx = 24.0;
        l = 40.0;
    }
    if v.details || v.state(Hit::Cmd(Cmd::Details)).is_some() {
        let f = v.state(Hit::Cmd(Cmd::Details)).unwrap_or(PRESSED);
        c.round(rect(w - l, cy - 16.0, l - 8.0, 32.0), 4.0, f);
    }
    c.glyph(&c.sh.fonts.glyph16, '\u{E8A0}', w - gx, cy, 16.0, ACCENT_ICON);
    if !L::compact_commands(w) {
        c.text(&c.sh.fonts.ui12, v.s.details, w - tx, w - 8.0, b, TEXT);
    }
}
