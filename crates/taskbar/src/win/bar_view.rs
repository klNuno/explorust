//! One bar on one monitor: its window, scene, buttons, pointer state and auto-hide slide. `Bar`
//! holds the data every bar shows and its views; `Bar::cur` picks the view its methods act on,
//! which they reach as their own fields (`Deref`). View 0 is `Shell_TrayWnd` on the primary
//! monitor, which alone has the tray, the AppBars, ITaskbarList3 and the shell hook.

use super::*;
use crate::right::Layout;
use std::ops::{Deref, DerefMut};

pub(super) struct View {
    pub hwnd: HWND,
    pub monitor: RECT,
    /// The monitor's handle.
    pub display: isize,
    pub h_px: i32,
    pub scene: Option<Scene>,
    pub center_drag: drag::CenterDrag,
    /// The lead window each unpinned button's cached icon was looked up for, unless the icon came
    /// from the app's AppsFolder entry.
    pub icon_wins: HashMap<String, isize>,
    pub groups: Vec<Group>,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
    pub hover_v: Vec<f32>,
    pub press_v: Vec<f32>,
    pub last_step: Instant,
    pub animating: bool,
    pub thumbs: Option<ThumbFlyout>,
    /// Reusable hidden thumbnail flyout kept at 1x1 so hover/switch avoids recreating HWND and D2D resources.
    pub parked_thumbs: Option<ThumbFlyout>,
    /// The slot whose hover delay runs.
    pub thumb_want: Option<usize>,
    /// Where the pointer was at its last move, on the screen.
    pub pointer: u32,
    pub thumb_gate: HoverGate,
    /// Auto-hide slide: 0 hidden, 1 shown, where it goes, and when the last frame ran.
    pub shown: f32,
    pub want_shown: bool,
    pub slide_at: Instant,
    /// The bar window as it is now: visible, and cloaked while auto-hide has it out of sight
    /// ([`crate::presence`]).
    pub window: Cell<Presence>,
    /// The last move left the window where and as the slide wanted it.
    pub settled: Cell<bool>,
    /// The first frame was drawn and `bus::PAINTED_PROP` is set for the shell's start check.
    pub painted: bool,
    /// The right side of a secondary bar: the clock alone (the primary bar's is `Side`).
    pub right: Layout,
    pub right_hover: Option<Hit>,
    pub right_pressed: Option<Hit>,
    /// A fullscreen app covers this secondary bar's monitor (the primary's is the AppBar host's).
    pub fullscreen: bool,
}

impl View {
    pub fn new(hwnd: HWND, monitor: RECT, h_px: i32, scene: Scene, autohide: bool, window: Presence, settled: bool) -> View {
        View {
            hwnd,
            monitor,
            display: second::display_id(&monitor),
            h_px,
            scene: Some(scene),
            center_drag: Default::default(),
            icon_wins: HashMap::new(),
            groups: Vec::new(),
            hover: None,
            pressed: None,
            hover_v: Vec::new(),
            press_v: Vec::new(),
            last_step: Instant::now(),
            animating: false,
            thumbs: None,
            parked_thumbs: None,
            thumb_want: None,
            pointer: 0,
            thumb_gate: HoverGate::default(),
            shown: if autohide { 0.0 } else { 1.0 },
            want_shown: !autohide,
            slide_at: Instant::now(),
            window: Cell::new(window),
            settled: Cell::new(settled),
            painted: false,
            right: Layout::clock_only(0.0, 0.0, 0.0),
            right_hover: None,
            right_pressed: None,
            fullscreen: false,
        }
    }
}

impl Deref for Bar {
    type Target = View;
    fn deref(&self) -> &View {
        &self.views[self.cur]
    }
}

impl DerefMut for Bar {
    fn deref_mut(&mut self) -> &mut View {
        &mut self.views[self.cur]
    }
}

impl Bar {
    pub(super) fn is_primary(&self) -> bool {
        self.cur == 0
    }

    /// Runs `f` on every view, then acts on the current one again.
    pub(super) fn each_view(&mut self, mut f: impl FnMut(&mut Bar)) {
        let cur = self.cur;
        for i in 0..self.views.len() {
            self.cur = i;
            f(self);
        }
        self.cur = cur;
    }

    /// Runs `f` on the primary bar's view, then acts on the current one again.
    pub(super) fn on_primary<R>(&mut self, f: impl FnOnce(&mut Bar) -> R) -> R {
        let cur = std::mem::replace(&mut self.cur, 0);
        let r = f(self);
        self.cur = cur;
        r
    }

    /// Queues an effect for the current view's window.
    pub(super) fn push(&mut self, e: Effect) {
        let hwnd = self.hwnd;
        self.effects.push((hwnd, e));
    }

    pub(super) fn paint_all(&mut self) {
        self.each_view(Bar::paint);
    }

    pub(super) fn rebuild(&mut self) {
        self.refresh_homes();
        self.each_view(Bar::rebuild_view);
    }
}

/// `with_bar` acting on the view of `hwnd` (one of the bars; the primary one otherwise).
pub(super) fn with_view<R>(hwnd: HWND, f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    with_bar(|b| {
        b.cur = b.views.iter().position(|v| v.hwnd == hwnd).unwrap_or(0);
        let r = f(b);
        b.cur = 0;
        r
    })
}
