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

/// The shell surface that holds the bar: the window a foreground event named when it is one
/// (quick settings can take the foreground while the current foreground still reads null), else
/// the current foreground when it is one.
pub fn surface_window<H: Copy>(event: Option<H>, current: H, holds: impl Fn(H) -> bool) -> Option<H> {
    event.filter(|&h| holds(h)).or_else(|| holds(current).then_some(current))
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(surface_window(Some(7), 0, holds), Some(7), "Win+A left the bar hidden");
        assert_eq!(surface_window(None, 7, holds), Some(7));
        assert_eq!(surface_window(Some(3), 7, holds), Some(7), "an app event, Start in front");
        assert_eq!(surface_window(Some(3), 0, holds), None);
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
    fn apps_do_not_hold_the_bar() {
        assert!(!holds_bar("Notepad", "notepad.exe"));
        assert!(!holds_bar("Windows.UI.Core.CoreWindow", "CalculatorApp.exe"));
        assert!(!holds_bar("ApplicationFrameWindow", "ApplicationFrameHost.exe"));
        assert!(!holds_bar("explorust.FilesWindow", "explorust.exe"));
    }
}
