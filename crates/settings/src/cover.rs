//! While Smooth runs over explorust, the pages whose place it takes are drawn with less ink. All
//! their controls still work, for when it quits, and those that change something meanwhile keep
//! their full ink.

use crate::options::{END_TASK, RECENT};
use crate::view::{Action, Page};
use bus::yielded::{ALT_TAB, BAR_ASIDE, WIN_TAP};
use render::style::Part;

/// The ink of a covered page in the list, and of a control on that page.
pub const IN_LIST: f32 = 0.4;
pub const ON_PAGE: f32 = 0.45;

/// Whether Smooth takes the place of `page`. `yielded`: what the taskbar says it leaves to it
/// ([`bus::yielded`]).
pub fn covered(page: Page, yielded: u32) -> bool {
    let place = match page {
        Page::Surface(Part::Taskbar) => BAR_ASIDE,
        // Without its bar our Start button is still there.
        Page::Surface(Part::Start) => BAR_ASIDE | WIN_TAP,
        Page::Surface(Part::Switcher) => ALT_TAB,
        _ => return false,
    };
    yielded & place == place
}

/// Whether a control of a covered page changes something while Smooth runs: Start's look is also
/// the one of the emoji and clipboard panels, Win+Alt+1 to 9 opens the jump lists of a bar out of
/// sight, and a look given to every surface reaches those Smooth leaves alone.
pub fn still_acts(control: Action) -> bool {
    match control {
        Action::Material(part, _) | Action::Opacity(part) | Action::Reset(part) => part == Part::Start,
        Action::Switch(row) | Action::Pick(row, _) => matches!(row, RECENT | END_TASK),
        _ => true,
    }
}

/// The ink of something whose place is taken: `least` of it, all of it once `lit` by the pointer
/// or the keyboard. `cover` goes from 0 to 1 as Smooth takes the place.
pub fn ink(least: f32, cover: f32, lit: f32) -> f32 {
    1.0 - (1.0 - least) * cover * (1.0 - lit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{ALIGN, EACH_APP};
    use bus::yielded::{CLIPBOARD, NOTIFICATIONS, WIN_CHORDS};
    use render::style::Material;

    fn covered_pages(yielded: u32) -> Vec<Page> {
        Page::ALL.into_iter().filter(|&page| covered(page, yielded)).collect()
    }

    #[test]
    fn each_page_follows_what_takes_its_place_and_the_others_never_fade() {
        assert_eq!(covered_pages(0), []);
        assert_eq!(covered_pages(BAR_ASIDE), [Page::Surface(Part::Taskbar)]);
        assert_eq!(covered_pages(WIN_TAP), []);
        assert_eq!(covered_pages(BAR_ASIDE | WIN_TAP), [Page::Surface(Part::Taskbar), Page::Surface(Part::Start)]);
        assert_eq!(covered_pages(ALT_TAB), [Page::Surface(Part::Switcher)]);
        // A game takes and gives back these: no page changes for it.
        assert_eq!(covered_pages(WIN_CHORDS | NOTIFICATIONS | CLIPBOARD), []);
        assert_eq!(covered_pages(u32::MAX).len(), 3);
    }

    #[test]
    fn what_smooth_does_not_replace_keeps_its_ink() {
        for row in [RECENT, END_TASK] {
            assert!(still_acts(Action::Switch(row)));
        }
        for row in (ALIGN..=EACH_APP).filter(|row| ![RECENT, END_TASK].contains(row)) {
            assert!(!still_acts(Action::Switch(row)) && !still_acts(Action::Pick(row, 0)), "row {row}");
        }
        for (part, acts) in [(Part::Taskbar, false), (Part::Switcher, false), (Part::Start, true)] {
            for control in [Action::Material(part, Material::Mica), Action::Opacity(part), Action::Reset(part)] {
                assert_eq!(still_acts(control), acts, "{control:?}");
            }
            assert!(still_acts(Action::Everywhere(part)));
        }
        assert!(still_acts(Action::Undo));
    }

    #[test]
    fn the_ink_comes_back_under_the_pointer_and_when_smooth_quits() {
        assert_eq!(ink(IN_LIST, 0.0, 0.0), 1.0);
        assert_eq!(ink(IN_LIST, 1.0, 1.0), 1.0);
        assert!((ink(IN_LIST, 1.0, 0.0) - 0.4).abs() < 1e-6 && (ink(ON_PAGE, 1.0, 0.0) - 0.45).abs() < 1e-6);
        let half = ink(ON_PAGE, 0.5, 0.0);
        assert!(half > ON_PAGE && half < 1.0);
    }
}
