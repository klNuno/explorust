//! Who opens Windows' quick settings on a click of the network, volume or battery icons: the
//! notify part when it says it handled the bus command, else Win+A, which Windows' own host
//! (ShellHost's ControlCenter) answers without explorer. Plain logic, tested on any OS.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_settings_falls_back_to_win_a_unless_notify_handled_it() {
        assert!(!needs_win_a(answer(Some(1))), "handled");
        assert!(needs_win_a(answer(Some(0))), "declined");
        assert!(needs_win_a(answer(None)), "no answer");
    }
}
