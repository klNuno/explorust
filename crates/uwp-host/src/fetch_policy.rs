//! explorust: whether a failed symbol download says something about this Windows build or only
//! about the network, and how long to wait before the next try. No Windows calls here, so the
//! rules are unit-tested on any host: `rustc --edition 2024 --test crates/uwp-host/src/fetch_policy.rs`.
//!
//! Right after a sign-in the network is often not up yet: DNS answers WSANO_DATA (11004) for a few
//! seconds. That is no verdict on the build. Only a definite answer is: the symbol server saying
//! it has no such PDB (404), or a PDB whose identity or symbols do not match.

use std::io::ErrorKind;
use std::time::Duration;

/// What went wrong with one download attempt, reduced to what the decision needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The server answered with this HTTP status.
    Status(u16),
    /// A socket or DNS error, with the OS code when there is one (WSA codes on Windows).
    Io { kind: ErrorKind, os: Option<i32> },
    /// A connect, resolve or read deadline passed.
    Timeout,
    /// The name resolved to no address.
    HostNotFound,
    /// No connection could be made, reason unknown.
    ConnectionFailed,
    /// Anything else: TLS, protocol, a PDB that does not match, the local disk.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// The network is not there yet or the server hiccupped: try again.
    Transient,
    /// A real answer about this PDB: stop.
    Definite,
}

pub fn classify(failure: Failure) -> Class {
    let transient = match failure {
        Failure::Status(status) => status >= 500 || status == 408 || status == 429,
        Failure::Io { kind, os } => os.is_some_and(network_code) || matches!(
            kind,
            ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::NotConnected
                | ErrorKind::NetworkUnreachable
                | ErrorKind::HostUnreachable
                | ErrorKind::NetworkDown
                | ErrorKind::AddrNotAvailable
                | ErrorKind::TimedOut
                | ErrorKind::UnexpectedEof
                | ErrorKind::BrokenPipe
                | ErrorKind::Interrupted
                | ErrorKind::WouldBlock
        ),
        Failure::Timeout | Failure::HostNotFound | Failure::ConnectionFailed => true,
        Failure::Other => false,
    };
    if transient { Class::Transient } else { Class::Definite }
}

/// Winsock codes of a network that is not there (yet): DNS (11001 host not found, 11002 try
/// again, 11003 no recovery, 11004 no data), and the socket ones std does not map to a kind.
fn network_code(code: i32) -> bool {
    matches!(code, 11001..=11004 | 10050..=10054 | 10057 | 10060 | 10061 | 10064 | 10065 | 10091)
}

const FIRST_RETRY: Duration = Duration::from_secs(1);
const RETRY_CAP: Duration = Duration::from_secs(5);
const BACKGROUND_CAP: Duration = Duration::from_secs(30);

fn doubling(attempt: u32, first: Duration, cap: Duration) -> Duration {
    first.saturating_mul(1u32 << attempt.saturating_sub(1).min(16)).min(cap)
}

/// The wait before try `attempt + 1` (`attempt` counts from 1) of an outage that has lasted
/// `outage` so far, or `None` once `window` is used up.
pub fn retry_after(attempt: u32, outage: Duration, window: Duration) -> Option<Duration> {
    let left = window.checked_sub(outage).filter(|left| !left.is_zero())?;
    Some(doubling(attempt, FIRST_RETRY, RETRY_CAP).min(left))
}

/// After the startup window, the shell runs without its UWP host and keeps trying in the
/// background: the wait before try `attempt + 1`.
pub fn background_after(attempt: u32) -> Duration {
    doubling(attempt, FIRST_RETRY * 2, BACKGROUND_CAP)
}

/// Whether background try `attempt` goes to the log: the first few, then one in ten, so a PC
/// that stays offline for hours does not fill it.
pub fn logs_background(attempt: u32) -> bool {
    attempt <= 5 || attempt % 10 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io(kind: ErrorKind, os: Option<i32>) -> Failure {
        Failure::Io { kind, os }
    }

    #[test]
    fn dns_not_ready_at_logon_is_transient() {
        // The logon that cost an install: `io: (os error 11004)` after 23 ms.
        assert_eq!(classify(io(ErrorKind::Other, Some(11004))), Class::Transient);
        for code in [11001, 11002, 11003] {
            assert_eq!(classify(io(ErrorKind::Other, Some(code))), Class::Transient, "{code}");
        }
        assert_eq!(classify(Failure::HostNotFound), Class::Transient);
    }

    #[test]
    fn no_route_refused_reset_and_timeouts_are_transient() {
        for kind in [
            ErrorKind::ConnectionRefused,
            ErrorKind::ConnectionReset,
            ErrorKind::ConnectionAborted,
            ErrorKind::NetworkUnreachable,
            ErrorKind::HostUnreachable,
            ErrorKind::NetworkDown,
            ErrorKind::TimedOut,
            ErrorKind::UnexpectedEof,
        ] {
            assert_eq!(classify(io(kind, None)), Class::Transient, "{kind:?}");
        }
        for code in [10050, 10051, 10054, 10060, 10061, 10065] {
            assert_eq!(classify(io(ErrorKind::Other, Some(code))), Class::Transient, "{code}");
        }
        assert_eq!(classify(Failure::Timeout), Class::Transient);
        assert_eq!(classify(Failure::ConnectionFailed), Class::Transient);
    }

    #[test]
    fn server_errors_are_transient_and_a_missing_pdb_is_definite() {
        for status in [500, 502, 503, 504, 408, 429] {
            assert_eq!(classify(Failure::Status(status)), Class::Transient, "{status}");
        }
        for status in [404, 403, 410, 400] {
            assert_eq!(classify(Failure::Status(status)), Class::Definite, "{status}");
        }
        assert_eq!(classify(Failure::Other), Class::Definite);
        assert_eq!(classify(io(ErrorKind::PermissionDenied, Some(5))), Class::Definite);
    }

    #[test]
    fn retries_back_off_inside_the_window_then_stop() {
        let window = Duration::from_secs(40);
        assert_eq!(retry_after(1, Duration::ZERO, window), Some(Duration::from_secs(1)));
        assert_eq!(retry_after(2, Duration::from_secs(1), window), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(3, Duration::from_secs(3), window), Some(Duration::from_secs(4)));
        assert_eq!(retry_after(9, Duration::from_secs(20), window), Some(Duration::from_secs(5)));
        // The last wait ends at the window, never past it.
        assert_eq!(retry_after(12, Duration::from_secs(38), window), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(13, window, window), None);
        assert_eq!(retry_after(1, Duration::ZERO, Duration::ZERO), None);
    }

    #[test]
    fn background_tries_slow_down_and_log_sparingly() {
        assert_eq!(background_after(1), Duration::from_secs(2));
        assert_eq!(background_after(3), Duration::from_secs(8));
        assert_eq!(background_after(50), Duration::from_secs(30));
        assert!((1..=5).all(logs_background));
        assert!(!logs_background(6) && !logs_background(19));
        assert!(logs_background(10) && logs_background(20));
    }
}
