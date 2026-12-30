//! Which release may be installed, and what the update says of itself. No Windows calls.

use super::json::quote;
use fetch::Error;

pub const SETUP: &str = "explorust-setup.exe";
/// An installer is a few megabytes; nothing larger is one.
const MOST_BYTES: u64 = 200 << 20;

pub struct Release {
    pub version: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// `1.2.3`, with no sign, no leading zero and nothing after it.
pub fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.').map(|part| {
        let plain = part.bytes().all(|b| b.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
        part.parse().ok().filter(|_| plain)
    });
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// The release `latest.txt` names, when it is newer than `installed`: `<version> <bytes> <sha256>`
/// of its installer. What a later version may add after them is not read.
pub fn newer(text: &str, installed: &str) -> Result<Option<Release>, String> {
    let mut fields = text.split_ascii_whitespace();
    let name = fields.next().unwrap_or_default();
    let latest = version(name).ok_or("GitHub's answer is not a release")?;
    let size = fields.next().and_then(|size| size.parse().ok()).filter(|size| (1..=MOST_BYTES).contains(size)).ok_or("Invalid installer size")?;
    let sha256 = fields.next().and_then(digest).ok_or("Missing SHA-256 digest")?;
    if latest <= version(installed).ok_or("Invalid installed version")? {
        return Ok(None);
    }
    Ok(Some(Release { version: name.to_owned(), size, sha256 }))
}

fn digest(text: &str) -> Option<[u8; 32]> {
    let hex = Some(text).filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The line of `--update-status`. `answered` tells a server that refused from a network that is down.
pub fn status(installed: &str, answer: Result<Option<Release>, Error>) -> String {
    let (latest, size) = match &answer {
        Err(error) => {
            // 407 is the proxy of a company.
            let answered = matches!(error, Error::Status(status) if *status != 407) || matches!(error, Error::Body(_));
            return format!("{{\"error\":{},\"answered\":{answered}}}", quote(&error.to_string()));
        }
        Ok(Some(release)) => (release.version.as_str(), release.size),
        Ok(None) => (installed, 0),
    };
    format!("{{\"installed\":{},\"latest\":{},\"size\":{size}}}", quote(installed), quote(latest))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Downloading,
    Verifying,
    Installing,
    Done,
    Failed,
    Cancelled,
}

/// The content of `update.json`.
pub fn progress(state: State, percent: u8, error: &str) -> String {
    let state = match state {
        State::Downloading => "downloading",
        State::Verifying => "verifying",
        State::Installing => "installing",
        State::Done => "done",
        State::Failed => "failed",
        State::Cancelled => "cancelled",
    };
    format!("{{\"state\":\"{state}\",\"percent\":{percent},\"error\":{}}}", quote(error))
}

/// The exit codes of `--setup --update`, past those of `manage`. All of them mean that the new
/// version is in place.
pub const RESTARTS_LATER: u32 = 20;
pub const WINDOWS_TOOK_OVER: u32 = 21;
pub const NOT_CONFIRMED: u32 = 22;

/// What the installer's exit code says.
pub fn outcome(code: u32) -> Result<(), String> {
    use crate::manage::{BUSY, OTHER_ACCOUNT};
    Err(match code {
        0 | RESTARTS_LATER => return Ok(()),
        OTHER_ACCOUNT => "Sign in with an administrator account to update".into(),
        BUSY => "Another install or uninstall is running".into(),
        WINDOWS_TOOK_OVER => "The new version is installed but it stopped, and Windows took over".into(),
        NOT_CONFIRMED => "The new version is installed, but its start could not be confirmed".into(),
        code => format!("The installer failed with code {code}. See guard.log"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn good(version: &str) -> String {
        format!("{version} 4100000 {HASH}\n")
    }

    fn refusal(answer: &str) -> String {
        newer(answer, "0.1.0").err().unwrap_or_else(|| panic!("accepted {answer}"))
    }

    #[test]
    fn versions_compare_as_numbers_and_never_go_down() {
        let release = newer(&good("0.10.0"), "0.9.9").unwrap().unwrap();
        assert_eq!((release.version.as_str(), release.size, release.sha256[1]), ("0.10.0", 4_100_000, 0x11));
        assert!(newer(&good("0.10.0"), "0.10.0").unwrap().is_none());
        assert!(newer(&good("0.10.0"), "1.0.0").unwrap().is_none());
    }

    #[test]
    fn only_a_plain_version_is_taken() {
        for bad in ["1", "1.2.3-beta", "1.02.3", "1.2.3/other", "v1.2.3", "1.2.3.4", "1.2.", "+1.2.3", "1.2.99999999999", "", "<html>", "Not Found"] {
            assert_eq!(refusal(&good(bad)), "GitHub's answer is not a release", "{bad}");
        }
        assert_eq!(refusal(""), "GitHub's answer is not a release");
    }

    #[test]
    fn the_installer_comes_with_its_size_and_its_digest() {
        for size in ["", "0", "-1", "null", "1e12", "209715201"] {
            assert_eq!(refusal(&format!("1.0.0 {size}")), "Invalid installer size", "{size}");
        }
        for bad in ["", "bad", "00", &HASH.replace('f', "g"), &format!("{HASH}0")] {
            assert_eq!(refusal(&format!("1.0.0 1 {bad}")), "Missing SHA-256 digest", "{bad}");
        }
        assert_eq!(refusal("0.0.1"), "Invalid installer size", "a cut line is no older release");
        assert!(newer(&format!("1.0.0 1 {HASH} later fields\r\nand lines"), "0.1.0").unwrap().is_some());
    }

    #[test]
    fn the_lines_follow_the_contract() {
        let status = |answer: &str| status("0.2.4", newer(answer, "0.2.4").map_err(Error::Body));
        assert_eq!(status(&good("0.2.4")), r#"{"installed":"0.2.4","latest":"0.2.4","size":0}"#);
        assert_eq!(status(&good("0.2.5")), r#"{"installed":"0.2.4","latest":"0.2.5","size":4100000}"#);
        assert_eq!(status(""), r#"{"error":"GitHub's answer is not a release","answered":true}"#);
        assert_eq!(super::status("0.2.4", Err(Error::Status(403))), r#"{"error":"the server answered 403","answered":true}"#);
        assert!(super::status("0.2.4", Err(Error::Status(407))).ends_with(r#""answered":false}"#));
        assert_eq!(super::status("0.2.4", Err(Error::Timeout)), r#"{"error":"no complete answer in time","answered":false}"#);
        assert_eq!(progress(State::Downloading, 42, ""), r#"{"state":"downloading","percent":42,"error":""}"#);
    }

    #[test]
    fn an_installed_version_that_did_not_start_is_not_a_success() {
        assert!(outcome(0).is_ok() && outcome(RESTARTS_LATER).is_ok());
        for code in [1, crate::manage::OTHER_ACCOUNT, crate::manage::BUSY, WINDOWS_TOOK_OVER, NOT_CONFIRMED] {
            assert!(outcome(code).is_err());
        }
    }
}
