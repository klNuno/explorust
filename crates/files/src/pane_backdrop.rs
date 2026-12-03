//! How Windows' native panes (navigation tree, items view with its header, status bar) sit on
//! the Files window's backdrop, the way MicaBar shows File Explorer: one material across the
//! window. The frame extends over the whole client and the panes paint GDI black, which DWM
//! composes as transparent in an extended frame, so the backdrop shows under the list text.

/// The backdrop the Files window gets, as the panes need it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// Acrylic, Mica or Transparent drawn by DWM under the window.
    SeeThrough,
    /// Windows' own File Explorer: Mica under the chrome, the opaque dark items view.
    Windows,
    /// Transparency effects off or energy saver: the solid theme colour.
    Solid,
    /// Opaque black.
    Oled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneLook {
    /// `DwmExtendFrameIntoClientArea` over the whole client instead of the chrome only.
    pub whole_client: bool,
    /// The navigation tree's background (`TVM_SETBKCOLOR`), a COLORREF.
    pub tree: u32,
    /// The items view's background (`IVisualProperties::SetColor(VPCF_BACKGROUND)`), a COLORREF;
    /// `None` gives the view its theme colour back.
    pub view: Option<u32>,
}

/// File Explorer's dark navigation pane and items view (#191919).
pub const EXPLORER_DARK: u32 = 0x0019_1919;
/// GDI black: transparent where the frame extends, opaque black elsewhere.
pub const CLEAR: u32 = 0;

pub fn pane_look(backdrop: Backdrop) -> PaneLook {
    match backdrop {
        Backdrop::SeeThrough => PaneLook { whole_client: true, tree: CLEAR, view: Some(CLEAR) },
        Backdrop::Windows | Backdrop::Solid => PaneLook { whole_client: false, tree: EXPLORER_DARK, view: None },
        // Not extended: the same black is opaque.
        Backdrop::Oled => PaneLook { whole_client: false, tree: CLEAR, view: Some(CLEAR) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn see_through_materials_put_every_pane_on_the_window_backdrop() {
        let look = pane_look(Backdrop::SeeThrough);
        assert!(look.whole_client);
        assert_eq!((look.tree, look.view), (CLEAR, Some(CLEAR)));
    }

    #[test]
    fn windows_and_the_solid_fallback_keep_file_explorers_opaque_dark_panes() {
        for backdrop in [Backdrop::Windows, Backdrop::Solid] {
            let look = pane_look(backdrop);
            assert!(!look.whole_client, "{backdrop:?}");
            assert_eq!((look.tree, look.view), (EXPLORER_DARK, None));
        }
    }

    #[test]
    fn oled_panes_are_opaque_black_without_an_extended_frame() {
        let look = pane_look(Backdrop::Oled);
        assert!(!look.whole_client);
        assert_eq!((look.tree, look.view), (CLEAR, Some(CLEAR)));
    }
}
