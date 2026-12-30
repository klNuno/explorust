//! Icons through the shell's own image factory, the same path Explorer uses.

use crate::{Image, wide};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, BITMAP,
    ReleaseDC,
};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows_core::{Interface, PCWSTR};

/// Icon of a file, shortcut or exe at `size` px. COM must be initialised on this thread.
pub fn icon_for_path(path: &str, size: i32) -> Option<Image> {
    unsafe {
        let w = wide(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        icon_from_factory(&factory, size)
    }
}

/// Icon of any shell item (an AppsFolder app, a pinned shortcut) at `size` px.
pub fn icon_for_item(item: &IShellItem, size: i32) -> Option<Image> {
    let factory: IShellItemImageFactory = item.cast().ok()?;
    icon_from_factory(&factory, size)
}

/// Icon of any shell item at `size` px as premultiplied BGRA (as the shell returns it), skipping
/// straight-alpha conversion for Direct2D callers.
pub fn premultiplied_icon_for_item(item: &IShellItem, size: i32) -> Option<(u32, u32, Vec<u8>)> {
    let factory: IShellItemImageFactory = item.cast().ok()?;
    raw_from_factory(&factory, size)
}

fn raw_from_factory(factory: &IShellItemImageFactory, size: i32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let hbmp = factory
            .GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hbmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (bw, bh) = (bm.bmWidth, bm.bmHeight.abs());
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bw,
                biHeight: -bh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (bw * bh * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, hbmp, 0, bh as u32, Some(bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hbmp.into());
        if lines == 0 {
            return None;
        }
        Some((bw as u32, bh as u32, bgra))
    }
}

fn icon_from_factory(factory: &IShellItemImageFactory, size: i32) -> Option<Image> {
    let (width, height, mut bgra) = raw_from_factory(factory, size)?;
    // The factory hands back premultiplied pixels; store straight alpha.
    for px in bgra.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some(Image { width, height, bgra })
}
