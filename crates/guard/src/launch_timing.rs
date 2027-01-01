//! Startup budgets shared by the guard and the shell. Each phase gets its own clock.

use std::io::{self, Read};
use std::time::Duration;

pub const FALLBACK_EVENT: &str = r"Local\explorust-guard-fallback";
pub const GRAPHICS_LOST: u32 = 7;
pub const RELOAD_EVENT: &str = r"Local\explorust-reload";

pub fn reload_preserves_files_event(pid: u32) -> String {
    format!(r"Local\explorust-reload-preserves-files-{pid}")
}

pub fn reload_postponed_event(pid: u32) -> String {
    format!(r"Local\explorust-reload-postponed-{pid}")
}

/// The build verdict addressed by shell PID, so setup need not know the guard's launch attempt.
pub fn build_verdict_event(pid: u32) -> String {
    format!(r"Local\explorust-build-verified-{pid}")
}
pub const REGISTRATION: Duration = Duration::from_secs(20);
pub const PARTS: Duration = Duration::from_secs(20);
pub const HOST: Duration = Duration::from_secs(100);
pub const SELF_TEST: Duration = Duration::from_secs(50);
/// One deadline, from the UWP host's start, for every PDB it fetches before it is ready, retries
/// of a network that is not up yet included; past it the shell goes on without the host. It gives
/// both required PDBs uwp-host's full 25 s try and leaves `HOST`'s last 40 s to the controller
/// (3 s measured), so neither `HOST` nor `SELF_TEST` (which starts once the host is up) grows.
pub const NETWORK_WAIT: Duration = Duration::from_secs(60);
/// From the start of Windows' `ShellAppRuntime.exe` until it takes apps (1 s measured).
pub const RUNTIME: Duration = Duration::from_secs(20);
/// What a host that must go gets on top: explorust's own before that start, or a runtime that
/// answered too late.
pub const RUNTIME_END: Duration = Duration::from_secs(5);
const HANDOFF: Duration = Duration::from_secs(5);

pub const NATIVE_BUDGET: Duration =
    Duration::from_secs(REGISTRATION.as_secs() + PARTS.as_secs() + HANDOFF.as_secs());
pub const IMMERSIVE_BUDGET: Duration =
    Duration::from_secs(HOST.as_secs() + PARTS.as_secs() + HANDOFF.as_secs());
pub const VERDICT_BUDGET: Duration = Duration::from_secs(SELF_TEST.as_secs() + HANDOFF.as_secs());
/// Windows' host in the place of explorust's: the end of that one, its start, the parts that wait
/// for a host, and an app shown.
pub const RUNTIME_BUDGET: Duration = Duration::from_secs(
    2 * RUNTIME_END.as_secs() + RUNTIME.as_secs() + PARTS.as_secs() + SELF_TEST.as_secs() + HANDOFF.as_secs(),
);

/// Whether explorust starts again in place after a lost graphics device or an end from outside:
/// `since_last` is the time since the last such start, which must have had time to finish.
pub fn may_restart(since_last: Option<Duration>) -> bool {
    since_last.is_none_or(|since| since >= NATIVE_BUDGET + IMMERSIVE_BUDGET)
}

/// Pre-stage shell versions send a single readiness signal after the whole startup.
pub fn legacy_budget(self_test: bool) -> Duration {
    Duration::from_secs(if self_test { 120 } else { 45 })
}

pub fn staged_event(ready: &str) -> String {
    format!("{ready}-staged")
}

pub fn native_event(ready: &str) -> String {
    format!("{ready}-native")
}

pub fn immersive_event(ready: &str) -> String {
    format!("{ready}-immersive")
}

/// Set by the shell instead of the immersive event when the UWP host's symbols could not be
/// fetched because the network is not up. The guard creates it; a shell that cannot open it
/// treats the outage as a host failure, like shells before it.
pub fn pending_event(ready: &str) -> String {
    format!("{ready}-symbols-pending")
}

/// Set by the shell instead of the immersive event when it goes on with Windows' app host
/// (`app_host`). The guard creates it; a shell that cannot open it treats a failure of its own
/// host like shells before it.
pub fn app_runtime_event(ready: &str) -> String {
    format!("{ready}-app-runtime")
}

/// Set by the shell, by PID like the build verdict, once it holds the session without a verdict on
/// this Windows build: its UWP host waits for the network, or Windows' own replaced it.
pub fn symbols_pending_pid_event(pid: u32) -> String {
    format!(r"Local\explorust-symbols-pending-{pid}")
}

/// What the switch makes of the new shell once its taskbar answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    /// The build verdict came: the switch is done.
    Verified,
    /// The UWP host waits for the network, or Windows' own replaced it: the switch is done, the
    /// build stays unverified.
    Unverified,
    /// Neither yet.
    NotYet,
}

pub fn switch_started(verdict: bool, symbols_pending: bool) -> Started {
    match (verdict, symbols_pending) {
        (true, _) => Started::Verified,
        (false, true) => Started::Unverified,
        (false, false) => Started::NotYet,
    }
}

/// How the immersive phase ended for the guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostOutcome {
    /// The UWP host is up.
    Immersive,
    /// The shell holds the session but its UWP host waits for the network to fetch symbols.
    SymbolsPendingNetwork,
    /// The shell's own UWP host failed: it is starting Windows' in its place.
    AppRuntime,
    /// None came within the immersive budget.
    NotReady,
}

/// What the guard does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    /// Wait for the build verdict, then record the build good when `record_good`.
    AwaitVerdict { record_good: bool },
    /// Keep explorust as the shell and record nothing, so the next logon runs the self-test again.
    Unverified,
    /// Wait until an app was shown through Windows' host, and record nothing: the build is
    /// unverified as long as the shell's own host fails on it.
    AwaitAppRuntime,
    /// The shell's own host failed: `app_host` says what comes next.
    Problem,
}

pub fn settle(outcome: HostOutcome, self_test: bool) -> Settle {
    match outcome {
        HostOutcome::Immersive => Settle::AwaitVerdict { record_good: self_test },
        // A network that is not up says nothing about the Windows build: no fallback, no verdict.
        HostOutcome::SymbolsPendingNetwork => Settle::Unverified,
        HostOutcome::AppRuntime => Settle::AwaitAppRuntime,
        HostOutcome::NotReady => Settle::Problem,
    }
}

pub const STARTUP_MARKER: &str = "RunStuffHasBeenRun";

pub fn startup_session_key(session: u32) -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{session}")
}

// The old guard already verified this build. Its single ready event starts its
// taskbar watchdog, while the shell still enforces its immersive deadline.
#[allow(dead_code)]
pub fn legacy_ready_at_native(guarded: bool, staged: bool, self_test: bool) -> bool {
    guarded && !staged && !self_test
}

pub const STAGED_FLAG: &str = "--staged-ready";

/// The explicit-only releases had neither version metadata nor a capability query.
/// Identify those builds by their phase diagnostics, which survive release stripping.
/// The CLI flag itself can compile into several separate machine instructions.
pub fn needs_staged_flag(mut image: impl Read) -> io::Result<bool> {
    const PHASE: &[u8] = b"immersive ready";
    const OFFER: &[u8] = b"staged readiness negotiation";
    let mut buffer = [0u8; 32 * 1024];
    let mut phased = false;
    let mut kept = 0;
    loop {
        let bytes = image.read(&mut buffer[kept..])?;
        if bytes == 0 {
            return Ok(phased);
        }
        let end = bytes + kept;
        let chunk = &buffer[..end];
        if chunk.windows(OFFER.len()).any(|bytes| bytes == OFFER) {
            return Ok(false);
        }
        phased |= chunk.windows(PHASE.len()).any(|bytes| bytes == PHASE);
        kept = end.min(OFFER.len() - 1);
        buffer.copy_within(end - kept..end, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_end_right_after_a_restart_is_not_started_again() {
        assert!(may_restart(None));
        assert!(!may_restart(Some(Duration::from_secs(20))));
        assert!(!may_restart(Some(NATIVE_BUDGET + IMMERSIVE_BUDGET - Duration::from_secs(1))));
        assert!(may_restart(Some(NATIVE_BUDGET + IMMERSIVE_BUDGET)));
    }

    #[test]
    fn only_pre_stage_guards_on_a_verified_build_get_the_native_ready_signal() {
        assert!(legacy_ready_at_native(true, false, false));
        assert!(!legacy_ready_at_native(true, false, true));
        assert!(!legacy_ready_at_native(true, true, false));
        assert!(!legacy_ready_at_native(false, false, false));
    }

    #[test]
    fn symbols_pending_network_keeps_the_shell_and_leaves_the_build_unverified() {
        assert_eq!(settle(HostOutcome::SymbolsPendingNetwork, true), Settle::Unverified);
        assert_eq!(settle(HostOutcome::SymbolsPendingNetwork, false), Settle::Unverified);
        assert_eq!(settle(HostOutcome::Immersive, true), Settle::AwaitVerdict { record_good: true });
        assert_eq!(settle(HostOutcome::Immersive, false), Settle::AwaitVerdict { record_good: false });
        assert_eq!(settle(HostOutcome::NotReady, true), Settle::Problem);
    }

    #[test]
    fn windows_host_never_makes_the_build_good() {
        assert_eq!(settle(HostOutcome::AppRuntime, true), Settle::AwaitAppRuntime);
        assert_eq!(settle(HostOutcome::AppRuntime, false), Settle::AwaitAppRuntime);
    }

    #[test]
    fn the_guard_waits_longer_than_the_shell_for_windows_host() {
        assert!(RUNTIME_BUDGET > RUNTIME_END * 2 + RUNTIME + PARTS + SELF_TEST);
    }

    #[test]
    fn the_download_deadline_fits_two_full_downloads_inside_the_host_budget() {
        // One deadline covers every PDB fetched before the host is ready. It still gives both
        // required PDBs uwp-host's full 25 s try, and leaves HOST room to start the controller.
        let download = Duration::from_secs(25);
        let controller = Duration::from_secs(30);
        assert!(NETWORK_WAIT >= download * 2, "{NETWORK_WAIT:?}");
        assert!(NETWORK_WAIT + controller <= HOST, "{NETWORK_WAIT:?} {HOST:?}");
    }

    #[test]
    fn a_switch_keeps_a_shell_whose_host_waits_for_the_network() {
        assert_eq!(switch_started(false, true), Started::Unverified);
        assert_eq!(switch_started(true, false), Started::Verified);
        assert_eq!(switch_started(true, true), Started::Verified);
        assert_eq!(switch_started(false, false), Started::NotYet);
    }

    #[test]
    fn distinguishes_explicit_only_images_even_across_reads() {
        let mut image = vec![0; 32 * 1024 - 4];
        image.extend_from_slice(b"immersive read");
        assert!(!needs_staged_flag(image.as_slice()).unwrap());
        image.extend_from_slice(b"y");
        assert!(needs_staged_flag(image.as_slice()).unwrap());
        image.extend_from_slice(b"staged readiness negotiation");
        assert!(!needs_staged_flag(image.as_slice()).unwrap());
    }
}
