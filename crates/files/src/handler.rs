//! explorust as the folder handler: the per-user (HKCU) classes the shell reads for the open and
//! explore verbs of folders, directories and drives, and the command lines it then starts.

/// Classes whose verbs open a folder window.
pub const CLASSES: [&str; 3] = ["Folder", "Directory", "Drive"];
/// Verbs pointed at `explorust-open.exe`.
pub const VERBS: [&str; 2] = ["open", "explore"];
/// Value on each verb key we write, so unregistering removes only ours.
pub const MARKER: &str = "explorust";

/// The verb keys under `HKCU`, e.g. `Software\Classes\Folder\shell\open`.
pub fn verb_keys() -> Vec<String> {
    CLASSES
        .iter()
        .flat_map(|c| VERBS.iter().map(move |v| format!("Software\\Classes\\{c}\\shell\\{v}")))
        .collect()
}

/// What Windows' own key of the verb says, and ours over it must repeat: explore answers programs
/// and stays out of the menus, and one window opens per folder of a selection.
pub fn values(key: &str) -> &'static [(&'static str, &'static str)] {
    let values: &[_] = &[("MultiSelectModel", "Document"), ("ProgrammaticAccessOnly", "")];
    if key.ends_with("explore") { values } else { &values[..1] }
}

/// The command a verb runs: `"<exe>" "%1"`.
pub fn command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

/// What a command line asks.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub path: Option<String>,
    /// `/select,<path>`: the path names an item to select in its folder.
    pub select: bool,
    /// `/n,<path>`: a window of its own, even when another one shows the folder.
    pub new: bool,
}

/// Reads Explorer's arguments. Its `/e,` and `/root,` prefixes are dropped.
pub fn parse_args(args: &[String]) -> Request {
    let mut path = None;
    let mut select = false;
    let mut new = false;
    for a in args {
        let mut s = a.trim().trim_matches('"').to_string();
        loop {
            let lower = s.to_ascii_lowercase();
            let cut = ["/select,", "/e,", "/n,", "/root,"].iter().find(|p| lower.starts_with(**p)).copied();
            match cut {
                Some(p) => {
                    select |= p == "/select,";
                    new |= p == "/n,";
                    s = s[p.len()..].trim().trim_matches('"').to_string();
                }
                None => break,
            }
        }
        let lower = s.to_ascii_lowercase();
        if lower == "/select" {
            select = true;
            continue;
        }
        new |= lower == "/n";
        if matches!(lower.as_str(), "/e" | "/n" | "/separate" | "") {
            continue;
        }
        path = Some(s);
    }
    Request { path, select, new }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn keys_cover_every_class_and_verb() {
        let k = verb_keys();
        assert_eq!(k.len(), 6);
        assert!(k.contains(&"Software\\Classes\\Drive\\shell\\explore".to_string()));
    }

    #[test]
    fn explore_stays_out_of_the_menus() {
        let hidden = |key: &String| values(key).iter().any(|(name, _)| *name == "ProgrammaticAccessOnly");
        assert!(verb_keys().iter().all(|key| hidden(key) == key.ends_with("explore")));
    }

    #[test]
    fn command_quotes_both() {
        assert_eq!(command("C:\\explorust\\explorust-open.exe"), "\"C:\\explorust\\explorust-open.exe\" \"%1\"");
    }

    #[test]
    fn parses_explorer_style_arguments() {
        let asked = |args: &[&str]| {
            let request = parse_args(&v(args));
            (request.path, request.select, request.new)
        };
        assert_eq!(asked(&["C:\\Windows"]), (Some("C:\\Windows".into()), false, false));
        assert_eq!(asked(&["/select,C:\\Windows\\win.ini"]), (Some("C:\\Windows\\win.ini".into()), true, false));
        assert_eq!(asked(&["/select,\"C:\\a b\\c.txt\""]), (Some("C:\\a b\\c.txt".into()), true, false));
        assert_eq!(asked(&["/e,", "C:\\"]), (Some("C:\\".into()), false, false));
        assert_eq!(asked(&["/n,/select,C:\\x"]), (Some("C:\\x".into()), true, true));
        assert_eq!(asked(&["/n,C:\\x"]), (Some("C:\\x".into()), false, true));
        assert_eq!(asked(&["/n", "C:\\x"]), (Some("C:\\x".into()), false, true));
        assert_eq!(asked(&[]), (None, false, false));
    }
}
