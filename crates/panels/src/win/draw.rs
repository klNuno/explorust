//! Draws the panel: the rail on the ground, the pane, its field, its items and the one highlight.

use super::emojis::{self, Emojis, Shown};
use crate::clip::{Body, Entry};
use crate::model::{self, COLUMN, Cell, HEADER, History, Model, PANE, Page, Target, What, rail_frame};
use crate::strings::Strings;
use crate::table::Group;
use render::motion::Frame;
use render::style::{self, Part, roles::Role, roles::Roles};
use render::text::{Align, Text};
use render::{Surface, kit};
use std::collections::HashMap;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::Result;
use windows_numerics::{Matrix3x2, Vector2};

pub const EMOJI_FONT: &str = "Segoe UI Emoji";
const CLIPBOARD: &str = "\u{E77F}";
const EMOJI: &str = "\u{E76E}";
const SEARCH: &str = "\u{E721}";
const DELETE: &str = "\u{E74D}";
/// How much an item grows under the highlight.
pub const GROW: f32 = 0.14;
/// Layouts kept between frames.
const LAYOUTS: usize = 200;

/// A style of text.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Font {
    Icon,
    SmallIcon,
    Field,
    Body,
    Message,
    Heading,
    Emoji,
    SmallEmoji,
    Kaomoji,
    Mark,
}

const FONTS: usize = 10;

pub struct Painter {
    surface: Surface,
    brush: ID2D1SolidColorBrush,
    text: Text,
    formats: Vec<IDWriteTextFormat>,
    layouts: HashMap<(Font, u32), HashMap<String, IDWriteTextLayout>>,
    layout_count: usize,
    images: HashMap<String, ID2D1Bitmap1>,
    emojis: Option<Emojis>,
    /// Emojis of the last frame are still to draw.
    pub unfinished: bool,
    pub scale: f32,
}

/// The colours of one frame.
struct Ink {
    roles: Roles,
    selection: kit::Rgba,
    on_selection: kit::Rgba,
}

fn rect([x, y, w, h]: Frame) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

/// A cell of the emoji grid. Kaomoji are wider and plain text.
fn is_emoji(cell: &Cell) -> bool {
    !matches!(cell.what, What::Clip(_)) && cell.frame[2] <= COLUMN + 1.0
}

impl Painter {
    pub fn new(hwnd: HWND) -> Result<Painter> {
        let text = Text::new()?;
        let normal = DWRITE_FONT_WEIGHT_NORMAL;
        // In the order of `Font`.
        let formats = [
            (kit::ICON_FONT, 18.0, normal, Align::Center),
            (kit::ICON_FONT, 14.0, normal, Align::Center),
            (kit::DISPLAY_FONT, 20.0, normal, Align::Leading),
            (kit::UI_FONT, 14.0, normal, Align::Leading),
            (kit::UI_FONT, 14.0, normal, Align::Center),
            (kit::UI_FONT, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, Align::Leading),
            (EMOJI_FONT, 24.0, normal, Align::Center),
            (EMOJI_FONT, 15.0, normal, Align::Center),
            (kit::UI_FONT, 15.0, normal, Align::Center),
            (kit::UI_FONT, 13.0, normal, Align::Center),
        ];
        let formats: Vec<_> = formats.into_iter().map(|(f, size, weight, align)| text.format(f, size, weight, align)).collect::<Result<_>>()?;
        debug_assert_eq!(formats.len(), FONTS);
        // SAFETY: settings of formats made above.
        unsafe {
            formats[Font::Body as usize].SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            // An entry too long for its row and a name too long for the field end with an ellipsis.
            for cut in [&formats[Font::Body as usize], &formats[Font::Field as usize]] {
                let sign = text.factory.CreateEllipsisTrimmingSign(cut)?;
                cut.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
            }
            formats[Font::Message as usize].SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            for f in &formats {
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
        }
        let surface = Surface::with_buffers(hwnd, 1, 1, 3)?;
        let brush = surface.resolved_brush(kit::TEXT)?;
        Ok(Painter {
            surface,
            brush,
            text,
            formats,
            layouts: HashMap::new(),
            layout_count: 0,
            images: HashMap::new(),
            emojis: None,
            unfinished: false,
            scale: 1.0,
        })
    }

    pub fn resize(&self, width: i32, height: i32) -> Result<()> {
        self.surface.resize(width.max(1) as u32, height.max(1) as u32)
    }

    pub fn slide_in(&self) -> Result<()> {
        self.surface.slide_in(12.0 * self.scale, 0.18, 0.1)
    }

    /// Drops what only an open panel needs, the history's images first. The emojis stay for the
    /// next time.
    pub fn clear(&mut self) {
        self.images = HashMap::new();
        self.layouts = HashMap::new();
        self.layout_count = 0;
        let _ = self.surface.resize(1, 1);
    }

    /// Forgets the images of entries that are gone.
    pub fn keep_images(&mut self, entries: &[Entry]) {
        self.images.retain(|id, _| entries.iter().any(|e| e.id == *id));
    }

    pub fn draw(&mut self, m: &Model, s: &Strings) -> Result<()> {
        self.make_images(m)?;
        if self.layout_count > LAYOUTS {
            self.layouts.clear();
            self.layout_count = 0;
        }
        let roles = self.surface.roles();
        let (selection, on_selection) = roles.selection(kit::highlight(kit::accent()), kit::TEXT);
        let ink = Ink { roles, selection, on_selection };
        let mut shown = self.grid(m, &ink);
        let grid_len = shown.len();
        shown.extend(self.tone_choice(m, &ink));
        self.make_emojis(&shown)?;
        self.surface.begin();
        self.surface.paint_base(Part::Start);
        self.transform(None);
        let drawn = self.content(m, s, &ink, &shown[..grid_len], &shown[grid_len..]);
        // SAFETY: back to pixels for the next frame's base layer.
        unsafe { self.surface.ctx.SetTransform(&Matrix3x2::identity()) };
        self.surface.end().and(drawn)
    }

    fn content(&mut self, m: &Model, s: &Strings, ink: &Ink, grid: &[Shown], tones: &[Shown]) -> Result<()> {
        self.plate(PANE, kit::PANE_RADIUS, kit::PANE, ink);
        self.plate(rail_frame(m.page as usize), kit::ROW_RADIUS, kit::CURRENT, ink);
        let on_item = matches!(m.selected, Some(Target::Item(_)));
        if !on_item {
            self.highlight(m, ink);
        }
        for (target, glyph) in [(Target::Page(Page::Clipboard), CLIPBOARD), (Target::Page(Page::Emoji), EMOJI)] {
            let rest = if target == Target::Page(m.page) { kit::TEXT } else { kit::TEXT_SECOND };
            self.button(m, ink, target, Font::Icon, glyph, rest)?;
        }
        if m.can_clear() {
            self.button(m, ink, Target::Clear, Font::Icon, DELETE, kit::TEXT_SECOND)?;
        }
        self.field(m, s, ink)?;
        self.strip(m, ink)?;
        self.message(m, s, ink)?;
        // SAFETY: a clip popped below, also when an item fails to draw.
        unsafe { self.surface.ctx.PushAxisAlignedClip(&rect(m.view()), D2D1_ANTIALIAS_MODE_ALIASED) };
        let items = {
            if on_item {
                self.highlight(m, ink);
            }
            self.items(m, s, ink, grid)
        };
        unsafe { self.surface.ctx.PopAxisAlignedClip() };
        items?;
        self.tones(m, ink, tones);
        Ok(())
    }

    fn highlight(&self, m: &Model, ink: &Ink) {
        // While the tones are open the highlight is on them, over their box.
        if m.tones.is_some() {
            return;
        }
        let Some((at, opacity)) = m.glide.shown() else { return };
        self.highlight_at(at, opacity, ink);
    }

    fn highlight_at(&self, at: Frame, opacity: f32, ink: &Ink) {
        let [r, g, b, a] = ink.selection;
        let brush = self.set_resolved([r, g, b, a * opacity]);
        self.round(at, kit::ROW_RADIUS, brush);
    }

    fn field(&mut self, m: &Model, s: &Strings, ink: &Ink) -> Result<()> {
        let [x, y, w, _] = PANE;
        self.label(Font::Icon, SEARCH, [x + 10.0, y, 40.0, HEADER], kit::TEXT_SECOND, ink)?;
        let room = [x + 56.0, y, w - 56.0 - 14.0, HEADER];
        if m.query.is_empty() {
            let name = m.name(s.french);
            return self.clipped(room, |p| p.label(Font::Field, if name.is_empty() { s.search } else { name }, room, kit::TEXT_FAINT, ink));
        }
        let mut size = DWRITE_TEXT_METRICS::default();
        // SAFETY: measures a layout into a local.
        unsafe { self.layout(Font::Field, &m.query, 2000.0, HEADER)?.GetMetrics(&mut size)? };
        let typed = size.widthIncludingTrailingWhitespace;
        // The end of a long text stays in sight, with the caret.
        let left = room[0] + (room[2] - 4.0 - typed).min(0.0);
        self.clipped(room, |p| {
            p.label(Font::Field, &m.query, [left, y, 2000.0, HEADER], kit::TEXT, ink)?;
            p.fill([left + typed + 1.0, y + HEADER / 2.0 - 11.0, 1.5, 22.0], 0.0, kit::TEXT);
            Ok(())
        })
    }

    fn strip(&mut self, m: &Model, ink: &Ink) -> Result<()> {
        let current = m.current_group();
        for (i, group) in Group::ALL.into_iter().enumerate().take(m.groups_shown()) {
            let target = Target::Group(i);
            if m.query.is_empty() && current == Some(group) && m.selected != Some(target) {
                self.plate(m.frame_of(target).unwrap_or_default(), kit::ROW_RADIUS, kit::CURRENT, ink);
            }
            let font = match group {
                Group::Recent => Font::SmallIcon,
                Group::Symbols | Group::Kaomoji => Font::Mark,
                _ => Font::SmallEmoji,
            };
            self.button(m, ink, target, font, group.mark(), kit::TEXT_SECOND)?;
        }
        Ok(())
    }

    /// The one line of a page with nothing in it.
    fn message(&mut self, m: &Model, s: &Strings, ink: &Ink) -> Result<()> {
        let text = match (m.page, m.history) {
            _ if !m.cells.is_empty() => return Ok(()),
            (Page::Emoji, _) if m.query.trim().is_empty() => return Ok(()),
            (Page::Emoji, _) => s.no_results,
            (_, History::Unknown) => return Ok(()),
            (_, History::Off) => s.history_off,
            (_, History::Denied) => s.denied,
            (_, History::On) if m.entries.is_empty() => s.empty,
            (_, History::On) => s.no_results,
        };
        self.label(Font::Message, text, [PANE[0] + 24.0, 176.0, PANE[2] - 48.0, 52.0], kit::TEXT_SECOND, ink)?;
        if (m.page, m.history) == (Page::Clipboard, History::Off) {
            if m.selected != Some(Target::Enable) {
                self.plate(m.frame_of(Target::Enable).unwrap_or_default(), kit::ROW_RADIUS, kit::CURRENT, ink);
            }
            self.button(m, ink, Target::Enable, Font::Message, s.turn_on, kit::TEXT)?;
        }
        Ok(())
    }

    fn items(&mut self, m: &Model, s: &Strings, ink: &Ink, grid: &[Shown]) -> Result<()> {
        let view = m.view();
        let seen = |f: Frame| f[1] < view[1] + view[3] && f[1] + f[3] > view[1];
        for &(group, y) in &m.headings {
            let at = m.on_panel([PANE[0] + 16.0, y, PANE[2] - 32.0, 30.0]);
            if seen(at) {
                self.label(Font::Heading, s.group(group), at, kit::TEXT_FAINT, ink)?;
            }
        }
        for (i, cell) in m.cells.iter().enumerate() {
            let at = m.on_panel(cell.frame);
            if !seen(at) || is_emoji(cell) {
                continue;
            }
            let over = if m.tones.is_some() { 0.0 } else { m.glide.over(at) };
            let color = self.text_color(ink, over, kit::TEXT);
            match cell.what {
                What::Clip(e) => {
                    let deletable = m.selected == Some(Target::Item(i));
                    self.clip(&m.entries[e], at, color, deletable)?;
                    if let Some(f) = m.delete_frame().filter(|_| deletable) {
                        self.colored(Font::SmallIcon, DELETE, f, color)?;
                    }
                }
                _ => self.grown(at, over * GROW, |p| p.colored(Font::Kaomoji, m.text_of(&cell.what), at, color))?,
            }
        }
        self.draw_emojis(grid);
        Ok(())
    }

    /// The emojis of the page in sight.
    fn grid<'a>(&self, m: &'a Model, ink: &Ink) -> Vec<Shown<'a>> {
        let view = m.view();
        let cells = m.cells.iter().filter(|c| is_emoji(c)).map(|c| (m.text_of(&c.what), m.on_panel(c.frame)));
        let seen = cells.filter(|(_, at)| at[1] < view[1] + view[3] && at[1] + at[3] > view[1]);
        seen.map(|(text, at)| self.shown(ink, text, at, if m.tones.is_some() { 0.0 } else { m.glide.over(at) })).collect()
    }

    fn tone_choice<'a>(&self, m: &'a Model, ink: &Ink) -> Vec<Shown<'a>> {
        let options = m.tones.iter().flat_map(|t| t.options.iter().enumerate());
        let options = options.map(|(i, text)| (text.as_ref(), m.frame_of(Target::Tone(i)).unwrap_or_default()));
        options.map(|(text, at)| self.shown(ink, text, at, m.glide.over(at))).collect()
    }

    fn shown<'a>(&self, ink: &Ink, text: &'a str, at: Frame, over: f32) -> Shown<'a> {
        Shown { text, at, over, color: self.text_color(ink, over, kit::TEXT) }
    }

    /// Puts the emojis of the frame in their bitmap, as many as the frame has time for.
    fn make_emojis(&mut self, shown: &[Shown]) -> Result<()> {
        self.unfinished = false;
        if shown.is_empty() {
            return Ok(());
        }
        let mut emojis = match self.emojis.take().filter(|e| e.scale() == self.scale) {
            Some(emojis) => emojis,
            None => Emojis::new(&self.surface, self.scale)?,
        };
        let made = emojis.prepare(&self.surface, &self.brush, shown, |text| self.new_layout(Font::Emoji, text, emojis::BOX, emojis::BOX));
        self.emojis = Some(emojis);
        self.unfinished = made?;
        Ok(())
    }

    fn draw_emojis(&mut self, shown: &[Shown]) {
        if let Some(emojis) = &mut self.emojis {
            emojis.draw_all(&self.surface.ctx, shown);
        }
        self.transform(None);
    }

    fn clip(&mut self, e: &Entry, at: Frame, color: kit::Rgba, deletable: bool) -> Result<()> {
        let [x, y, w, h] = at;
        match &e.body {
            Body::Text { preview, .. } => {
                let room = if deletable { 48.0 } else { 24.0 };
                self.colored(Font::Body, preview, [x + 12.0, y + 6.0, w - room, h - 12.0], color)
            }
            body @ Body::Image { .. } => {
                let Some(image) = self.images.get(&e.id) else { return Ok(()) };
                let (iw, ih) = Model::image_size(body);
                let to = rect([x + 12.0, y + (h - ih) / 2.0, iw, ih]);
                // SAFETY: draws a live bitmap of this context.
                unsafe { self.surface.ctx.DrawBitmap(image, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
                Ok(())
            }
        }
    }

    fn tones(&mut self, m: &Model, ink: &Ink, tones: &[Shown]) {
        let Some(t) = &m.tones else { return };
        let ground = ink.roles.role_or(Role::Background, [0.17, 0.17, 0.18, 1.0]);
        let brush = self.set_resolved(ground);
        self.round(t.frame, kit::CARD_RADIUS, brush);
        if ink.roles.contrast {
            self.edge(t.frame, kit::CARD_RADIUS, ink);
        }
        if let Some((at, opacity)) = m.glide.shown() {
            self.highlight_at(at, opacity, ink);
        }
        self.draw_emojis(tones);
    }

    /// A glyph or a word in the middle of a target, larger under the highlight.
    fn button(&mut self, m: &Model, ink: &Ink, target: Target, font: Font, text: &str, rest: kit::Rgba) -> Result<()> {
        let Some(at) = m.frame_of(target) else { return Ok(()) };
        let over = if m.selected == Some(target) { m.glide.over(at) } else { 0.0 };
        let color = self.text_color(ink, over, if over > 0.5 { kit::TEXT } else { rest });
        self.grown(at, over * GROW / 2.0, |p| p.colored(font, text, at, color))
    }

    /// `rest` in the window's colours, or the selection's text once the highlight covers the item.
    fn text_color(&self, ink: &Ink, over: f32, rest: kit::Rgba) -> kit::Rgba {
        if over > 0.5 { ink.on_selection } else { ink.roles.ink(rest) }
    }

    /// Draws around the middle of `at`, `grow` larger.
    fn grown(&mut self, at: Frame, grow: f32, draw: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        if grow > 0.001 {
            self.transform(Some((at, 1.0 + grow)));
        }
        let drawn = draw(self);
        self.transform(None);
        drawn
    }

    fn transform(&self, grown: Option<(Frame, f32)>) {
        let (k, x, y) = match grown {
            Some(([x, y, w, h], by)) => (by, (x + w / 2.0) * (1.0 - by), (y + h / 2.0) * (1.0 - by)),
            None => (1.0, 0.0, 0.0),
        };
        let s = self.scale;
        // SAFETY: sets the transform of our own context.
        unsafe { self.surface.ctx.SetTransform(&Matrix3x2 { M11: k * s, M12: 0.0, M21: 0.0, M22: k * s, M31: x * s, M32: y * s }) };
    }

    fn clipped(&mut self, at: Frame, draw: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        // SAFETY: a clip popped just below.
        unsafe { self.surface.ctx.PushAxisAlignedClip(&rect(at), D2D1_ANTIALIAS_MODE_ALIASED) };
        let drawn = draw(self);
        unsafe { self.surface.ctx.PopAxisAlignedClip() };
        drawn
    }

    fn set_resolved(&self, color: kit::Rgba) -> &ID2D1SolidColorBrush {
        let c = style::color(color);
        // SAFETY: updates the color of this thread's own solid brush.
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    fn set_ink(&self, color: kit::Rgba) -> &ID2D1SolidColorBrush {
        let c = self.surface.ink(style::color(color));
        // SAFETY: updates the color of this thread's own solid brush.
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    fn fill(&self, at: Frame, radius: f32, color: kit::Rgba) {
        let brush = self.set_ink(color);
        self.round(at, radius, brush);
    }

    /// A faint fill, which High Contrast shows as an outline.
    fn plate(&self, at: Frame, radius: f32, color: kit::Rgba, ink: &Ink) {
        if ink.roles.contrast {
            self.edge(at, radius, ink);
        } else {
            self.fill(at, radius, color);
        }
    }

    fn edge(&self, [x, y, w, h]: Frame, radius: f32, ink: &Ink) {
        let brush = self.set_resolved(ink.roles.text);
        let shape = D2D1_ROUNDED_RECT { rect: rect([x + 0.5, y + 0.5, w - 1.0, h - 1.0]), radiusX: radius, radiusY: radius };
        // SAFETY: draws with a live brush.
        unsafe { self.surface.ctx.DrawRoundedRectangle(&shape, brush, 1.0, None) };
    }

    fn round(&self, at: Frame, radius: f32, brush: &ID2D1SolidColorBrush) {
        // SAFETY: draws with a live brush.
        unsafe { self.surface.ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(at), radiusX: radius, radiusY: radius }, brush) };
    }

    fn label(&mut self, font: Font, text: &str, at: Frame, color: kit::Rgba, ink: &Ink) -> Result<()> {
        let color = ink.roles.ink(color);
        self.colored(font, text, at, color)
    }

    /// Draws `text` in a box with a colour already resolved.
    fn colored(&mut self, font: Font, text: &str, [x, y, w, h]: Frame, color: kit::Rgba) -> Result<()> {
        let layout = self.layout(font, text, w, h)?;
        let brush = self.set_resolved(color);
        let options = match font {
            Font::Body => D2D1_DRAW_TEXT_OPTIONS_CLIP,
            _ => D2D1_DRAW_TEXT_OPTIONS_NONE,
        };
        // SAFETY: draws a live layout with a live brush.
        unsafe { self.surface.ctx.DrawTextLayout(Vector2 { X: x, Y: y }, &layout, brush, options) };
        Ok(())
    }

    fn layout(&mut self, font: Font, text: &str, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        let bucket = (font, (w.round() as u32) << 12 | h.round() as u32);
        if let Some(layout) = self.layouts.get(&bucket).and_then(|m| m.get(text)) {
            return Ok(layout.clone());
        }
        let layout = self.new_layout(font, text, w, h)?;
        self.layouts.entry(bucket).or_default().insert(text.to_string(), layout.clone());
        self.layout_count += 1;
        Ok(layout)
    }

    fn new_layout(&self, font: Font, text: &str, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        let mut stack = [0u16; 64];
        let mut n = 0usize;
        let mut fits = true;
        for unit in text.encode_utf16() {
            if n < stack.len() {
                stack[n] = unit;
                n += 1;
            } else {
                fits = false;
                break;
            }
        }
        if fits {
            // SAFETY: a layout of a live stack buffer.
            unsafe { self.text.factory.CreateTextLayout(&stack[..n], &self.formats[font as usize], w, h) }
        } else {
            let units: Vec<u16> = text.encode_utf16().collect();
            // SAFETY: a layout of a live heap buffer.
            unsafe { self.text.factory.CreateTextLayout(&units, &self.formats[font as usize], w, h) }
        }
    }

    /// Uploads the images of the entries on screen that have none yet.
    fn make_images(&mut self, m: &Model) -> Result<()> {
        let view = m.view();
        for cell in &m.cells {
            let What::Clip(e) = cell.what else { return Ok(()) };
            let (entry, at) = (&m.entries[e], m.on_panel(cell.frame));
            if let Body::Image { width, height, pixels } = &entry.body
                && at[1] < view[1] + view[3]
                && at[1] + at[3] > view[1]
                && !self.images.contains_key(&entry.id)
            {
                let bitmap = self.surface.bitmap(*width, *height, pixels)?;
                self.images.insert(entry.id.clone(), bitmap);
            }
        }
        Ok(())
    }
}

/// The panel's size in DIPs.
pub const SIZE: (f32, f32) = (model::W, model::H);
