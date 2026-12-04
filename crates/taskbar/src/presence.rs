//! How the auto-hidden bar keeps out of sight between reveals.
//!
//! DWM drops the system backdrop or accent of a hidden window and builds it again only once the
//! window shows, a frame late: a bar hidden with `SWP_HIDEWINDOW` showed its first reveal frame
//! without its material. Windows' own auto-hidden taskbar never leaves `WS_VISIBLE` (it sits 2 px
//! on screen, drawing nothing there). This bar stays visible too, fully off its monitor and
//! cloaked while out of sight: DWM keeps composing a cloaked window, and a cloaked window shows
//! nothing and takes no input on a monitor below this one.

/// The window state of the bar at a slide position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    /// `WS_VISIBLE`.
    pub visible: bool,
    /// `DWMWA_CLOAK`.
    pub cloaked: bool,
}

/// The bar's state once the slide sits at `shown` (0 out of sight, 1 in place) on its way to
/// `want_shown`.
pub fn presence(autohide: bool, want_shown: bool, shown: f32) -> Presence {
    let out = autohide && !want_shown && shown <= 0.0;
    Presence { visible: true, cloaked: out }
}

/// A cloak change around one move of the bar: `before` runs ahead of the move, `after` once it
/// is done. None leaves the cloak as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CloakSteps {
    pub before: Option<bool>,
    pub after: Option<bool>,
}

/// The cloak changes that take the bar from `cloaked_now` to `next`.
pub fn cloak_steps(cloaked_now: bool, next: Presence) -> CloakSteps {
    match (cloaked_now, next.cloaked) {
        (true, false) => CloakSteps { before: Some(false), after: None },
        (false, true) => CloakSteps { before: None, after: Some(true) },
        _ => CloakSteps::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: Presence = Presence { visible: true, cloaked: false };
    const OUT: Presence = Presence { visible: true, cloaked: true };

    #[test]
    fn the_hidden_bar_stays_a_visible_window_cloaked() {
        // DWM drops the backdrop of a hidden window and builds it again a frame after it shows:
        // the bar never leaves WS_VISIBLE, as Windows' own auto-hidden taskbar.
        assert_eq!(presence(true, false, 0.0), OUT);
        for (want, shown) in [(true, 0.0), (true, 0.5), (true, 1.0), (false, 0.5), (false, 1.0)] {
            assert_eq!(presence(true, want, shown), SHOWN, "want {want} at {shown}");
        }
        assert_eq!(presence(false, true, 1.0), SHOWN);
        // Auto-hide just turned off while the bar was out of sight: it slides back in, uncloaked.
        assert_eq!(presence(false, true, 0.0), SHOWN);
    }

    #[test]
    fn a_reveal_uncloaks_before_the_bar_moves_in() {
        // The reveal starts out of sight: the first step already wants the bar shown.
        assert_eq!(cloak_steps(true, presence(true, true, 0.0)), CloakSteps { before: Some(false), after: None });
        // Hiding cloaks once the bar left the screen, never while it is still in view.
        assert_eq!(cloak_steps(false, presence(true, false, 0.2)), CloakSteps::default());
        assert_eq!(cloak_steps(false, presence(true, false, 0.0)), CloakSteps { before: None, after: Some(true) });
        assert_eq!(cloak_steps(true, presence(true, false, 0.0)), CloakSteps::default());
        assert_eq!(cloak_steps(false, presence(true, true, 0.6)), CloakSteps::default());
    }
}
