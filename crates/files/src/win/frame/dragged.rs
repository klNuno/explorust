//! What a drag finds in the chrome (`win::drops`).

use super::*;

/// The part of the chrome under the screen point `at`, lit as under the pointer.
pub fn dragged_over(hwnd: HWND, mut at: POINT) -> Hit {
    // SAFETY: converts a point for our own window.
    let _ = unsafe { ScreenToClient(hwnd, &mut at) };
    with(hwnd, |f| {
        let hit = f.hit(at.x, at.y);
        f.set_hover(hit);
        f.hide_tip();
        hit
    })
    .unwrap_or(Hit::None)
}

/// The folder a drop on `hit` goes into.
pub fn folder_at(hwnd: HWND, hit: Hit) -> Option<Pidl> {
    with(hwnd, |f| match hit {
        Hit::Crumb(i) => f.tab()?.crumbs.get(i).map(|(_, folder)| folder.clone()),
        Hit::Tab(i) | Hit::TabClose(i) => Pidl::of(f.tabs.get(i)?.item.as_ref()?),
        _ => None,
    })?
}

/// The drag stayed on `hit`: a tab comes forward, so the drop can go on among its items.
pub fn drag_held(hwnd: HWND, hit: Hit) {
    if let Hit::Tab(i) | Hit::TabClose(i) = hit {
        with(hwnd, |f| {
            f.switch(i);
            f.draw();
        });
    }
}

pub fn drag_left(hwnd: HWND) {
    with(hwnd, |f| f.set_hover(Hit::None));
}
