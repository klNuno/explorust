//! The language explorust draws its UI in: Windows' user UI language. A test build can name one
//! of the two shipped languages in the per-user value `HKCU\Software\explorust\UiLanguage` (a
//! locale name: "fr-FR", "en-US", or just "fr", "en") to check French and English strings in a
//! guest without changing Windows' display language. Only a build made with the environment
//! variable `EXPLORUST_DEV_UI_LANGUAGE` set reads it; the standard build never does, so a value
//! left behind cannot put Start, Settings and menus in another language than Windows and Files.
//! It is read once per process.

/// This build honours `UiLanguage` (a test build).
pub const OVERRIDE_BUILD: bool = option_env!("EXPLORUST_DEV_UI_LANGUAGE").is_some();

/// LANGIDs of the languages explorust ships.
pub const FRENCH: u16 = 0x040C;
pub const ENGLISH: u16 = 0x0409;

/// The LANGID a `UiLanguage` value asks for, or None to follow Windows.
pub fn parse_override(value: &str) -> Option<u16> {
    let primary = value.trim().split(['-', '_']).next()?.to_ascii_lowercase();
    match primary.as_str() {
        "fr" => Some(FRENCH),
        "en" => Some(ENGLISH),
        _ => None,
    }
}

/// The LANGID to draw in: Windows' `windows` one, or the override `value` in a test build.
pub fn choose(override_build: bool, value: Option<&str>, windows: u16) -> u16 {
    value.filter(|_| override_build).and_then(parse_override).unwrap_or(windows)
}

/// The UI language: `GetUserDefaultUILanguage`, or the override of a test build.
#[cfg(windows)]
pub fn ui_language() -> u16 {
    use std::sync::OnceLock;
    static LANG: OnceLock<u16> = OnceLock::new();
    *LANG.get_or_init(|| {
        let value = if OVERRIDE_BUILD { read_override() } else { None };
        // SAFETY: no arguments.
        let windows = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        choose(OVERRIDE_BUILD, value.as_deref(), windows)
    })
}

#[cfg(windows)]
fn read_override() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows_core::w;
    let mut buf = [0u16; 32];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its byte length live through the call.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\explorust"),
            w!("UiLanguage"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return None;
    }
    let n = (len as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_names_a_shipped_language_or_follows_windows() {
        assert_eq!(parse_override("fr-FR"), Some(FRENCH));
        assert_eq!(parse_override("fr"), Some(FRENCH));
        assert_eq!(parse_override(" FR_ca "), Some(FRENCH));
        assert_eq!(parse_override("en-US"), Some(ENGLISH));
        assert_eq!(parse_override("de-DE"), None);
        assert_eq!(parse_override(""), None);
    }

    #[test]
    fn only_a_test_build_lets_the_override_replace_windows_language() {
        assert_eq!(choose(false, Some("fr-FR"), ENGLISH), ENGLISH, "the standard build took the override");
        assert_eq!(choose(false, Some("en-US"), FRENCH), FRENCH);
        assert_eq!(choose(false, None, FRENCH), FRENCH);
        assert_eq!(choose(true, Some("fr-FR"), ENGLISH), FRENCH);
        assert_eq!(choose(true, Some("de-DE"), ENGLISH), ENGLISH);
        assert_eq!(choose(true, None, ENGLISH), ENGLISH);
    }
}
