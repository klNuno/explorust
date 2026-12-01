//! App and shortcut identities used to match Taskband records.

use std::{borrow::Borrow, collections::HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const PIN_RESOLUTION_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub target: String,
    pub arguments: String,
}

#[derive(Clone, Debug)]
pub struct PinIdentity {
    pub key: String,
    pub shortcut: Option<Shortcut>,
}

/// Select the one record for an app. A legacy shortcut has an executable path as
/// its key, so distinguishing launch variants also requires its arguments.
pub fn matching_pin<T, I: Borrow<PinIdentity>>(
    pins: impl IntoIterator<Item = (T, I)>,
    id: &str,
    shortcut: Option<&Shortcut>,
) -> Option<T> {
    let mut legacy = None;
    for (item, pin) in pins {
        let pin = pin.borrow();
        let link = pin.shortcut.as_ref().filter(|link| link.target.eq_ignore_ascii_case(&pin.key));
        if link.is_none() && pin.key.eq_ignore_ascii_case(id) {
            return Some(item);
        }
        if legacy.is_none()
            && let Some((link, app)) = link.zip(shortcut)
            && link.target.eq_ignore_ascii_case(&app.target)
            && link.arguments == app.arguments
        {
            legacy = Some(item);
        }
    }
    legacy
}

/// Already resolved records shared by the shell's taskbar and Start threads.
pub static TASKBAR_PINS: LazyLock<Mutex<ResolvedPins>> = LazyLock::new(Mutex::default);

#[derive(Default)]
pub struct ResolvedPins {
    available: bool,
    entries: HashMap<Vec<u8>, PinIdentity>,
    pending: HashMap<Vec<u8>, Instant>,
}

impl ResolvedPins {
    pub fn replace(&mut self, pidls: &[Vec<u8>]) {
        self.replace_at(pidls, Instant::now());
    }

    fn replace_at(&mut self, pidls: &[Vec<u8>], now: Instant) {
        self.available = true;
        self.pending.retain(|pidl, _| pidls.contains(pidl));
        self.entries.retain(|pidl, _| pidls.contains(pidl));
        for pidl in pidls {
            if !self.entries.contains_key(pidl) {
                self.pending.entry(pidl.clone()).or_insert(now);
            }
        }
    }

    pub fn resolved(&mut self, pidl: &[u8], identity: PinIdentity) {
        self.pending.remove(pidl);
        self.entries.insert(pidl.to_vec(), identity);
    }

    pub fn unavailable(&mut self, pidl: &[u8]) {
        self.pending.remove(pidl);
        self.entries.remove(pidl);
    }

    pub fn is_pinned(&self, id: &str, shortcut: Option<&Shortcut>) -> Option<bool> {
        self.is_pinned_at(id, shortcut, Instant::now())
    }

    fn is_pinned_at(&self, id: &str, shortcut: Option<&Shortcut>, now: Instant) -> Option<bool> {
        let matched = matching_pin(self.entries.values().map(|pin| ((), pin)), id, shortcut).is_some();
        // A hung shortcut must not hide the action indefinitely. The pin worker reads
        // fresh identities and revalidates the request before changing Taskband.
        let checking = self.pending.values().any(|since| now.duration_since(*since) < PIN_RESOLUTION_GRACE);
        (matched || (self.available && !checking)).then_some(matched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Apps\Tool.exe";

    fn shortcut(arguments: &str) -> Shortcut {
        Shortcut { target: EXE.into(), arguments: arguments.into() }
    }

    fn pin(key: &str, arguments: &str) -> PinIdentity {
        PinIdentity { key: key.into(), shortcut: Some(shortcut(arguments)) }
    }

    #[test]
    fn exact_app_id_wins_over_legacy_shortcuts() {
        let pins = [pin(EXE, "--profile B"), pin("Vendor.ProfileA", "--profile A"), pin(EXE, "--profile A")];
        assert_eq!(
            matching_pin(pins.iter().enumerate(), "vendor.profilea", Some(&shortcut("--profile A"))),
            Some(1)
        );
    }

    #[test]
    fn legacy_match_requires_the_same_target_and_arguments() {
        let pins = [pin(EXE, "--profile B"), pin(EXE, "--profile A")];
        assert_eq!(
            matching_pin(pins.iter().enumerate(), "vendor.profilea", Some(&shortcut("--profile A"))),
            Some(1)
        );
        assert!(
            matching_pin(pins.iter().enumerate(), "vendor.profilea", Some(&shortcut(""))).is_none()
        );
    }

    #[test]
    fn a_refresh_keeps_resolved_state_available_without_waiting_for_other_links() {
        let mut cache = ResolvedPins::default();
        let ready = vec![1];
        let removed = vec![2];
        let pending = vec![3];
        assert_eq!(cache.is_pinned("vendor.ready", None), None);
        cache.replace(&[ready.clone(), removed.clone()]);
        cache.resolved(&ready, pin("vendor.ready", ""));
        cache.resolved(&removed, pin("vendor.removed", ""));
        cache.replace(&[pending, ready]);
        assert_eq!(cache.is_pinned("vendor.ready", None), Some(true));
        assert_eq!(cache.is_pinned("vendor.removed", None), None);
    }

    #[test]
    fn a_negative_pin_state_waits_for_all_identities() {
        let mut cache = ResolvedPins::default();
        cache.replace(&[vec![1], vec![2]]);
        assert_eq!(cache.is_pinned("vendor.app", None), None);
        cache.resolved(&[1], pin("vendor.app", ""));
        assert_eq!(cache.is_pinned("vendor.app", None), Some(true));
        assert_eq!(cache.is_pinned("vendor.other", None), None);
        cache.unavailable(&[2]);
        assert_eq!(cache.is_pinned("vendor.other", None), Some(false));
    }

    #[test]
    fn a_blocked_identity_cannot_hide_pin_forever_through_refreshes() {
        let mut cache = ResolvedPins::default();
        let now = Instant::now();
        let pidls = [vec![1], vec![2]];
        cache.replace_at(&pidls, now);
        cache.resolved(&[1], pin("vendor.ready", ""));
        let before_timeout = now + PIN_RESOLUTION_GRACE - Duration::from_millis(1);
        cache.replace_at(&pidls, before_timeout);
        assert_eq!(cache.is_pinned_at("vendor.other", None, before_timeout), None);
        let timeout = now + PIN_RESOLUTION_GRACE;
        assert_eq!(cache.is_pinned_at("vendor.other", None, timeout), Some(false));
        assert_eq!(cache.is_pinned_at("vendor.ready", None, timeout), Some(true));
    }
}
