//! Shell surfaces that keep an auto-hidden taskbar shown while they are in front, as Windows 11
//! does: Start and its search (explorust's own window), quick settings (ShellHost's
//! ControlCenterWindow) and the notification center (a CoreWindow of ShellExperienceHost or
//! ShellHost). Plain logic, tested on any OS.

/// explorust's Start menu, which also hosts search (Win+S).
pub const START_CLASS: &str = "explorust.start.menu";

/// True when a foreground window of `class`, from the image named `exe` (file name only), keeps
/// the auto-hidden bar shown.
pub fn holds_bar(class: &str, exe: &str) -> bool {
    const HOSTS: [&str; 4] = ["ShellExperienceHost.exe", "ShellHost.exe", "SearchHost.exe", "StartMenuExperienceHost.exe"];
    match class {
        START_CLASS | "ControlCenterWindow" => true,
        "Windows.UI.Core.CoreWindow" => HOSTS.iter().any(|h| h.eq_ignore_ascii_case(exe)),
        _ => false,
    }
}

/// True for the notification center's window, of `class` and from the image named `exe`.
pub fn is_center(class: &str, exe: &str) -> bool {
    class == "Windows.UI.Core.CoreWindow" && ["ShellExperienceHost.exe", "ShellHost.exe"].iter().any(|h| h.eq_ignore_ascii_case(exe))
}

/// The shell surface that holds the bar: the current foreground when it is one. `current` is
/// None while the foreground reads null; only then does the window a foreground event named
/// count (quick settings can take the foreground before GetForegroundWindow reports it). A late
/// event never outvotes a real foreground.
pub fn surface_window<H: Copy>(event: Option<H>, current: Option<H>, holds: impl Fn(H) -> bool) -> Option<H> {
    match current {
        Some(h) => holds(h).then_some(h),
        None => event.filter(|&h| holds(h)),
    }
}

/// Whether a shell surface in front reveals the auto-hidden bar. `fullscreen` is the bar's cached
/// state; `refresh` reads the current foreground's fullscreen state and stores it. The shell's own
/// windows (Start, search) never pass through the foreground refresh, so a cached "fullscreen"
/// can describe the app Start just opened over.
pub fn reveal(autohide: bool, shown: bool, holds: bool, fullscreen: bool, refresh: impl FnOnce() -> bool) -> bool {
    if !autohide || shown || !holds {
        return false;
    }
    !fullscreen || !refresh()
}

/// The window that comes back in front when a panel closes: the one before it when it is still
/// shown, else the first shown one of `top` (front to back), else the desktop.
pub fn back_to<H: Copy>(before: H, top: impl IntoIterator<Item = H>, desktop: H, shown: impl Fn(H) -> bool) -> Option<H> {
    std::iter::once(before).chain(top).chain(std::iter::once(desktop)).find(|&h| shown(h))
}

/// Whether the window that takes the place of a panel in front got there without the user: Windows
/// gives the front to the last UWP window when the notification center closes. `closed`: by Escape
/// or the clock. Else a click on that window comes while the panel still shows, and a click in the
/// panel opens an app.
pub fn handed_over(uwp: bool, closed: bool, panel_shown: bool, clicked_in_panel: bool) -> bool {
    uwp && (closed || !panel_shown && !clicked_in_panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_own_pick_is_taken_back() {
        assert!(handed_over(true, true, true, true), "Escape, with the pointer anywhere");
        assert!(handed_over(true, false, false, false), "a click on an empty place");
        assert!(!handed_over(true, false, true, false), "a click on the UWP window");
        assert!(!handed_over(true, false, false, true), "a click on a notification");
        assert!(!handed_over(false, true, false, false), "a window Windows did not pick");
    }

    #[test]
    fn a_closed_panel_gives_the_front_back() {
        let shown = |live: &'static [u32]| move |h: u32| live.contains(&h);
        assert_eq!(back_to(5, [3, 4], 9, shown(&[3, 4, 5, 9])), Some(5), "the window before the panel");
        assert_eq!(back_to(5, [3, 4], 9, shown(&[4, 9])), Some(4), "closed or minimized meanwhile: the top one");
        assert_eq!(back_to(9, [3], 9, shown(&[3, 9])), Some(9), "the desktop was in front");
        assert_eq!(back_to(0, [], 9, shown(&[9])), Some(9));
        assert_eq!(back_to(0, [], 9, shown(&[])), None);
    }

    #[test]
    fn start_over_a_fullscreen_app_reads_the_current_foreground() {
        let mut probed = false;
        assert!(reveal(true, false, true, true, || { probed = true; false }), "stale fullscreen state kept the bar hidden");
        assert!(probed);
        assert!(!reveal(true, false, true, true, || true), "still fullscreen");
        let mut probed = false;
        assert!(!reveal(true, false, false, true, || { probed = true; false }), "not a shell surface");
        assert!(!reveal(false, false, true, false, || false), "auto-hide off");
        assert!(!reveal(true, true, true, false, || false), "already shown");
        assert!(!probed, "no fullscreen scan for an app window");
        assert!(reveal(true, false, true, false, || unreachable!("no scan when the cache says windowed")));
    }

    #[test]
    fn quick_settings_named_by_the_foreground_event_holds_the_bar_while_the_foreground_reads_null() {
        let holds = |h: u32| h == 7;
        assert_eq!(surface_window(Some(7), None, holds), Some(7), "Win+A left the bar hidden");
        assert_eq!(surface_window(None, Some(7), holds), Some(7));
        assert_eq!(surface_window(Some(3), Some(7), holds), Some(7), "an app event, Start in front");
        assert_eq!(surface_window(Some(3), None, holds), None);
        // A late event for a panel that is still visible behind a new fullscreen app.
        assert_eq!(surface_window(Some(7), Some(8), holds), None, "a stale panel event raised the bar");
    }

    #[test]
    fn start_search_and_windows_panels_hold_the_bar() {
        assert!(holds_bar(START_CLASS, "explorust.exe"));
        assert!(holds_bar("ControlCenterWindow", "ShellHost.exe"));
        assert!(holds_bar("Windows.UI.Core.CoreWindow", "ShellExperienceHost.exe"));
        assert!(holds_bar("Windows.UI.Core.CoreWindow", "shellhost.exe"));
        assert!(holds_bar("Windows.UI.Core.CoreWindow", "SearchHost.exe"));
        assert!(holds_bar("Windows.UI.Core.CoreWindow", "StartMenuExperienceHost.exe"));
    }

    #[test]
    fn only_the_notification_center_is_taken_for_it() {
        assert!(is_center("Windows.UI.Core.CoreWindow", "ShellExperienceHost.exe"));
        assert!(is_center("Windows.UI.Core.CoreWindow", "shellhost.exe"));
        assert!(!is_center(START_CLASS, "explorust.exe"), "Start opened right after a click on the clock was moved");
        assert!(!is_center("ControlCenterWindow", "ShellHost.exe"), "quick settings");
        assert!(!is_center("Windows.UI.Core.CoreWindow", "SearchHost.exe"));
    }

    #[test]
    fn apps_do_not_hold_the_bar() {
        assert!(!holds_bar("Notepad", "notepad.exe"));
        assert!(!holds_bar("Windows.UI.Core.CoreWindow", "CalculatorApp.exe"));
        assert!(!holds_bar("ApplicationFrameWindow", "ApplicationFrameHost.exe"));
        assert!(!holds_bar("explorust.FilesWindow", "explorust.exe"));
    }
}
