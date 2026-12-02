//! The "Shortcut key" of .lnk files (IShellLink::GetHotkey), which Explorer registers globally for
//! the shortcuts on the Desktop (user, then public) and in the Start Menu (user, then common,
//! recursive). Plain logic, tested on any OS: the hotkey word to a RegisterHotKey chord, the
//! first-come-wins plan across the scanned shortcuts, and the debounce of folder changes.

use std::time::{Duration, Instant};

/// RegisterHotKey's modifier bits.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
/// IShellLink's hotkey modifier bits, in the high byte of the word.
const HOTKEYF_SHIFT: u16 = 0x1;
const HOTKEYF_CONTROL: u16 = 0x2;
const HOTKEYF_ALT: u16 = 0x4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: u32,
    pub vk: u32,
}

/// A shortcut's hotkey word as a chord; None when the shortcut has no key.
pub fn chord(hotkey: u16) -> Option<Chord> {
    let vk = u32::from(hotkey & 0xff);
    if vk == 0 {
        return None;
    }
    let flags = hotkey >> 8;
    let mut mods = 0;
    for (flag, m) in [(HOTKEYF_SHIFT, MOD_SHIFT), (HOTKEYF_CONTROL, MOD_CONTROL), (HOTKEYF_ALT, MOD_ALT)] {
        if flags & flag != 0 {
            mods |= m;
        }
    }
    Some(Chord { mods, vk })
}

/// Readable chord for the log, such as `Ctrl+Alt+0x52`.
pub fn describe(c: Chord) -> String {
    let mut s = String::new();
    for (m, name) in [(MOD_CONTROL, "Ctrl+"), (MOD_ALT, "Alt+"), (MOD_SHIFT, "Shift+")] {
        if c.mods & m != 0 {
            s.push_str(name);
        }
    }
    s.push_str(&format!("{:#04x}", c.vk));
    s
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// What to register, in scan order.
    pub keys: Vec<(Chord, String)>,
    /// Shortcuts skipped because an earlier one holds their chord: (skipped, holder).
    pub clashes: Vec<(String, String)>,
}

/// Every shortcut with a key, in scan order (folders in Explorer's order, files sorted within a
/// folder): the first one to claim a chord wins it, later ones are skipped.
pub fn plan(found: &[(String, u16)]) -> Plan {
    let mut plan = Plan::default();
    for (path, hotkey) in found {
        let Some(c) = chord(*hotkey) else { continue };
        match plan.keys.iter().find(|(k, _)| *k == c) {
            Some((_, holder)) => plan.clashes.push((path.clone(), holder.clone())),
            None => plan.keys.push((c, path.clone())),
        }
    }
    plan
}

/// True for a file name Explorer reads a hotkey from.
pub fn is_shortcut(name: &str) -> bool {
    name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".lnk")
}

/// Folder changes come in bursts (an installer writes many shortcuts): rescan once they stop.
#[derive(Debug, Default)]
pub struct Debounce {
    last: Option<Instant>,
}

pub const QUIET: Duration = Duration::from_millis(500);

impl Debounce {
    pub fn changed(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// How long to wait before the rescan, None when nothing is pending.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.last.map(|t| QUIET.saturating_sub(now.duration_since(t)))
    }

    /// True once, when the changes have been quiet long enough.
    pub fn due(&mut self, now: Instant) -> bool {
        if self.wait(now) == Some(Duration::ZERO) {
            self.last = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL_ALT: u16 = (HOTKEYF_CONTROL | HOTKEYF_ALT) << 8;

    #[test]
    fn hotkey_word_becomes_a_register_hotkey_chord() {
        assert_eq!(chord(CTRL_ALT | 0x52), Some(Chord { mods: MOD_CONTROL | MOD_ALT, vk: 0x52 }));
        assert_eq!(chord(((HOTKEYF_SHIFT | HOTKEYF_CONTROL | HOTKEYF_ALT) << 8) | 0x70), Some(Chord { mods: 7, vk: 0x70 }));
        // HOTKEYF_EXT (8) carries no RegisterHotKey modifier.
        assert_eq!(chord((0x8 << 8) | 0x7a), Some(Chord { mods: 0, vk: 0x7a }));
        assert_eq!(chord(0), None);
        assert_eq!(chord(CTRL_ALT), None);
        assert_eq!(describe(chord(CTRL_ALT | 0x52).unwrap()), "Ctrl+Alt+0x52");
    }

    #[test]
    fn first_shortcut_wins_a_clash_and_keyless_ones_are_ignored() {
        let found = vec![
            (r"Desktop\Resolution.lnk".to_string(), CTRL_ALT | 0x52),
            (r"Desktop\Notes.lnk".to_string(), 0),
            (r"Public\Desktop\Other.lnk".to_string(), CTRL_ALT | 0x52),
            (r"Start Menu\Programs\Tool.lnk".to_string(), CTRL_ALT | 0x54),
        ];
        let p = plan(&found);
        assert_eq!(
            p.keys,
            vec![
                (Chord { mods: 3, vk: 0x52 }, r"Desktop\Resolution.lnk".to_string()),
                (Chord { mods: 3, vk: 0x54 }, r"Start Menu\Programs\Tool.lnk".to_string()),
            ]
        );
        assert_eq!(p.clashes, vec![(r"Public\Desktop\Other.lnk".to_string(), r"Desktop\Resolution.lnk".to_string())]);
    }

    #[test]
    fn only_lnk_files_are_read() {
        assert!(is_shortcut("Resolution.lnk"));
        assert!(is_shortcut("A.LNK"));
        assert!(!is_shortcut(".lnk"));
        assert!(!is_shortcut("site.url"));
        assert!(!is_shortcut("é.txt"));
    }

    #[test]
    fn rescan_waits_for_the_changes_to_stop() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        assert_eq!(d.wait(t0), None);
        assert!(!d.due(t0));
        d.changed(t0);
        assert!(!d.due(t0 + Duration::from_millis(300)));
        d.changed(t0 + Duration::from_millis(300));
        assert!(!d.due(t0 + Duration::from_millis(600)));
        assert_eq!(d.wait(t0 + Duration::from_millis(600)), Some(Duration::from_millis(200)));
        assert!(d.due(t0 + Duration::from_millis(800)));
        assert!(!d.due(t0 + Duration::from_millis(900)));
    }
}
