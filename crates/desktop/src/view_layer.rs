#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewLayer {
    Opaque,
    ColorKey,
    Transparent,
}

pub fn view_layer(raised: bool, icons_visible: bool) -> ViewLayer {
    match (raised, icons_visible) {
        (false, _) => ViewLayer::Opaque,
        (true, true) => ViewLayer::ColorKey,
        (true, false) => ViewLayer::Transparent,
    }
}

/// Whether the view must paint the wallpaper itself. The list view does it as its background, but
/// it is hidden with the icons, and Progman under the view has no surface of its own: until a
/// WorkerW paints, an opaque view nobody paints is black.
pub fn view_paints_wallpaper(raised: bool, icons_visible: bool) -> bool {
    view_layer(raised, icons_visible) == ViewLayer::Opaque && !icons_visible
}

#[cfg(target_os = "windows")]
pub use paint::follow;

#[cfg(target_os = "windows")]
mod paint {
    use crate::{progman, screen, workerw};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{WM_ERASEBKGND, WM_NCDESTROY, WM_PAINT};

    const ID: usize = 1;

    /// Paints the wallpaper in the view `dv` while its icons are hidden, until it is raised.
    pub fn follow(dv: HWND, raised: bool) {
        // SAFETY: the view belongs to this thread.
        let ok = unsafe {
            if raised { RemoveWindowSubclass(dv, Some(proc_), ID) } else { SetWindowSubclass(dv, Some(proc_), ID, 0) }
        };
        if !raised && !ok.as_bool() {
            crate::log::line("DefView: the wallpaper will not show while the icons are hidden");
        }
    }

    unsafe extern "system" fn proc_(dv: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, _: usize) -> LRESULT {
        let ours = || super::view_paints_wallpaper(false, workerw::folder_view(dv).is_some_and(workerw::icons_visible));
        // SAFETY: a paint cycle of this thread's window, else the view's own handling.
        unsafe {
            match msg {
                // WM_PAINT follows and paints every pixel.
                WM_ERASEBKGND if ours() => return LRESULT(1),
                WM_PAINT if ours() => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(dv, &mut ps);
                    progman::paint_wallpaper(dc, screen::rect(&ps.rcPaint));
                    let _ = EndPaint(dv, &ps);
                    return LRESULT(0);
                }
                WM_NCDESTROY => _ = RemoveWindowSubclass(dv, Some(proc_), id),
                _ => {}
            }
            DefSubclassProc(dv, msg, wp, lp)
        }
    }
}

pub const LWA_COLORKEY: u32 = 1;
pub const LWA_ALPHA: u32 = 2;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;

/// What `SetLayeredWindowAttributes` gets for a layer: (color key, alpha, flags).
pub fn attributes(layer: ViewLayer, key: u32) -> (u32, u8, u32) {
    match layer {
        ViewLayer::Opaque => (0, 255, LWA_ALPHA),
        ViewLayer::ColorKey => (key, 0, LWA_COLORKEY),
        ViewLayer::Transparent => (0, 0, LWA_ALPHA),
    }
}

/// Whether the layered attributes read back from a window (`GetLayeredWindowAttributes`) still
/// give the wanted result. Another process can rewrite them: Wallpaper Engine leaves the raised
/// DefView at alpha 255 (Explorer's own value), which hides the wallpaper under an opaque view.
pub fn holds(wanted: (u32, u8, u32), read: Option<(u32, u8, u32)>) -> bool {
    let Some((key, alpha, flags)) = read else { return false };
    let (want_key, want_alpha, want_flags) = wanted;
    flags == want_flags
        && (flags & LWA_ALPHA == 0 || alpha == want_alpha)
        && (flags & LWA_COLORKEY == 0 || key == want_key)
}

/// The extended style the WorkerW keeps when another process rewrites it: Wallpaper Engine sets
/// its own bits and drops WS_EX_LAYERED, and a WorkerW under a Progman with no redirection bitmap
/// then shows nothing (grey) where no wallpaper window covers it.
pub fn keep_layered(new_ex: u32) -> u32 {
    new_ex | WS_EX_LAYERED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raised_view_reset_to_opaque_by_another_process_is_seen() {
        let hidden = attributes(ViewLayer::Transparent, 0x010101);
        // Read on the owner's PC after Wallpaper Engine attached: key 0, alpha 255, LWA_ALPHA.
        assert!(!holds(hidden, Some((0, 255, LWA_ALPHA))));
        assert!(holds(hidden, Some((0, 0, LWA_ALPHA))));
        let shown = attributes(ViewLayer::ColorKey, 0x010101);
        assert!(!holds(shown, Some((0, 255, LWA_ALPHA))));
        // With only LWA_COLORKEY, the alpha read back means nothing.
        assert!(holds(shown, Some((0x010101, 255, LWA_COLORKEY))));
        assert!(!holds(shown, Some((0, 0, LWA_COLORKEY))));
        assert!(!holds(shown, None));
    }

    #[test]
    fn the_workerw_stays_layered_when_a_wallpaper_app_rewrites_its_style() {
        // Wallpaper Engine's value on the owner's PC: NOACTIVATE | TOOLWINDOW | TRANSPARENT.
        assert_eq!(keep_layered(0x0800_00a0), 0x0808_00a0);
        assert_eq!(keep_layered(WS_EX_LAYERED), WS_EX_LAYERED);
    }

    #[test]
    fn raised_defview_with_hidden_icons_is_transparent() {
        assert_eq!(view_layer(true, false), ViewLayer::Transparent);
    }

    #[test]
    fn raised_defview_with_icons_keeps_them_visible() {
        assert_eq!(view_layer(true, true), ViewLayer::ColorKey);
    }

    #[test]
    fn the_wallpaper_always_has_a_painter() {
        // The list view paints it, or the WorkerW, or the view when neither does.
        assert!(view_paints_wallpaper(false, false));
        assert!(!view_paints_wallpaper(false, true));
        assert!(!view_paints_wallpaper(true, false));
        assert!(!view_paints_wallpaper(true, true));
    }

    #[test]
    fn unraised_defview_keeps_the_static_wallpaper() {
        assert_eq!(view_layer(false, true), ViewLayer::Opaque);
        assert_eq!(view_layer(false, false), ViewLayer::Opaque);
    }
}
