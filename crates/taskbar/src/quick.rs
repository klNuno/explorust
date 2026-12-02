//! Who opens Windows' quick settings on a click of the network, volume or battery icons: the
//! notify part when it says it handled the bus command, else Win+A, which Windows' own host
//! (ShellHost's ControlCenter) answers without explorer. Win+A is sent by explorust-keys.exe when
//! it takes the request, else by the shell itself. Plain logic, tested on any OS.

/// The notify part's reply to `bus::Command::QuickSettings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It opened the panel.
    Handled,
    /// It runs but does not open this panel.
    Declined,
    /// No command window, a hung one, or the send failed.
    NoAnswer,
}

/// Reads the result of a sent bus command: `None` when the send failed or timed out.
pub fn answer(sent: Option<isize>) -> Answer {
    match sent {
        None => Answer::NoAnswer,
        Some(0) => Answer::Declined,
        Some(_) => Answer::Handled,
    }
}

/// True when the taskbar must send Win+A itself.
pub fn needs_win_a(a: Answer) -> bool {
    a != Answer::Handled
}

/// Who sends Win+A once notify did not handle the click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Notify opened the panel; nothing to send.
    Notify,
    /// explorust-keys.exe took the Win+A request over its pipe.
    KeysHost,
    /// The shell sends Win+A itself.
    Local,
}

/// Picks who sends Win+A. `keys_host` hands the request to explorust-keys.exe and says whether it
/// took it: its UI access gets the keys past UIPI when an elevated window is in front, where the
/// medium-integrity shell's SendInput is dropped.
pub fn route(a: Answer, keys_host: impl FnOnce() -> bool) -> Route {
    if !needs_win_a(a) {
        Route::Notify
    } else if keys_host() {
        Route::KeysHost
    } else {
        Route::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_a_goes_through_the_keys_host_and_stays_local_only_without_it() {
        assert_eq!(route(answer(Some(0)), || true), Route::KeysHost, "declined, keys host took it");
        assert_eq!(route(answer(None), || true), Route::KeysHost, "no notify, keys host took it");
        assert_eq!(route(answer(Some(0)), || false), Route::Local, "no keys host");
        assert_eq!(route(answer(Some(1)), || unreachable!("handled: no Win+A")), Route::Notify);
    }

    #[test]
    fn quick_settings_falls_back_to_win_a_unless_notify_handled_it() {
        assert!(!needs_win_a(answer(Some(1))), "handled");
        assert!(needs_win_a(answer(Some(0))), "declined");
        assert!(needs_win_a(answer(None)), "no answer");
    }
}
