//! DirectWrite formats and drawing helpers.

use std::sync::{Mutex, OnceLock};
use windows_numerics::Vector2;
use windows::Win32::Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, ID2D1Brush, ID2D1DeviceContext};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{HSTRING, Result};

struct SharedFactory(IDWriteFactory);
// SAFETY: DWRITE_FACTORY_TYPE_SHARED factories are free-threaded across the process.
unsafe impl Send for SharedFactory {}
unsafe impl Sync for SharedFactory {}

struct SharedTypography(IDWriteTypography);
// SAFETY: once populated, IDWriteTypography is immutable and safe to share across threads.
unsafe impl Send for SharedTypography {}
unsafe impl Sync for SharedTypography {}

static FACTORY: Mutex<Option<SharedFactory>> = Mutex::new(None);
static TABULAR: OnceLock<SharedTypography> = OnceLock::new();

fn shared_factory() -> Result<IDWriteFactory> {
    let mut cell = FACTORY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = cell.as_ref() {
        return Ok(cached.0.clone());
    }
    // SAFETY: creates the process-wide shared DirectWrite factory.
    let created: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
    *cell = Some(SharedFactory(created.clone()));
    Ok(created)
}

fn tabular_typography(factory: &IDWriteFactory) -> Option<&'static IDWriteTypography> {
    if let Some(cached) = TABULAR.get() {
        return Some(&cached.0);
    }
    // SAFETY: creates an immutable typography object holding the tabular-figures feature.
    let created = unsafe {
        let t = factory.CreateTypography().ok()?;
        t.AddFontFeature(DWRITE_FONT_FEATURE {
            nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
            parameter: 1,
        })
        .ok()?;
        t
    };
    Some(&TABULAR.get_or_init(|| SharedTypography(created)).0)
}

#[derive(Clone)]
pub struct Text {
    pub factory: IDWriteFactory,
}

pub enum Align {
    Leading,
    Center,
    Trailing,
}

impl Text {
    pub fn new() -> Result<Self> {
        Ok(Self { factory: shared_factory()? })
    }

    pub fn format(&self, family: &str, size: f32, weight: DWRITE_FONT_WEIGHT, align: Align) -> Result<IDWriteTextFormat> {
        unsafe {
            let f = self.factory.CreateTextFormat(
                &HSTRING::from(family),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from("fr-fr"),
            )?;
            f.SetTextAlignment(match align {
                Align::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            Ok(f)
        }
    }

    /// Distance from the top of a layout box to the baseline, for baseline placement.
    pub fn baseline(&self, format: &IDWriteTextFormat) -> f32 {
        unsafe {
            let Ok(layout) = self.factory.CreateTextLayout(&[b'A' as u16], format, 100.0, 100.0) else { return 0.0 };
            let mut m = [DWRITE_LINE_METRICS::default(); 1];
            let mut n = 0;
            let _ = layout.GetLineMetrics(Some(&mut m), &mut n);
            m[0].baseline
        }
    }
}

/// Draws `s` with its baseline at `baseline_y`, aligned in [x0, x1]; `tabular` turns on
/// fixed-width digits (the taskbar clock uses them).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    ctx: &ID2D1DeviceContext,
    text: &Text,
    format: &IDWriteTextFormat,
    s: &str,
    x0: f32,
    x1: f32,
    baseline_y: f32,
    brush: &ID2D1Brush,
    tabular: bool,
) {
    if s.is_empty() {
        return;
    }
    let mut stack = [0u16; 128];
    let heap: Vec<u16>;
    let w: &[u16] = if s.len() <= stack.len() {
        let mut n = 0;
        for u in s.encode_utf16() {
            stack[n] = u;
            n += 1;
        }
        &stack[..n]
    } else {
        heap = s.encode_utf16().collect();
        &heap
    };
    unsafe {
        let Ok(layout) = text.factory.CreateTextLayout(w, format, x1 - x0, 100.0) else { return };
        if tabular
            && let Some(t) = tabular_typography(&text.factory)
        {
            let _ = layout.SetTypography(t, DWRITE_TEXT_RANGE { startPosition: 0, length: w.len() as u32 });
        }
        let mut m = [DWRITE_LINE_METRICS::default(); 1];
        let mut n = 0;
        let baseline = if layout.GetLineMetrics(Some(&mut m), &mut n).is_ok() && n > 0 {
            m[0].baseline
        } else {
            text.baseline(format)
        };
        ctx.DrawTextLayout(Vector2 { X: x0, Y: baseline_y - baseline }, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
    }
}
