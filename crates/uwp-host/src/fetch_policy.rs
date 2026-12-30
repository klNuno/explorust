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
    /// A socket, DNS or WinHTTP error, with the OS code when there is one.
    Io { kind: ErrorKind, os: Option<i32> },
    /// A connect, resolve or read deadline passed.
    Timeout,
    /// Anything else: a PDB that does not match, the local disk.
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
        Failure::Timeout => true,
        Failure::Other => false,
    };
    if transient { Class::Transient } else { Class::Definite }
}

/// Winsock codes of a network that is not there (yet): DNS (11001 host not found, 11002 try
/// again, 11003 no recovery, 11004 no data), and the socket ones std does not map to a kind.
/// Then WinHTTP's: no such name, no connection, a connection lost, no sense in the answer, and a
/// proxy that Windows cannot find yet (its script, its service, its detection).
fn network_code(code: i32) -> bool {
    matches!(code, 11001..=11004 | 10050..=10054 | 10057 | 10060 | 10061 | 10064 | 10065 | 10091)
        || matches!(code, 12007 | 12029 | 12030 | 12152 | 12167 | 12178 | 12180)
}

const FIRST_RETRY: Duration = Duration::from_secs(1);
const RETRY_CAP: Duration = Duration::from_secs(5);
const BACKGROUND_CAP: Duration = Duration::from_secs(30);

fn doubling(attempt: u32, first: Duration, cap: Duration) -> Duration {
    first.saturating_mul(1u32 << attempt.saturating_sub(1).min(16)).min(cap)
}

/// uwp-host's limit for one PDB download.
pub const DOWNLOAD_LIMIT: Duration = Duration::from_secs(25);
/// A try shorter than this cannot fetch a PDB: with less left, the deadline counts as reached.
const SHORTEST_TRY: Duration = Duration::from_secs(1);

/// How long the next try may take. `left` is what remains of the one deadline shared by every
/// PDB the host fetches before it is ready (`None` outside startup: one plain try). `None` once
/// the deadline is reached: the symbols wait for the network.
pub fn try_limit(left: Option<Duration>) -> Option<Duration> {
    match left {
        None => Some(DOWNLOAD_LIMIT),
        Some(left) => (left >= SHORTEST_TRY).then(|| left.min(DOWNLOAD_LIMIT)),
    }
}

/// The wait before try `attempt + 1` (`attempt` counts from 1), or `None` when no try fits before
/// the startup deadline, `left` away, or outside startup (`None`).
pub fn retry_after(attempt: u32, left: Option<Duration>) -> Option<Duration> {
    // Leave the try after the wait at least SHORTEST_TRY.
    let room = left?.checked_sub(SHORTEST_TRY).filter(|room| !room.is_zero())?;
    Some(doubling(attempt, FIRST_RETRY, RETRY_CAP).min(room))
}

/// After the startup window, the shell runs without its UWP host and keeps trying in the
/// background: the wait before try `attempt + 1`.
pub fn background_after(attempt: u32) -> Duration {
    doubling(attempt, FIRST_RETRY * 2, BACKGROUND_CAP)
}

/// Whether background try `attempt` goes to the log: the first few, then one in ten, so a PC
/// that stays offline for hours does not fill it.
pub fn logs_background(attempt: u32) -> bool {
    attempt <= 5 || attempt.is_multiple_of(10)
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
    }

    #[test]
    fn winhttp_without_a_network_or_its_proxy_is_transient() {
        for code in [12007, 12029, 12030, 12152, 12167, 12178, 12180] {
            assert_eq!(classify(io(ErrorKind::Other, Some(code))), Class::Transient, "{code}");
        }
        // The certificate of the server is refused.
        assert_eq!(classify(io(ErrorKind::Other, Some(12175))), Class::Definite);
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
        let left = |spent: u64| Some(Duration::from_secs(60 - spent));
        assert_eq!(retry_after(1, left(0)), Some(Duration::from_secs(1)));
        assert_eq!(retry_after(2, left(1)), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(3, left(3)), Some(Duration::from_secs(4)));
        assert_eq!(retry_after(9, left(20)), Some(Duration::from_secs(5)));
        // The last wait leaves room for one more try before the deadline.
        assert_eq!(retry_after(12, left(57)), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(13, left(59)), None);
        assert_eq!(retry_after(13, Some(Duration::ZERO)), None);
        assert_eq!(retry_after(1, None), None);
    }

    #[test]
    fn startup_downloads_share_one_deadline() {
        let window = Duration::from_secs(60);
        let left = |now: Duration| Some(window.saturating_sub(now));
        // Every try runs into its timeout, for each of the four PDBs fetched before the host is ready.
        let mut now = Duration::ZERO;
        for _module in 0..4 {
            let mut attempt = 0;
            while let Some(limit) = try_limit(left(now)) {
                attempt += 1;
                now += limit;
                match retry_after(attempt, left(now)) {
                    Some(wait) => now += wait,
                    None => break,
                }
            }
        }
        assert!(now <= window, "{now:?}");
        // A PDB that lands 58 s in leaves the next one 2 s, not a window of its own.
        assert_eq!(try_limit(left(Duration::from_secs(58))), Some(Duration::from_secs(2)));
        assert_eq!(try_limit(left(window)), None);
        // Outside startup a fetch gets one plain try.
        assert_eq!(try_limit(None), Some(DOWNLOAD_LIMIT));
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
