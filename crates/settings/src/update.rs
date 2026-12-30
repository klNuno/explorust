//! What the explorust page says about updates. The guard does the work (`--update-status`,
//! `--update-install <version>`) and writes where it is in `update.json`; this reads both.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Checking,
    /// The version installed is the latest one.
    Current(String),
    Available { version: String, size: u64 },
    Working { version: String, step: Step, done: f32 },
    /// The version that was just installed.
    Updated(String),
    /// What the guard says went wrong, none when the check itself failed.
    Failed(Option<String>),
    /// GitHub was reached but did not tell the version.
    Refused,
    /// The administrator prompt was refused.
    Cancelled(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Downloading,
    Verifying,
    Installing,
}

/// A version is digits and dots: it goes on a command line.
fn version(v: &str) -> Option<String> {
    let good = (1..=32).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    good.then(|| v.to_string())
}

/// The answer of `--update-status`.
pub fn status(text: &str) -> Update {
    let Ok(v) = serde_json::from_str::<Value>(text.trim()) else { return Update::Failed(None) };
    let read = |name| v.get(name).and_then(Value::as_str).and_then(version);
    match (read("installed"), read("latest")) {
        (Some(installed), Some(latest)) if installed == latest => Update::Current(latest),
        (Some(_), Some(version)) => Update::Available { version, size: v.get("size").and_then(Value::as_u64).unwrap_or(0) },
        _ if v.get("answered").and_then(Value::as_bool) == Some(true) => Update::Refused,
        _ => Update::Failed(None),
    }
}

/// `update.json` while `version` installs. None: nothing readable yet (it is being replaced).
pub fn progress(text: &str, version: &str) -> Option<Update> {
    let v: Value = serde_json::from_str(text).ok()?;
    let part = v.get("percent").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;
    let version = version.to_string();
    // One bar for the three steps, most of it for the download, the one a person waits for.
    let at = |step, from: f32, room: f32| Update::Working { version: version.clone(), step, done: from + room * part };
    Some(match v.get("state")?.as_str()? {
        "downloading" => at(Step::Downloading, 0.0, 0.7),
        "verifying" => at(Step::Verifying, 0.7, 0.1),
        "installing" => at(Step::Installing, 0.8, 0.2),
        "done" => Update::Updated(version),
        "cancelled" => Update::Cancelled(version),
        _ => Update::Failed(Some(v.get("error").and_then(Value::as_str).unwrap_or_default().to_string())),
    })
}

/// What a window that opens finds of the update a previous one asked for: `asked` is its version,
/// `own` the one running now, `file` what `update.json` says when it was written lately.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// Installed since: said once.
    Updated(String),
    /// Still going on.
    Working(String),
    Nothing,
}

pub fn found(asked: Option<&str>, own: &str, file: Option<&str>) -> Found {
    let Some(asked) = asked.and_then(|v| version(v.trim())) else { return Found::Nothing };
    let working = || matches!(file.and_then(|f| progress(f, &asked)), Some(Update::Working { .. }));
    if asked == own {
        Found::Updated(asked)
    } else if working() {
        Found::Working(asked)
    } else {
        Found::Nothing
    }
}

/// A size as Windows writes it: "4.1 MB", "4,1 Mo".
pub fn size(bytes: u64, fr: bool) -> String {
    let tenths = (bytes.max(100_000) + 50_000) / 100_000;
    let (whole, part) = (tenths / 10, tenths % 10);
    if fr { format!("{whole},{part} Mo") } else { format!("{whole}.{part} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_says_what_is_there_to_install() {
        assert_eq!(status(r#"{"installed":"0.2.4","latest":"0.2.4","size":0}"#), Update::Current("0.2.4".into()));
        let newer = "{\"installed\":\"0.2.4\",\"latest\":\"0.2.5\",\"size\":4100000}\r\n";
        assert_eq!(status(newer), Update::Available { version: "0.2.5".into(), size: 4_100_000 });
        assert_eq!(status(r#"{"error":"the server answered 403","answered":true}"#), Update::Refused);
        for bad in ["", "{", "[]", r#"{"error":"no network","answered":false}"#, r#"{"installed":"0.2.4","latest":"0.2.5 --evil"}"#] {
            assert_eq!(status(bad), Update::Failed(None), "{bad}");
        }
    }

    #[test]
    fn the_three_steps_share_one_bar_that_only_grows() {
        let mut last = -1.0;
        for (state, percent) in [("downloading", 0), ("downloading", 100), ("verifying", 0), ("verifying", 100), ("installing", 0), ("installing", 100)] {
            let text = format!(r#"{{"state":"{state}","percent":{percent},"error":""}}"#);
            let Some(Update::Working { done, .. }) = progress(&text, "0.2.5") else { panic!("{state}") };
            assert!(done >= last && done <= 1.0, "{state} {percent}: {done}");
            last = done;
        }
        assert_eq!(last, 1.0);
    }

    #[test]
    fn the_end_is_told_apart() {
        let end = |state: &str| progress(&format!(r#"{{"state":"{state}","percent":0,"error":"x"}}"#), "0.2.5");
        assert_eq!(end("done"), Some(Update::Updated("0.2.5".into())));
        assert_eq!(end("cancelled"), Some(Update::Cancelled("0.2.5".into())));
        assert_eq!(end("failed"), Some(Update::Failed(Some("x".into()))));
        assert_eq!(progress("{\"state\":\"down", "0.2.5"), None, "half written: asked again");
    }

    #[test]
    fn a_window_opened_after_the_installer_says_so_once() {
        let working = Some(r#"{"state":"installing","percent":10,"error":""}"#);
        let failed = Some(r#"{"state":"failed","percent":10,"error":"x"}"#);
        assert_eq!(found(Some("0.2.5\n"), "0.2.5", working), Found::Updated("0.2.5".into()));
        assert_eq!(found(Some("0.2.5"), "0.2.4", working), Found::Working("0.2.5".into()));
        assert_eq!(found(Some("0.2.5"), "0.2.4", failed), Found::Nothing);
        assert_eq!(found(Some("0.2.5"), "0.2.4", None), Found::Nothing, "written long ago");
        assert_eq!(found(None, "0.2.5", working), Found::Nothing);
        assert_eq!(found(Some("--evil"), "0.2.5", working), Found::Nothing);
    }

    #[test]
    fn a_size_reads_as_windows_writes_it() {
        assert_eq!((size(4_100_000, false), size(4_100_000, true)), ("4.1 MB".into(), "4,1 Mo".into()));
    }
}
