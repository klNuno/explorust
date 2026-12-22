//! The window's drawing: the pages down the left, the miniature desktop on the user's own
//! wallpaper ([`stage`]), and the pane with the page's settings ([`pane`]).

use crate::pictures::Wallpaper;
use render::kit::{self, Rgba};
use render::style::{Document, Material, Part};
use render::text::{Align, Text};
use render::{Color, Surface};
use settings::layout::{self, Rect};
use settings::motion::{Key, Motion};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{Interface, Result};
use windows_numerics::Matrix3x2;

mod pane;
mod stage;

pub use pane::KNOB;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Surface(Part),
    Explorust,
}

impl Page {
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
            Self::Explorust => "explorust",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Page(Page),
    Material(Part, Material),
    Opacity(Part),
    /// Gives every surface the look of this one.
    Everywhere(Part),
    Reset(Part),
    /// The switch of a row of [`settings::options::TASKBAR`].
    Switch(u8),
    /// One choice of a row.
    Pick(u8, u8),
    RestoreAll,
    /// Brings back the looks the last wide change replaced.
    Undo,
    Fallback,
    Uninstall,
    /// The miniature desktop: nothing to click, but its hidden taskbar comes back under the pointer.
    Stage,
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

pub struct Model {
    pub doc: Document,
    pub page: Page,
    pub hovered: Option<Action>,
    pub focused: Option<Action>,
    /// The keyboard moved last: the focused control shows its ring.
    pub keyboard: bool,
    pub scroll: f32,
    /// Windows' stored values, one per row of the Taskbar page (None: Windows' default applies).
    pub values: Vec<Option<u32>>,
    pub fr: bool,
    /// The last change could not be stored.
    pub error: bool,
    /// The button that replaced looks, and the document before it: it offers to undo that until
    /// the page or a look changes.
    pub undo: Option<(Action, Document)>,
    pub accent: (u8, u8, u8),
    /// Windows' light theme, for the surfaces that follow it; Settings itself is always dark.
    pub light: bool,
}

impl Model {
    /// What the button of `action` does now, and its text.
    fn button(&self, action: Action, text: &'static str) -> (Action, &'static str) {
        match &self.undo {
            Some((done, _)) if *done == action => (Action::Undo, tr(self.fr, "Undo", "Annuler")),
            _ => (action, text),
        }
    }
}

/// The state of the window a frame is drawn in.
#[derive(Clone, Copy)]
pub struct Ground {
    pub w: f32,
    pub h: f32,
    /// The opaque fill when no material is drawn under the window ([`settings::backdrop::fill`]).
    pub base: Option<[f32; 4]>,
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

fn material_label(material: Material, fr: bool) -> &'static str {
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

const fn white(alpha: f32) -> Rgba {
    [1.0, 1.0, 1.0, alpha]
}

fn faded(c: Rgba, by: f32) -> Rgba {
    [c[0], c[1], c[2], c[3] * by]
}

/// The accent as Windows draws it on dark ground: lighter, with dark marks on it.
fn light((r, g, b): (u8, u8, u8)) -> Rgba {
    let up = |c: u8| f32::from(c) / 255.0 * 0.6 + 0.4;
    [up(r), up(g), up(b), 1.0]
}

pub(crate) fn d2d(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

/// A picture as a brush, so that any shape can be filled with its part of the desktop.
struct Fill {
    brush: ID2D1BitmapBrush1,
    size: (u32, u32),
}

struct Wall {
    sharp: Fill,
    blurred: Fill,
    hue: Fill,
}

pub struct Scene {
    pub surface: Surface,
    text: Text,
    body: IDWriteTextFormat,
    middle: IDWriteTextFormat,
    trailing: IDWriteTextFormat,
    small: IDWriteTextFormat,
    strong: IDWriteTextFormat,
    title: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    ink: ID2D1SolidColorBrush,
    logo: Option<ID2D1Bitmap1>,
    wall: Option<Wall>,
    icons: Vec<ID2D1Bitmap1>,
    motion: RefCell<Motion>,
    /// The page of the previous frame: a new one brings its surface in.
    shown: Cell<Option<Page>>,
    /// Measured widths in the `body` format, by text.
    widths: RefCell<HashMap<&'static str, f32>>,
}

impl Scene {
    pub fn new(surface: Surface, exe: &str) -> Result<Self> {
        let text = Text::new()?;
        let format = |family, size, weight, align| -> Result<IDWriteTextFormat> {
            let f = text.format(family, size, weight, align)?;
            // SAFETY: a format this function just made.
            unsafe { f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)? };
            Ok(f)
        };
        let (normal, semi) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD);
        let logo = shelldata::icons::icon_for_path(exe, 96)
            .and_then(|i| surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok());
        Ok(Self {
            body: format(kit::UI_FONT, 14.0, normal, Align::Leading)?,
            middle: format(kit::UI_FONT, 14.0, normal, Align::Center)?,
            trailing: format(kit::UI_FONT, 14.0, normal, Align::Trailing)?,
            small: format(kit::UI_FONT, 12.0, normal, Align::Leading)?,
            strong: format(kit::UI_FONT, 14.0, semi, Align::Leading)?,
            title: format(kit::DISPLAY_FONT, 22.0, semi, Align::Leading)?,
            glyph: format(kit::ICON_FONT, 16.0, normal, Align::Center)?,
            ink: surface.brush(render::style::color(kit::TEXT))?,
            logo,
            wall: None,
            icons: Vec::new(),
            motion: RefCell::default(),
            shown: Cell::new(None),
            widths: RefCell::default(),
            surface,
            text,
        })
    }

    /// The wallpaper was read: the miniature and the samples show it from now on.
    pub fn set_wallpaper(&mut self, w: &Wallpaper) {
        let fill = |p: &settings::blur::Picture| -> Result<Fill> {
            let bitmap = self.surface.bitmap(p.width, p.height, &p.bgra)?;
            let how = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_CUBIC,
            };
            // SAFETY: a brush on the surface's own context, from a bitmap of the same context.
            let brush = unsafe { self.surface.ctx.CreateBitmapBrush(&bitmap, Some(&how), None)? };
            Ok(Fill { brush, size: (p.width, p.height) })
        };
        let first = self.wall.is_none();
        if let (Ok(sharp), Ok(blurred), Ok(hue)) = (fill(&w.sharp), fill(&w.blurred), fill(&w.hue)) {
            self.wall = Some(Wall { sharp, blurred, hue });
            if first {
                self.motion.borrow_mut().set(Key::Wallpaper, 0.0);
            }
        }
    }

    pub fn set_icons(&mut self, icons: &[shelldata::Image]) {
        self.icons = icons.iter().filter_map(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok()).collect();
    }

    /// Where `key` is in this frame ([`Motion::to`]).
    fn go(&self, key: Key, target: f32) -> f32 {
        self.motion.borrow_mut().to(key, target)
    }

    fn fill(&self, r: Rect, radius: f32, color: Rgba) {
        if color[3] <= 0.0 {
            return;
        }
        let shape = D2D1_ROUNDED_RECT { rect: d2d(r), radiusX: radius, radiusY: radius };
        // SAFETY: drawing on the surface's own context, between begin and end.
        unsafe {
            self.ink.SetColor(&render::style::color(color));
            self.surface.ctx.FillRoundedRectangle(&shape, &self.ink);
        }
    }

    fn edge(&self, r: Rect, radius: f32, width: f32, color: Rgba) {
        let shape = D2D1_ROUNDED_RECT { rect: d2d(r.inset(width / 2.0)), radiusX: radius, radiusY: radius };
        // SAFETY: as `fill`.
        unsafe {
            self.ink.SetColor(&render::style::color(color));
            self.surface.ctx.DrawRoundedRectangle(&shape, &self.ink, width, None);
        }
    }

    fn label(&self, value: &str, font: &IDWriteTextFormat, r: Rect, color: Rgba) {
        let value: Vec<u16> = value.encode_utf16().collect();
        // SAFETY: as `fill`.
        unsafe {
            self.ink.SetColor(&render::style::color(color));
            self.surface.ctx.DrawText(&value, font, &d2d(r), &self.ink, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn picture(&self, bitmap: &ID2D1Bitmap1, r: Rect) {
        // SAFETY: as `fill`.
        unsafe { self.surface.ctx.DrawBitmap(bitmap, Some(&d2d(r)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
    }

    /// Width of `value` in the `body` format, measured once.
    fn width(&self, value: &'static str) -> f32 {
        if let Some(&w) = self.widths.borrow().get(value) {
            return w;
        }
        let text: Vec<u16> = value.encode_utf16().collect();
        // SAFETY: a throwaway layout to measure the string.
        let w = unsafe {
            self.text.factory.CreateTextLayout(&text, &self.body, 4096.0, 64.0).map_or(0.0, |l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                m.widthIncludingTrailingWhitespace
            })
        };
        self.widths.borrow_mut().insert(value, w);
        w
    }

    /// Draws `content` inside `shape`, at `opacity`.
    fn within(&self, shape: Rect, radius: f32, opacity: f32, content: impl FnOnce()) {
        let ctx = &self.surface.ctx;
        let round = D2D1_ROUNDED_RECT { rect: d2d(shape), radiusX: radius, radiusY: radius };
        // SAFETY: a layer pushed and popped around `content`, inside BeginDraw; the mask is
        // released here, after the layer is done with it.
        unsafe {
            let mask = self.surface.factory.CreateRoundedRectangleGeometry(&round).and_then(|g| g.cast::<ID2D1Geometry>());
            let layer = D2D1_LAYER_PARAMETERS1 {
                contentBounds: d2d(shape),
                geometricMask: std::mem::ManuallyDrop::new(mask.ok()),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity,
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                ..Default::default()
            };
            ctx.PushLayer(&layer, None);
            content();
            ctx.PopLayer();
            drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
        }
    }

    fn focus_ring(&self, m: &Model, action: Action, r: Rect, radius: f32) {
        if m.keyboard && m.focused == Some(action) {
            self.edge(r, radius, 2.0, white(0.9));
        }
    }

    pub fn draw(&self, m: &Model, g: Ground) -> Result<Frame> {
        self.motion.borrow_mut().begin(g.dt, g.animate);
        if self.shown.replace(Some(m.page)).is_some_and(|page| page != m.page) {
            let mut motion = self.motion.borrow_mut();
            motion.set(Key::Surface, 0.0);
            motion.set(Key::Scroll, 0.0);
        }
        let f = layout::frame(g.w, g.h, self.go(Key::Pane, self.wanted(m, g.w)));
        let mut hits = Vec::new();
        self.surface.begin();
        if let Some([r, g, b, a]) = g.base {
            // SAFETY: between begin and end on the surface's own context.
            unsafe { self.surface.ctx.Clear(Some(&Color { r, g, b, a })) };
        }
        self.pages(m, f.nav, &mut hits);
        self.stage(m, f.stage, g.base.is_some());
        hits.push(Hit { action: Action::Stage, rect: f.stage, clip: f.stage });
        let scroll = self.pane(m, f.pane, g.base.is_some(), &mut hits);
        self.surface.end()?;
        Ok(Frame { hits, moving: self.motion.borrow().moving(), scroll })
    }

    fn pages(&self, m: &Model, nav: Rect, hits: &mut Vec<Hit>) {
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let r = layout::nav_item(nav, i, Page::ALL.len());
            let action = Action::Page(page);
            let selected = page == m.page;
            let fill = match (selected, m.hovered == Some(action)) {
                (true, _) => kit::CURRENT,
                (false, true) => kit::PANE,
                _ => [0.0; 4],
            };
            self.fill(r, kit::ROW_RADIUS, fill);
            let color = if selected { kit::TEXT } else { kit::TEXT_SECOND };
            let icon = Rect::new(r.x + 12.0, r.y + 10.0, 20.0, 20.0);
            match (page, &self.logo) {
                (Page::Surface(part), _) => self.label(part_glyph(part), &self.glyph, icon, color),
                (Page::Explorust, Some(logo)) => self.picture(logo, icon),
                (Page::Explorust, None) => {}
            }
            self.label(page.label(m.fr), &self.body, Rect::new(r.x + 44.0, r.y, r.w - 52.0, r.h), color);
            self.focus_ring(m, action, r, kit::ROW_RADIUS);
            hits.push(Hit { action, rect: r, clip: nav });
        }
    }

    /// How tall the page of `m` is in a window `w` DIPs wide, always with the slider's room: a
    /// material picked there must not move the tiles under the pointer.
    fn wanted(&self, m: &Model, w: f32) -> f32 {
        let pane = layout::frame(w, 0.0, 0.0).pane;
        layout::page(pane.w, &self.content(m, Some(1.0))).height
    }

    /// `m.scroll` kept inside the page as it is laid out in a window `w` by `h` DIPs now.
    pub fn clamp_scroll(&self, m: &Model, w: f32, h: f32) -> f32 {
        let pane = layout::frame(w, h, self.wanted(m, w)).pane;
        layout::clamp_scroll(m.scroll, layout::page(pane.w, &self.content(m, None)).height, pane.h)
    }
}
