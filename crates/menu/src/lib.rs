//! The Windows 11 context menu for the parts that host a shell view (Files, the desktop).
//!
//! The data is Windows' own: the view's `IContextMenu` (selection or background) fills an HMENU
//! with `QueryContextMenu`, which is read item by item (text, verb, state, bitmap, submenus filled
//! through `IContextMenu3::HandleMenuMsg2`). The menu is drawn as Windows 11 draws it: a top row
//! of icon buttons (cut, copy, rename, share, delete), items with Segoe Fluent Icons glyphs and
//! shortcuts, submenus, `Show more options` (the classic menu of the same HMENU), rounded corners,
//! the DWM shadow and acrylic, Direct2D through `crates/render`. A command runs through
//! `InvokeCommand` with its id, the point and the modifier keys.
//!
//! A part calls [`hook`] with each shell view it creates: right-click, the menu key and
//! Shift+F10 on that view then show this menu instead of the classic one.

pub mod base;
pub mod keys;
pub mod model;
pub use model::CommandItem;

#[cfg(target_os = "windows")]
mod win;

#[cfg(target_os = "windows")]
pub use win::{
    Compress, OwnerRoute, TrackingTip, hook, hook_for_owner, invoke, new_item, new_menu, prewarm, show, show_for_branch, track_at, track_command_bar, track_commands, track_commands_from_keyboard, verb,
};

/// The verbs the window that shows the menu may answer itself, before any handler runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerVerb {
    Cut,
    Copy,
    Paste,
    Open,
    /// `model::with_new_tab` adds its row.
    NewTab,
    /// `model::for_branch` adds its row.
    Branch,
    Rename,
}

impl OwnerVerb {
    pub fn from_canonical(verb: &str) -> Option<Self> {
        [
            ("cut", Self::Cut),
            ("copy", Self::Copy),
            ("paste", Self::Paste),
            ("open", Self::Open),
            (model::NEW_TAB, Self::NewTab),
            (model::BRANCH, Self::Branch),
            ("rename", Self::Rename),
        ]
            .into_iter()
            .find_map(|(name, command)| name.eq_ignore_ascii_case(verb).then_some(command))
    }
}

#[cfg(test)]
mod tests {
    use super::OwnerVerb;

    #[test]
    fn only_canonical_verbs_are_routed() {
        assert_eq!(OwnerVerb::from_canonical("cut"), Some(OwnerVerb::Cut));
        assert_eq!(OwnerVerb::from_canonical("COPY"), Some(OwnerVerb::Copy));
        assert_eq!(OwnerVerb::from_canonical("Paste"), Some(OwnerVerb::Paste));
        assert_eq!(OwnerVerb::from_canonical("opennewtab"), Some(OwnerVerb::NewTab));
        assert_eq!(OwnerVerb::from_canonical("open"), Some(OwnerVerb::Open));
        assert_eq!(OwnerVerb::from_canonical("rename"), Some(OwnerVerb::Rename));
        for native in ["", "opennewwindow", "openas", "pastelink", "copyaspath", "Copy as path", "sendto"] {
            assert_eq!(OwnerVerb::from_canonical(native), None);
        }
    }
}
