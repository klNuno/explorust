//! Which process hosts Windows' apps (Settings, Store apps, quick settings) under explorust, and
//! what follows when its own host fails: Windows' `ShellAppRuntime.exe` first, Explorer after it.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppHost {
    /// explorust's own host, on twinui's private entry points.
    #[default]
    Own,
    /// Windows' `ShellAppRuntime.exe`, which explorust starts and ends.
    Windows,
}

/// Windows' own host, in System32. It registers the session's desktop window like Explorer does.
pub const WINDOWS_HOST: &str = "ShellAppRuntime.exe";

/// Passed to an explorust that must leave its own host out.
pub const WINDOWS_HOST_FLAG: &str = "--app-runtime";

/// How far explorust was when it stopped, or when the guard stopped it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Its taskbar and desktop were not up yet.
    Native,
    /// Its own host was starting, or opening the self-test app.
    OwnHost,
    /// Windows' host was starting, or opening the self-test app.
    WindowsHost,
    /// Everything had started.
    Running,
}

/// explorust's exit codes that name its own host (`shell/src/run.rs`).
const HOST_FAILED: u32 = 2;
const SELF_TEST_FAILED: u32 = 4;
/// Exit codes that name something else: a clean quit, another shell, a part's problem.
const NOT_THE_HOST: [u32; 3] = [0, 3, 6];

/// Whether explorust starts again with Windows' host before the session goes to Explorer. `code`
/// is its exit code, `None` when the guard ended it because the stage took too long. Windows' host
/// gets one try: an explorust that already used it never starts again here.
pub fn try_windows_host(host: AppHost, stage: Stage, code: Option<u32>) -> bool {
    if host == AppHost::Windows {
        return false;
    }
    match stage {
        // The host runs private code inside explorust: a crash or a hang while it starts is its.
        Stage::OwnHost => code.is_none_or(|code| !NOT_THE_HOST.contains(&code)),
        Stage::Native | Stage::Running => matches!(code, Some(HOST_FAILED | SELF_TEST_FAILED)),
        Stage::WindowsHost => false,
    }
}

/// The host of the next explorust in this session. A reload (an update, or asked for) tries
/// explorust's own again, like the next sign-in; a lost graphics device says nothing about it.
pub fn after_restart(host: AppHost, reload: bool) -> AppHost {
    if reload { AppHost::Own } else { host }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRASH: u32 = 0xC000_0005;

    #[test]
    fn a_failure_of_the_own_host_tries_windows_host_once() {
        for code in [Some(HOST_FAILED), Some(SELF_TEST_FAILED), Some(CRASH), None] {
            assert!(try_windows_host(AppHost::Own, Stage::OwnHost, code), "{code:?}");
            for stage in [Stage::Native, Stage::OwnHost, Stage::WindowsHost, Stage::Running] {
                assert!(!try_windows_host(AppHost::Windows, stage, code), "{stage:?} {code:?}");
            }
        }
    }

    #[test]
    fn a_host_that_ends_later_is_replaced_too() {
        assert!(try_windows_host(AppHost::Own, Stage::Running, Some(HOST_FAILED)));
        assert!(try_windows_host(AppHost::Own, Stage::Native, Some(HOST_FAILED)));
    }

    #[test]
    fn problems_that_are_not_the_hosts_still_go_to_explorer() {
        for stage in [Stage::Native, Stage::OwnHost, Stage::WindowsHost, Stage::Running] {
            for code in NOT_THE_HOST {
                assert!(!try_windows_host(AppHost::Own, stage, Some(code)), "{stage:?} {code}");
            }
        }
        // A crash or a silent taskbar outside the host's start: the runtime would not cure it.
        for stage in [Stage::Native, Stage::Running] {
            assert!(!try_windows_host(AppHost::Own, stage, Some(CRASH)));
            assert!(!try_windows_host(AppHost::Own, stage, None));
        }
    }

    #[test]
    fn windows_host_failing_in_place_goes_to_explorer() {
        for code in [Some(HOST_FAILED), Some(SELF_TEST_FAILED), Some(CRASH), None] {
            assert!(!try_windows_host(AppHost::Own, Stage::WindowsHost, code), "{code:?}");
        }
    }

    #[test]
    fn a_reload_goes_back_to_the_own_host_and_a_graphics_restart_does_not() {
        assert_eq!(after_restart(AppHost::Windows, true), AppHost::Own);
        assert_eq!(after_restart(AppHost::Windows, false), AppHost::Windows);
        assert_eq!(after_restart(AppHost::Own, false), AppHost::Own);
    }
}
