//! Which release may be installed, and what the update says of itself. No Windows calls.

use super::json::{Json, quote};

pub const SETUP: &str = "explorust-setup.exe";
/// An installer is a few megabytes; nothing larger is one.
const MOST_BYTES: f64 = 200.0 * 1024.0 * 1024.0;

pub struct Release {
    pub version: String,
    pub size: u64,
    pub sha256: [u8; 32],
    pub notes: String,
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

/// The release of GitHub's `answer`, when it is newer than `installed`.
pub fn newer(answer: &str, installed: &str) -> Result<Option<Release>, String> {
    let release = Json::parse(answer).ok_or("GitHub's answer is not a release")?;
    let stable = |name| release.get(name).is_some_and(Json::is_false);
    let tag = release.get("tag_name").and_then(Json::text).and_then(|tag| tag.strip_prefix('v')).unwrap_or_default();
    let latest = version(tag).filter(|_| stable("draft") && stable("prerelease")).ok_or("Invalid stable release")?;
    if latest <= version(installed).ok_or("Invalid installed version")? {
        return Ok(None);
    }
    let assets = release.get("assets").map(Json::list).unwrap_or_default();
    let mut setups = assets.iter().filter(|asset| asset.get("name").and_then(Json::text) == Some(SETUP));
    let (Some(setup), None) = (setups.next(), setups.next()) else {
        return Err("Missing installer".into());
    };
    let sha256 = setup.get("digest").and_then(Json::text).and_then(digest).ok_or("Missing SHA-256 digest")?;
    let size = setup.get("size").and_then(Json::number).filter(|size| (1.0..=MOST_BYTES).contains(size)).ok_or("Invalid installer size")?;
    let notes = release.get("body").and_then(Json::text).unwrap_or_default().to_owned();
    Ok(Some(Release { version: tag.to_owned(), size: size as u64, sha256, notes }))
}

fn digest(text: &str) -> Option<[u8; 32]> {
    let hex = text.strip_prefix("sha256:").filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The line of `--update-status`.
pub fn status(installed: &str, answer: Result<Option<Release>, String>) -> String {
    let (latest, size, notes) = match &answer {
        Err(error) => return format!("{{\"error\":{}}}", quote(error)),
        Ok(Some(release)) => (release.version.as_str(), release.size, release.notes.as_str()),
        Ok(None) => (installed, 0, ""),
    };
    format!("{{\"installed\":{},\"latest\":{},\"size\":{size},\"notes\":{}}}", quote(installed), quote(latest), quote(notes))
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

    const HASH: &str = "sha256:00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn asset(name: &str, digest: &str, size: &str) -> String {
        format!(r#"{{"name":"{name}","digest":"{digest}","size":{size}}}"#)
    }

    fn answer(tag: &str, draft: &str, prerelease: &str, assets: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{prerelease},"body":"Fixes\r\n- one","assets":[{assets}]}}"#)
    }

    fn good(tag: &str) -> String {
        answer(tag, "false", "false", &asset(SETUP, HASH, "4100000"))
    }

    fn refusal(answer: &str) -> String {
        newer(answer, "0.1.0").err().unwrap_or_else(|| panic!("accepted {answer}"))
    }

    #[test]
    fn versions_compare_as_numbers_and_never_go_down() {
        let release = newer(&good("v0.10.0"), "0.9.9").unwrap().unwrap();
        assert_eq!((release.version.as_str(), release.size, release.sha256[1]), ("0.10.0", 4_100_000, 0x11));
        assert!(newer(&good("v0.10.0"), "0.10.0").unwrap().is_none());
        assert!(newer(&good("v0.10.0"), "1.0.0").unwrap().is_none());
    }

    #[test]
    fn only_a_stable_release_is_taken() {
        for tag in ["v1", "v1.2.3-beta", "v1.02.3", "v1.2.3/other", "1.2.3", "v1.2.3.4", "v1.2.", "v+1.2.3", "v1.2.99999999999", ""] {
            assert_eq!(refusal(&good(tag)), "Invalid stable release", "{tag}");
        }
        let setup = asset(SETUP, HASH, "1");
        for (draft, prerelease) in [("true", "false"), ("false", "true"), ("null", "false"), ("false", "1")] {
            assert_eq!(refusal(&answer("v1.0.0", draft, prerelease, &setup)), "Invalid stable release");
        }
        assert_eq!(refusal("<html>"), "GitHub's answer is not a release");
        assert_eq!(refusal(r#"{"message":"API rate limit exceeded"}"#), "Invalid stable release");
    }

    #[test]
    fn one_installer_with_its_digest_and_size_is_required() {
        let of = |assets: &str| refusal(&answer("v1.0.0", "false", "false", assets));
        let setup = asset(SETUP, HASH, "1");
        assert_eq!(of(""), "Missing installer");
        assert_eq!(of(&asset("EXPLORUST-setup.exe", HASH, "1")), "Missing installer");
        assert_eq!(of(&format!("{setup},{setup}")), "Missing installer");
        for bad in ["bad", "sha256:00", "md5:00112233445566778899aabbccddeeff", &HASH.replace('f', "g"), &format!("{HASH}0")] {
            assert_eq!(of(&asset(SETUP, bad, "1")), "Missing SHA-256 digest");
        }
        for size in ["0", "-1", "null", "1e12"] {
            assert_eq!(of(&asset(SETUP, HASH, size)), "Invalid installer size");
        }
    }

    #[test]
    fn the_lines_follow_the_contract() {
        assert_eq!(status("0.2.4", newer(&good("v0.2.4"), "0.2.4")), r#"{"installed":"0.2.4","latest":"0.2.4","size":0,"notes":""}"#);
        assert_eq!(
            status("0.2.4", newer(&good("v0.2.5"), "0.2.4")),
            r#"{"installed":"0.2.4","latest":"0.2.5","size":4100000,"notes":"Fixes\u000d\n- one"}"#
        );
        assert_eq!(status("0.2.4", Err("no \"net\"".into())), r#"{"error":"no \"net\""}"#);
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
