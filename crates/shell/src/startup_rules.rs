//! StartupApproved states and the documented RunOnce name prefixes.

pub fn disabled(record: &[u8]) -> bool {
    matches!(
        record
            .get(..4)
            .and_then(|p| p.try_into().ok())
            .map(u32::from_le_bytes),
        Some(3 | 7)
    )
}

pub fn run_once_flags(name: &[u16]) -> (bool, bool) {
    let mut deferred = false;
    let mut safe_mode = false;
    for &unit in name {
        match unit {
            33 => deferred = true,  // !
            42 => safe_mode = true, // *
            _ => break,
        }
    }
    (deferred, safe_mode)
}

pub fn same_value(snapshot: (u32, &[u16]), current: (u32, &[u16])) -> bool {
    snapshot == current
}

const SMOOTH: &str = "smooth.exe";
const WALLPAPERS: [&str; 4] = ["frame-rust.exe", "lively.exe", "wallpaper32.exe", "wallpaper64.exe"];

/// Smooth's program. Its bar takes the taskbar's place (`taskbar::smooth_starts_with_session`).
pub fn is_smooth(program: &str) -> bool {
    file_name(program).eq_ignore_ascii_case(SMOOTH)
}

/// The startup programs that draw what the desktop looks like, Smooth's bar and live wallpapers:
/// started before the others, which would each push them back by the time they take to start.
pub fn draws_the_desktop(program: &str) -> bool {
    let name = file_name(program);
    is_smooth(program) || WALLPAPERS.iter().any(|wallpaper| name.eq_ignore_ascii_case(wallpaper))
}

/// Whether the text of `command` holds the name of one of them, wherever it is: all others can be
/// left aside without a look at their files.
pub fn names_a_desktop_program(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    WALLPAPERS.iter().chain([&SMOOTH]).any(|name| command.contains(name))
}

fn file_name(program: &str) -> &str {
    program.rsplit(['\\', '/']).next().unwrap_or(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_that_draw_the_desktop_start_first() {
        for first in [r"C:\Tools\Smooth\smooth.exe", "SMOOTH.EXE", r"D:\frame-rust\Frame-Rust.exe", "C:/wallpaper_engine/wallpaper64.exe"] {
            assert!(draws_the_desktop(first), "{first}");
        }
        for later in [r"C:\smooth.exe\discord.exe", "smooth-setup.exe", "", r"C:\Program Files\frame-rust\"] {
            assert!(!draws_the_desktop(later), "{later}");
        }
        assert!(is_smooth(r"C:\Tools\Smooth.exe"));
        assert!(!is_smooth(r"D:\frame-rust\frame-rust.exe"));
    }

    #[test]
    fn a_command_is_read_before_any_look_at_its_files() {
        for looked_up in [r"C:\Program Files\Smooth\Smooth.exe --tray", r#""D:\frame-rust\frame-rust.exe""#, "lively.exe"] {
            assert!(names_a_desktop_program(looked_up), "{looked_up}");
        }
        for left_aside in [r"\\nas\tools\sync agent.exe --start", r"C:\Program Files\Discord\Update.exe", ""] {
            assert!(!names_a_desktop_program(left_aside), "{left_aside}");
        }
    }

    #[test]
    fn approval_records_distinguish_both_disabled_states_from_enabled() {
        assert!(!disabled(&2u32.to_le_bytes()));
        assert!(!disabled(&6u32.to_le_bytes()));
        assert!(disabled(&3u32.to_le_bytes()));
        assert!(disabled(&7u32.to_le_bytes()));
        assert!(!disabled(&[3]));
    }

    #[test]
    fn run_once_prefixes_can_appear_together_in_either_order() {
        for name in ["!*example", "*!example"] {
            assert_eq!(
                run_once_flags(&name.encode_utf16().collect::<Vec<_>>()),
                (true, true)
            );
        }
        assert_eq!(run_once_flags(&[33]), (true, false));
        assert_eq!(run_once_flags(&[42]), (false, true));
        assert_eq!(run_once_flags(&[65, 33, 42]), (false, false));
    }

    #[test]
    fn run_once_preserves_a_replacement_with_different_data_or_type() {
        assert!(same_value((1, &[42, 0]), (1, &[42, 0])));
        assert!(!same_value((1, &[42, 0]), (1, &[24, 0])));
        assert!(!same_value((1, &[42, 0]), (2, &[42, 0])));
        assert!(!same_value((1, &[42, 0]), (1, &[42])));
    }
}
