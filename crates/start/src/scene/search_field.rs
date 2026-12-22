//! The search field. DirectWrite measures the same layout for painting and mouse hits.

use super::{GLYPH_SEARCH, Start, TEXT, TEXT_FAINT, TEXT_SECOND, paint};
use crate::edit::byte_at_utf16;
use crate::layout::{self as L, Rect};
use render::kit;
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, IDWriteTextLayout,
};
use windows_core::BOOL;
use windows_numerics::Vector2;

/// The glyph and the text stand where a row's icon and name do.
const GLYPH_X: f32 = L::CONTENT_X + L::ROW_PAD + L::LIST_ICON / 2.0;
const LEFT: f32 = GLYPH_X + L::LIST_ICON / 2.0 + L::ROW_TEXT;
const RIGHT: f32 = L::CONTENT_X + L::CONTENT_W;
const TOP: f32 = L::SEARCH.y + 12.0;
const HEIGHT: f32 = 24.0;
const BASELINE: f32 = L::SEARCH.y + 31.0;
const CARET: f32 = 1.5;

impl Start {
    fn search_layout(&self) -> Option<IDWriteTextLayout> {
        let text: Vec<u16> = self.query.encode_utf16().collect();
        // SAFETY: the text and format live through creation; wrapping is disabled.
        unsafe { self.paint.text.factory.CreateTextLayout(&text, &self.paint.fonts.search, RIGHT - LEFT, L::SEARCH.h) }.ok()
    }

    /// Use the nearest insertion point for a click. For a double click, use the hit cluster.
    pub fn search_hit(&self, x: f32, word: bool) -> usize {
        let Some(layout) = self.search_layout() else { return 0 };
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        let mut trailing = BOOL::default();
        let mut inside = BOOL::default();
        // SAFETY: local out parameters; y sits in the single line.
        let result = unsafe { layout.HitTestPoint(x - LEFT + self.search_offset, 5.0, &mut trailing, &mut inside, &mut metrics) };
        if result.is_err() {
            return self.query.len();
        }
        let offset = if trailing.as_bool() && (!word || !inside.as_bool()) { metrics.length } else { 0 };
        byte_at_utf16(&self.query, metrics.textPosition + offset)
    }

    pub(super) fn draw_search(&mut self) {
        let typing = self.typing();
        self.paint.glyph(&self.paint.fonts.glyph, GLYPH_SEARCH, GLYPH_X, L::SEARCH.middle(), 20.0, TEXT_SECOND);
        if self.query.is_empty() {
            self.search_offset = 0.0;
            self.paint.write(&self.paint.fonts.search, self.s.search, LEFT, RIGHT, BASELINE, TEXT_FAINT);
            if typing {
                self.paint.fill(&Rect::new(LEFT - CARET, TOP, CARET, HEIGHT), 0.0, TEXT);
            }
            return;
        }
        let Some(layout) = self.search_layout() else { return };
        let utf16_at = |at| self.query[..at].encode_utf16().count() as u32;
        let (mut caret_x, mut caret_y) = (0.0, 0.0);
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        let mut lines = [DWRITE_LINE_METRICS::default(); 1];
        let mut count = 0;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: local out parameters and a position in the current text layout.
        unsafe {
            let _ = layout.HitTestTextPosition(utf16_at(self.edit.caret), false, &mut caret_x, &mut caret_y, &mut hit);
            let _ = layout.GetLineMetrics(Some(&mut lines), &mut count);
            let _ = layout.GetMetrics(&mut metrics);
        }
        let width = RIGHT - LEFT - CARET;
        if caret_x < self.search_offset {
            self.search_offset = caret_x;
        } else if caret_x > self.search_offset + width {
            self.search_offset = caret_x - width;
        }
        self.search_offset = self.search_offset.clamp(0.0, (metrics.widthIncludingTrailingWhitespace - width).max(0.0));

        let left = LEFT - self.search_offset;
        let selection = self.edit.selection();
        let ctx = &self.paint.surface.ctx;
        let clip = paint::rect(&Rect::new(LEFT, L::SEARCH.y, RIGHT - LEFT, L::SEARCH.h));
        // SAFETY: within BeginDraw; the clip applies to text, selection and caret only.
        unsafe { ctx.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED) };
        // The selection pair, resolved from Start's roles: selected text over the selection fill,
        // the rest in the text colour ([`render::style::roles::Roles::selection`]).
        let (fill, selected) = self.paint.surface.roles().selection(kit::highlight(self.accent), TEXT);
        let mut bands = Vec::new();
        if typing && !selection.is_empty() {
            let start = utf16_at(selection.start);
            let length = utf16_at(selection.end) - start;
            let mut count = 0;
            // SAFETY: first query gets the size; the second writes those rectangles.
            unsafe {
                let _ = layout.HitTestTextRange(start, length, left, 0.0, None, &mut count);
                let mut boxes = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                if layout.HitTestTextRange(start, length, left, 0.0, Some(&mut boxes), &mut count).is_ok() {
                    bands = boxes.iter().map(|part| paint::rect(&Rect::new(part.left, TOP, part.width, HEIGHT))).collect();
                }
            }
        }
        let resolved = |c| self.paint.surface.resolved_brush(c).ok();
        if let (false, Some(brush)) = (bands.is_empty(), resolved(fill)) {
            for band in &bands {
                // SAFETY: within BeginDraw.
                unsafe { ctx.FillRectangle(band, &brush) };
            }
        }
        let origin = Vector2 { X: left, Y: BASELINE - lines[0].baseline };
        // SAFETY: lifetime of layout and brush cover this draw.
        unsafe { ctx.DrawTextLayout(origin, &layout, self.paint.color(TEXT), D2D1_DRAW_TEXT_OPTIONS_NONE) };
        if let (false, Some(brush)) = (bands.is_empty(), resolved(selected)) {
            for band in &bands {
                // SAFETY: the selected glyphs again, clipped to their band, in the selected text colour.
                unsafe {
                    ctx.PushAxisAlignedClip(band, D2D1_ANTIALIAS_MODE_ALIASED);
                    ctx.DrawTextLayout(origin, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    ctx.PopAxisAlignedClip();
                }
            }
        }
        if typing && selection.is_empty() {
            self.paint.fill(&Rect::new(left + caret_x, TOP, CARET, HEIGHT), 0.0, TEXT);
        }
        // SAFETY: balances the clip above.
        unsafe { ctx.PopAxisAlignedClip() };
    }
}
