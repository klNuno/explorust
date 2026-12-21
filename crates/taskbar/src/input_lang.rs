//! The input indicator beside the quick settings: the current keyboard's language in three
//! letters ("FRA") over its layout's short name ("INTL"), shown like Windows 11's when the user
//! has two keyboards or more. The data comes from Windows' input switch control, the one explorer
//! hosts (`win::input_switch`); this module only decides what the badge shows. Pure logic, tested
//! on any OS.

/// The current input profile as the input switch control reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    /// The keyboard layout handle's low 32 bits (0xf001040c: French, US-International layout).
    pub id: u32,
    /// The language in three letters, the badge's top line ("FRA").
    pub abbrev: String,
    /// The language's display name ("French (France)").
    pub language: String,
    /// The layout's short name ("INTL"), when the control asks to show it: the language has more
    /// than one layout.
    pub short: Option<String>,
    /// The layout's display name, as the control words it ("United States-International keyboard").
    pub layout: String,
}

/// What the bar draws and tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub top: String,
    pub bottom: Option<String>,
    /// The tooltip: language, layout, then how to switch.
    pub tip: String,
}

/// Width of the badge's button in DIPs at 100%, measured on Windows 11's ("FRA" over "INTL").
pub const MIN_W: f32 = 44.0;
/// Room left on each side of the wider line when it does not fit the minimum width.
pub const PAD: f32 = 8.0;
/// Baseline of a lone top line, halfway between the clock's two lines.
pub const SINGLE_BASELINE: f32 = 28.0;

/// Windows shows the indicator with two input profiles or more, or with one that asks for it
/// (an IME with its own modes).
pub fn shown(count: u32, forced: bool) -> bool {
    count >= 2 || (count == 1 && forced)
}

/// The button's width for the wider line's ink width.
pub fn width(text_w: f32) -> f32 {
    MIN_W.max((text_w + 2.0 * PAD).ceil())
}

/// The layout's own name inside the control's wording: `pattern` is Windows' "%1!s! keyboard"
/// in the user's language (InputSwitch.dll string 1028), which the control wraps the name in.
/// The tooltip shows the bare name, as Windows 11's does.
pub fn bare_layout<'a>(pattern: &str, full: &'a str) -> &'a str {
    let Some((pre, post)) = pattern.split_once("%1!s!") else { return full };
    if pre.is_empty() && post.is_empty() {
        return full;
    }
    full.strip_prefix(pre).and_then(|s| s.strip_suffix(post)).filter(|s| !s.is_empty()).unwrap_or(full)
}

/// Fills Windows' tooltip format ("%s\n%s\n\nTo switch input methods, press\nWindows key+Space.",
/// Taskbar.dll string 862 in the user's language) with the language and the layout. The hint
/// after the blank line is one line, as Windows 11's own tooltip writes it.
pub fn tip(format: &str, language: &str, layout: &str) -> String {
    let format = match format.split_once("\n\n") {
        Some((head, hint)) => format!("{head}\n\n{}", hint.replace("\r\n", " ").replace('\n', " ")),
        None => format.to_owned(),
    };
    let format = format.as_str();
    let mut out = String::new();
    let mut args = [language, layout].into_iter();
    let mut rest = format;
    while let Some(i) = rest.find("%s") {
        out.push_str(&rest[..i]);
        out.push_str(args.next().unwrap_or(""));
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// The badge for the current profile, or None when Windows would not show one.
pub fn badge(p: &Profile, count: u32, forced: bool, keyboard_pattern: &str, tip_format: &str) -> Option<Badge> {
    if !shown(count, forced) || p.abbrev.is_empty() {
        return None;
    }
    let layout = bare_layout(keyboard_pattern, &p.layout);
    let tip = if tip_format.contains("%s") {
        tip(tip_format, &p.language, layout)
    } else {
        format!("{}\n{layout}", p.language)
    };
    Some(Badge { top: p.abbrev.clone(), bottom: p.short.clone().filter(|s| !s.is_empty()), tip })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYBOARD: &str = "%1!s! keyboard";
    const TIP: &str = "%s\n%s\n\nTo switch input methods, press\nWindows key+Space.";

    fn intl() -> Profile {
        Profile {
            id: 0xf001040c,
            abbrev: "FRA".into(),
            language: "French (France)".into(),
            short: Some("INTL".into()),
            layout: "United States-International keyboard".into(),
        }
    }

    #[test]
    fn two_keyboards_show_the_language_over_the_layout() {
        let b = badge(&intl(), 2, false, KEYBOARD, TIP).unwrap();
        assert_eq!(b.top, "FRA");
        assert_eq!(b.bottom.as_deref(), Some("INTL"));
        assert_eq!(
            b.tip,
            "French (France)\nUnited States-International\n\nTo switch input methods, press Windows key+Space."
        );
    }

    #[test]
    fn one_keyboard_shows_nothing_unless_the_control_asks() {
        assert_eq!(badge(&intl(), 1, false, KEYBOARD, TIP), None);
        assert_eq!(badge(&intl(), 0, false, KEYBOARD, TIP), None);
        assert!(badge(&intl(), 1, true, KEYBOARD, TIP).is_some());
        assert!(shown(3, false));
    }

    #[test]
    fn a_language_with_one_layout_has_one_line() {
        let p = Profile { short: None, ..intl() };
        assert_eq!(badge(&p, 2, false, KEYBOARD, TIP).unwrap().bottom, None);
        let p = Profile { short: Some(String::new()), ..intl() };
        assert_eq!(badge(&p, 2, false, KEYBOARD, TIP).unwrap().bottom, None);
    }

    #[test]
    fn the_layout_name_loses_the_controls_wording() {
        assert_eq!(bare_layout(KEYBOARD, "French (Legacy, AZERTY) keyboard"), "French (Legacy, AZERTY)");
        assert_eq!(bare_layout("Clavier %1!s!", "Clavier Français (AZERTY)"), "Français (AZERTY)");
        assert_eq!(bare_layout(KEYBOARD, "Microsoft Pinyin"), "Microsoft Pinyin", "an IME keeps its name");
        assert_eq!(bare_layout("", "US"), "US");
        assert_eq!(bare_layout("%1!s!", "US"), "US");
        assert_eq!(bare_layout(KEYBOARD, " keyboard"), " keyboard", "never an empty name");
    }

    #[test]
    fn without_windows_strings_the_tip_still_names_both() {
        assert_eq!(tip(TIP, "a", "b"), "a\nb\n\nTo switch input methods, press Windows key+Space.");
        assert_eq!(tip("%s - %s", "a", "b"), "a - b");
        assert_eq!(badge(&intl(), 2, false, "", "").unwrap().tip, "French (France)\nUnited States-International keyboard");
    }

    #[test]
    fn the_button_is_44_wide_unless_a_line_needs_more() {
        assert_eq!(width(21.0), MIN_W);
        assert_eq!(width(40.3), 57.0);
    }
}
