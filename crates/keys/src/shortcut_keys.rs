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

/// First id handed to RegisterHotKey; the guard and the other parts use none in this range.
pub const FIRST_ID: i32 = 0x5300;
/// Last id an application may register (0xC000 and up are for DLLs).
pub const LAST_ID: i32 = 0xBFFF;

/// One registered shortcut key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub id: i32,
    pub chord: Chord,
    pub lnk: String,
}

/// The new bindings of a rescan, and the shortcuts left without an id.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Assigned {
    pub register: Vec<Binding>,
    pub skipped: Vec<String>,
}

/// The hotkey ids of the registered shortcut keys across rescans. An unchanged binding keeps its
/// id. New bindings take a fresh id first, so a WM_HOTKEY still queued from an earlier
/// registration cannot name a different shortcut. An id RegisterHotKey refused was never live
/// and is handed out again at once; a retired id comes back only once the host has unregistered
/// it and removed its queued messages (`drained`), when the fresh ids run out.
#[derive(Debug)]
pub struct Ids {
    next: i32,
    last: i32,
    bound: Vec<Binding>,
    /// Refused by RegisterHotKey: never registered, no message can carry them.
    free: Vec<i32>,
    /// Retired, awaiting a successful unregister and queue drain.
    retired: Vec<i32>,
    /// Unregistered and drained.
    reusable: Vec<i32>,
}

impl Default for Ids {
    fn default() -> Self {
        Self::with_range(FIRST_ID, LAST_ID)
    }
}

impl Ids {
    pub fn with_range(first: i32, last: i32) -> Self {
        Self { next: first, last, bound: Vec::new(), free: Vec::new(), retired: Vec::new(), reusable: Vec::new() }
    }

    /// First step of a rescan: forgets the bindings missing from the new plan's keys
    /// (`Plan::keys`) and returns their ids, including those still pending from earlier scans.
    pub fn retire(&mut self, keys: &[(Chord, String)]) -> &[i32] {
        let (kept, retired): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.bound).into_iter().partition(|b| keys.iter().any(|(c, l)| *c == b.chord && *l == b.lnk));
        self.bound = kept;
        self.retired.extend(retired.into_iter().map(|b| b.id));
        &self.retired
    }

    /// Reclaims only the ids successfully unregistered before the caller drained WM_HOTKEY.
    pub fn drained(&mut self, unregistered: &[i32]) {
        self.retired.retain(|id| {
            if unregistered.contains(id) {
                self.reusable.push(*id);
                return false;
            }
            true
        });
    }

    /// Last step: an id for each key not bound yet. The caller registers `register` and reports
    /// each refusal with `failed`.
    pub fn assign(&mut self, keys: &[(Chord, String)]) -> Assigned {
        let mut a = Assigned::default();
        for (chord, lnk) in keys {
            if self.bound.iter().any(|b| b.chord == *chord && b.lnk == *lnk) {
                continue;
            }
            let Some(id) = self.take_id() else {
                a.skipped.push(lnk.clone());
                continue;
            };
            let b = Binding { id, chord: *chord, lnk: lnk.clone() };
            a.register.push(b.clone());
            self.bound.push(b);
        }
        a
    }

    fn take_id(&mut self) -> Option<i32> {
        if let Some(id) = self.free.pop() {
            return Some(id);
        }
        if self.next <= self.last {
            self.next += 1;
            return Some(self.next - 1);
        }
        self.reusable.pop()
    }

    /// RegisterHotKey refused `id` (another app holds the chord).
    pub fn failed(&mut self, id: i32) {
        let before = self.bound.len();
        self.bound.retain(|b| b.id != id);
        if self.bound.len() != before {
            self.free.push(id);
        }
    }

    /// The shortcut a WM_HOTKEY opens: the binding with id `wparam` whose chord is the one the
    /// message carries in `lparam` (modifiers in the low word, virtual key in the high word).
    pub fn dispatch(&self, wparam: usize, lparam: isize) -> Option<&str> {
        let carried = Chord { mods: (lparam & 0xffff) as u32, vk: ((lparam >> 16) & 0xffff) as u32 };
        self.bound.iter().find(|b| b.id as usize == wparam && b.chord == carried).map(|b| b.lnk.as_str())
    }

    pub fn len(&self) -> usize {
        self.bound.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bound.is_empty()
    }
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

    fn keys(list: &[(u16, &str)]) -> Vec<(Chord, String)> {
        list.iter().map(|(h, l)| (chord(*h).unwrap(), l.to_string())).collect()
    }

    /// A rescan as the host runs it.
    fn update(ids: &mut Ids, keys: &[(Chord, String)]) -> (Vec<i32>, Vec<Binding>) {
        let retired = ids.retire(keys).to_vec();
        ids.drained(&retired);
        (retired, ids.assign(keys).register)
    }

    fn lp(c: Chord) -> isize {
        (c.mods | (c.vk << 16)) as isize
    }

    #[test]
    fn unchanged_bindings_keep_their_id_and_retired_ids_are_never_reused() {
        let mut ids = Ids::default();
        let first = update(&mut ids, &keys(&[(CTRL_ALT | 0x42, "B.lnk"), (CTRL_ALT | 0x43, "C.lnk")]));
        assert_eq!(first.0, Vec::<i32>::new());
        let (b, c) = (first.1[0].clone(), first.1[1].clone());
        // A.lnk appears before B.lnk in scan order; C.lnk is gone.
        let second = update(&mut ids, &keys(&[(CTRL_ALT | 0x41, "A.lnk"), (CTRL_ALT | 0x42, "B.lnk")]));
        assert_eq!(second.0, vec![c.id], "only C.lnk's key is unregistered");
        assert_eq!(second.1.len(), 1, "B.lnk stays registered");
        let a = second.1[0].clone();
        assert!(a.id != b.id && a.id != c.id, "a retired or live id is never reused");
        assert_eq!(ids.dispatch(b.id as usize, lp(b.chord)), Some("B.lnk"));
        assert_eq!(ids.dispatch(a.id as usize, lp(a.chord)), Some("A.lnk"));
        assert_eq!(ids.dispatch(c.id as usize, lp(c.chord)), None, "queued key of a retired binding");
        // The same chord moving to another shortcut is a new binding.
        let third = update(&mut ids, &keys(&[(CTRL_ALT | 0x41, "A.lnk"), (CTRL_ALT | 0x42, "D.lnk")]));
        assert_eq!(third.0, vec![b.id]);
        assert_eq!(third.1.len(), 1);
        assert!(third.1[0].id > a.id, "fresh ids first, even with retired ones drained");
        assert_eq!(ids.dispatch(b.id as usize, lp(b.chord)), None);
    }

    #[test]
    fn a_hotkey_launches_only_when_its_chord_matches_the_binding() {
        let mut ids = Ids::default();
        let (_, u) = update(&mut ids, &keys(&[(CTRL_ALT | 0x42, "B.lnk")]));
        let b = &u[0];
        assert_eq!(ids.dispatch(b.id as usize, lp(b.chord)), Some("B.lnk"));
        let other = Chord { mods: MOD_CONTROL | MOD_ALT, vk: 0x41 };
        assert_eq!(ids.dispatch(b.id as usize, lp(other)), None, "another key");
        assert_eq!(ids.dispatch(b.id as usize, lp(Chord { mods: MOD_CONTROL, vk: 0x42 })), None, "other modifiers");
    }

    #[test]
    fn a_refused_registration_is_forgotten_and_does_not_burn_its_id() {
        let mut ids = Ids::default();
        let (_, u) = update(&mut ids, &keys(&[(CTRL_ALT | 0x42, "B.lnk")]));
        ids.failed(u[0].id);
        assert!(ids.is_empty());
        for _ in 0..3 {
            let (retired, again) = update(&mut ids, &keys(&[(CTRL_ALT | 0x42, "B.lnk")]));
            assert_eq!(retired, Vec::<i32>::new());
            assert_eq!(again.len(), 1, "tried again on the next rescan");
            assert_eq!(again[0].id, u[0].id, "the refused id was never live, so it is reused");
            ids.failed(again[0].id);
        }
    }

    #[test]
    fn a_full_range_recovers_once_retired_ids_are_drained() {
        let mut ids = Ids::with_range(1, 2);
        let a = (CTRL_ALT | 0x41, "A.lnk");
        let b = (CTRL_ALT | 0x42, "B.lnk");
        let c = (CTRL_ALT | 0x43, "C.lnk");
        let (_, first) = update(&mut ids, &keys(&[a, b]));
        assert_eq!(first.iter().map(|b| b.id).collect::<Vec<_>>(), [1, 2]);
        // A.lnk is gone: before the host drains its queue, the id stays out of use.
        let retired = ids.retire(&keys(&[b, c])).to_vec();
        assert_eq!(retired, [1]);
        let early = ids.assign(&keys(&[b, c]));
        assert_eq!(early.register, []);
        assert_eq!(early.skipped, ["C.lnk"], "reported, not silently dropped");
        ids.drained(&retired);
        let late = ids.assign(&keys(&[b, c]));
        assert_eq!(late.register.iter().map(|b| (b.id, b.lnk.as_str())).collect::<Vec<_>>(), [(1, "C.lnk")]);
        // A message for A.lnk queued under id 1 still cannot open C.lnk.
        assert_eq!(ids.dispatch(1, lp(chord(a.0).unwrap())), None);
        assert_eq!(ids.dispatch(1, lp(chord(c.0).unwrap())), Some("C.lnk"));
    }

    #[test]
    fn a_failed_unregistration_stays_pending_until_a_later_drain() {
        let mut ids = Ids::with_range(1, 1);
        let before = keys(&[(CTRL_ALT | 0x41, "Before.lnk")]);
        let after = keys(&[(CTRL_ALT | 0x41, "After.lnk")]);
        let (_, initial) = update(&mut ids, &before);
        assert_eq!(initial[0].id, 1);

        assert_eq!(ids.retire(&after), [1]);
        ids.drained(&[]);
        assert!(ids.assign(&after).register.is_empty(), "a still-registered ID cannot be reused");
        assert_eq!(ids.dispatch(1, lp(before[0].0)), None);

        let retry = ids.retire(&after).to_vec();
        assert_eq!(retry, [1]);
        ids.drained(&retry);
        assert_eq!(ids.assign(&after).register[0].id, 1);
        assert_eq!(ids.dispatch(1, lp(after[0].0)), Some("After.lnk"));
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
