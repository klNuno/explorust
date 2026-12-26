//! What the bar does with a drag held on it (`win::drops`).

use super::*;
use crate::drag_over::Over;
use crate::right::Hit;

/// What the screen point `at` of `window`, the bar or its thumbnails, is over.
pub(in crate::win) fn dragged_over(bar: HWND, window: HWND, at: POINT) -> Over {
    with_view(bar, |b| {
        let mut r = RECT::default();
        // SAFETY: reads the rect of a window of ours.
        if unsafe { GetWindowRect(window, &mut r) }.is_err() {
            return Over::Nothing;
        }
        let (x, y) = (at.x - r.left, at.y - r.top);
        if window != bar {
            return match b.views[b.cur].thumbs.as_ref().and_then(|f| f.hit(x, y)) {
                Some((i, _)) => Over::Thumbnail(i),
                None => Over::Nothing,
            };
        }
        let k = b.scale();
        let (x, y) = (x as f32 / k, y as f32 / k);
        match b.row().at(x) {
            Some(i) if i > 0 => Over::Button(i),
            _ if b.settings.show_desktop && b.right_hit_at(x, y) == Some(Hit::ShowDesktop) => Over::Desktop,
            _ => Over::Nothing,
        }
    })
    .unwrap_or_default()
}

/// The drag was held on `over` for the hover time.
pub(in crate::win) fn drag_held(bar: HWND, over: Over) {
    with_view(bar, |b| match over {
        Over::Button(i) => {
            let wins = b.groups.get(i - 1).map(|g| g.wins.clone()).unwrap_or_default();
            match wins.as_slice() {
                [] => b.close_thumbs(),
                [one] => {
                    b.close_thumbs();
                    b.push(Effect::Activate(HWND(*one as _)));
                }
                _ => b.open_thumbs(i),
            }
        }
        Over::Thumbnail(i) => {
            if let Some(h) = b.views[b.cur].thumbs.as_ref().and_then(|f| f.wins.get(i).copied()) {
                b.push(Effect::Activate(h));
            }
        }
        Over::Desktop => b.push(Effect::Post(bus::Command::ShowDesktop)),
        Over::Nothing => {}
    });
}

/// The drag left the bar or its thumbnails, or ended there: they close unless it went from one to
/// the other.
pub(in crate::win) fn drag_left(bar: HWND) {
    with_view(bar, |b| {
        if b.views[b.cur].thumbs.is_some() {
            // SAFETY: a timer on our own window.
            unsafe { SetTimer(Some(b.hwnd), TIMER_THUMB_CLOSE, THUMB_CLOSE_MS, None) };
        }
    });
}

/// A program was dropped on the bar.
pub(in crate::win) fn pin_program(bar: HWND, path: String) {
    with_view(bar, |b| {
        log::line(&format!("dropped on the bar to pin: {path}"));
        if b.pin_changes.send(PinRequest::App { id: path.clone(), exe: Some(path), pin: true }).is_err() {
            log::line("Taskband pin worker unavailable");
        }
    });
}
