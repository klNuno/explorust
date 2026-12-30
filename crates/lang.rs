//! The language explorust speaks: French when Windows' own UI language is French, in any region,
//! else English, unless the user picked one in Settings. Every shipped program includes this one
//! file, the guard and the installer too, so they all obey the same choice. It is read again at
//! each call: a change needs no restart. The texts Windows supplies stay in Windows' language.

/// Where Settings keeps the choice, under `HKCU`: "en", "fr", or no value to follow Windows.
pub const PATH: &str = r"Software\explorust";
pub const VALUE: &str = "Language";

/// Whether to speak French, from the stored choice and the LANGID of Windows' UI language.
pub fn french_for(chosen: Option<&str>, windows: u16) -> bool {
    match chosen {
        Some(name) if name.eq_ignore_ascii_case("fr") => true,
        Some(name) if name.eq_ignore_ascii_case("en") => false,
        _ => windows & 0x3ff == 0x0c,
    }
}

/// Whether to speak French now.
#[cfg(windows)]
pub fn french() -> bool {
    // SAFETY: a plain query.
    let windows = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    french_for(chosen().as_deref(), windows)
}

/// The stored choice.
#[cfg(windows)]
pub fn chosen() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::HSTRING;
    // Room for the two names; a longer text is no choice.
    let mut text = [0u16; 8];
    let mut len = size_of_val(&text) as u32;
    // SAFETY: fills a local of the size given.
    let read = unsafe {
        let (path, value) = (HSTRING::from(PATH), HSTRING::from(VALUE));
        RegGetValueW(HKEY_CURRENT_USER, &path, &value, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut len))
    };
    read.ok().ok()?;
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_follows_windows_in_any_region_and_everything_else_is_english() {
        for windows in [0x040C, 0x080C, 0x0C0C, 0x100C, 0x140C] {
            assert!(french_for(None, windows), "{windows:#x} is French");
        }
        for windows in [0x0409, 0x0809, 0x0407, 0x0C0A, 0x0411, 0] {
            assert!(!french_for(None, windows), "{windows:#x} is not French");
        }
    }

    #[test]
    fn a_choice_wins_over_windows_and_an_unknown_one_does_not_count() {
        let (en, fr) = (0x0409, 0x040C);
        assert!(french_for(Some("fr"), en));
        assert!(!french_for(Some("en"), fr));
        assert!(french_for(Some("FR"), en));
        for unknown in ["", "de", "french"] {
            assert!(french_for(Some(unknown), fr) && !french_for(Some(unknown), en), "{unknown:?}");
        }
    }
}
