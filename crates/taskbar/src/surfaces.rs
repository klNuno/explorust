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

#[cfg(test)]
mod tests {
    use super::*;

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
