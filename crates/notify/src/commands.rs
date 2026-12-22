//! Which bus commands this part answers. A sender that needs the panel open (the taskbar's
//! quick settings icons) reads the reply: 1 when the part opens it, 0 when it declines, so the
//! sender can fall back. Plain logic, tested on any OS.

/// True for the panel `win::panel` opens; quick settings stays with Windows' own Win+A host.
pub fn answers(cmd: bus::Command) -> bool {
    matches!(cmd, bus::Command::NotificationCenter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_notification_center_is_answered() {
        assert!(!answers(bus::Command::QuickSettings));
        assert!(answers(bus::Command::NotificationCenter));
        assert!(!answers(bus::Command::ClipboardHistory));
        assert!(!answers(bus::Command::EmojiPanel));
    }
}
