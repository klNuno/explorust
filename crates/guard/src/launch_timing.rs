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
/// How long the UWP host's symbol fetch keeps retrying a network that is not up yet before the
/// shell goes on without the host. Taken from `HOST`, the shell's wait for the host's answer.
/// It ends with a try that can take uwp-host's 25 s download limit, and the second PDB after it
/// as much again: 40 + 25 + 25 s stay inside `HOST`'s 100 s, so neither `HOST` nor `SELF_TEST`
/// (the Calculator check, which starts only once the host is up) needs to grow.
pub const NETWORK_WAIT: Duration = Duration::from_secs(40);
const HANDOFF: Duration = Duration::from_secs(5);

pub const NATIVE_BUDGET: Duration =
    Duration::from_secs(REGISTRATION.as_secs() + PARTS.as_secs() + HANDOFF.as_secs());
pub const IMMERSIVE_BUDGET: Duration =
    Duration::from_secs(HOST.as_secs() + PARTS.as_secs() + HANDOFF.as_secs());
pub const VERDICT_BUDGET: Duration = Duration::from_secs(SELF_TEST.as_secs() + HANDOFF.as_secs());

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

/// How the immersive phase ended for the guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostOutcome {
    /// The UWP host is up.
    Immersive,
    /// The shell holds the session but its UWP host waits for the network to fetch symbols.
    SymbolsPendingNetwork,
    /// Neither came within the immersive budget.
    NotReady,
}

/// What the guard does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    /// Wait for the build verdict, then record the build good when `record_good`.
    AwaitVerdict { record_good: bool },
    /// Keep explorust as the shell and record nothing, so the next logon runs the self-test again.
    Unverified,
    /// Start explorer.exe and tell the user.
    Problem,
}

pub fn settle(outcome: HostOutcome, self_test: bool) -> Settle {
    match outcome {
        HostOutcome::Immersive => Settle::AwaitVerdict { record_good: self_test },
        // A network that is not up says nothing about the Windows build: no fallback, no verdict.
        HostOutcome::SymbolsPendingNetwork => Settle::Unverified,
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
    fn the_network_wait_leaves_the_host_budget_room_for_two_downloads() {
        // uwp-host's per-download limit; the wait ends with a try that can still take that long,
        // and the PDB that follows it needs as much again.
        let download = Duration::from_secs(25);
        assert!(NETWORK_WAIT + download * 2 < HOST, "{NETWORK_WAIT:?} {HOST:?}");
        assert!(!NETWORK_WAIT.is_zero());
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
