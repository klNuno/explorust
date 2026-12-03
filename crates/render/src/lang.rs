//! The language explorust draws its UI in: Windows' user UI language, unless the per-user value
//! `HKCU\Software\explorust\UiLanguage` (a locale name: "fr-FR", "en-US", or just "fr", "en")
//! names one of the two languages explorust ships. The override changes explorust only, never
//! Windows' display language; it is read once per process.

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

/// The UI language: the override if set and known, else `GetUserDefaultUILanguage`.
#[cfg(windows)]
pub fn ui_language() -> u16 {
    use std::sync::OnceLock;
    static LANG: OnceLock<u16> = OnceLock::new();
    *LANG.get_or_init(|| {
        read_override()
            .as_deref()
            .and_then(parse_override)
            // SAFETY: no arguments.
            .unwrap_or_else(|| unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() })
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
}
