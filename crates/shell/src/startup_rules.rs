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

/// Smooth's program. Its bar takes the taskbar's place (`taskbar::smooth_starts_with_session`).
pub fn is_smooth(program: &str) -> bool {
    file_name(program).eq_ignore_ascii_case("smooth.exe")
}

/// The startup programs that draw what the desktop looks like, Smooth's bar and live wallpapers:
/// started before the others, which would each push them back by the time they take to start.
pub fn draws_the_desktop(program: &str) -> bool {
    const WALLPAPERS: [&str; 4] = ["frame-rust.exe", "lively.exe", "wallpaper32.exe", "wallpaper64.exe"];
    let name = file_name(program);
    is_smooth(program) || WALLPAPERS.iter().any(|wallpaper| name.eq_ignore_ascii_case(wallpaper))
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
