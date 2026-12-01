use crate::model::{Group, Hwnd, PinKey};
use crate::task_windows::EXPLORER_KEY;
use std::collections::HashSet;

pub struct Pin<T> {
    pub source: Option<usize>,
    pub key: String,
    pub item: Option<T>,
}

pub enum Focus {
    Start,
    /// `win`: the group's first window, to follow a running app a resolved pin absorbs.
    App { key: String, source: Option<usize>, win: Option<Hwnd> },
    ReloadingApp {
        key: Option<String>,
        pidl: Option<Vec<u8>>,
        win: Option<Hwnd>,
    },
}

impl Focus {
    pub fn at<T>(slot: usize, groups: &[Group], pins: &[Pin<T>]) -> Self {
        if slot == 0 {
            return Self::Start;
        }
        let group = &groups[slot - 1];
        Self::App {
            key: group.key.clone(),
            source: group.pin.and_then(|p| pins[p].source),
            win: group.wins.first().copied(),
        }
    }

    pub fn slot<T>(&self, groups: &[Group], pins: &[Pin<T>], pidls: &[Vec<u8>]) -> Option<usize> {
        let (key, win) = match self {
            Self::Start => return Some(0),
            Self::App { key, win, .. } => (Some(key), *win),
            Self::ReloadingApp { key, win, .. } => (key.as_ref(), *win),
        };
        groups
            .iter()
            .position(|g| g.pin.is_some_and(|p| self.matches_pin(&pins[p], pidls)))
            .or_else(|| key.and_then(|key| groups.iter().position(|g| g.key == *key)))
            .or_else(|| win.and_then(|w| groups.iter().position(|g| g.wins.contains(&w))))
            .map(|i| i + 1)
    }

    fn matches_pin<T>(&self, pin: &Pin<T>, pidls: &[Vec<u8>]) -> bool {
        let Some(source) = pin.source else {
            return false;
        };
        match self {
            Self::App { source: old, .. } => *old == Some(source),
            Self::ReloadingApp { pidl, .. } => {
                pin.item.is_some()
                    && pidl
                        .as_ref()
                        .is_some_and(|pidl| pidls.get(source) == Some(pidl))
            }
            Self::Start => false,
        }
    }

    pub fn reconcile<T>(
        focus: &mut Option<Self>,
        groups: &[Group],
        pins: &[Pin<T>],
        pidls: &[Vec<u8>],
    ) {
        let Some(selected) = focus.as_ref() else {
            return;
        };
        if let Some(slot) = selected.slot(groups, pins, pidls) {
            if let Self::ReloadingApp {
                pidl: Some(pidl), ..
            } = selected
                && pidls.contains(pidl)
                && !groups[slot - 1]
                    .pin
                    .is_some_and(|p| selected.matches_pin(&pins[p], pidls))
            {
                // A running group matched the key while the same native record is still resolving.
                return;
            }
            // Refresh the key as well as the slot when a pin learns its app identity.
            *focus = Some(Self::at(slot, groups, pins));
        } else if !matches!(focus, Some(Self::ReloadingApp { .. })) {
            *focus = None;
        }
    }
}

pub fn replace_native<T>(
    pins: &mut Vec<Pin<T>>,
    focus: &mut Option<Focus>,
    previous: &[Vec<u8>],
    count: usize,
) {
    if let Some(Focus::App {
        key,
        source: Some(source),
        win,
    }) = focus
    {
        // The incoming list can reuse the same slot for a different app.
        let key = (!key.starts_with('\0')).then(|| std::mem::take(key));
        *focus = Some(Focus::ReloadingApp {
            key,
            pidl: previous.get(*source).cloned(),
            win: *win,
        });
    }
    pins.retain(|pin| pin.source.is_none());
    pins.splice(..0, placeholders(count));
}

pub fn placeholders<T>(count: usize) -> Vec<Pin<T>> {
    (0..count)
        .map(|slot| Pin {
            source: Some(slot),
            // Neither an AUMID nor a path can contain a NUL.
            key: format!("\0pin{slot}"),
            item: None,
        })
        .collect()
}

pub fn resolve<T>(pins: &mut Vec<Pin<T>>, slot: usize, item: Option<(String, T)>) -> bool {
    let Some(index) = pins.iter().position(|pin| pin.source == Some(slot)) else {
        return false;
    };
    if let Some((key, item)) = item {
        pins[index].key = key;
        pins[index].item = Some(item);
    } else {
        pins.remove(index);
    }
    true
}

#[cfg(any(windows, test))]
pub(crate) fn group_key(mut key: String, target: Option<&str>, arguments: &str) -> String {
    // Executable-keyed shortcuts can launch different profiles of the same program.
    // A real AppUserModelID or a bare executable keeps its usual window grouping key.
    if !arguments.is_empty() && target == Some(key.as_str()) {
        key.push('\0');
        key.push_str(arguments);
    }
    key
}

pub fn model_keys<T>(
    pins: &mut Vec<Pin<T>>,
    mut focus: Option<&mut Focus>,
    is_explorer: impl Fn(&T) -> bool,
    target: impl Fn(&T) -> Option<String>,
) -> Vec<PinKey> {
    let mut keys = HashSet::new();
    pins.retain_mut(|pin| {
        if pin.key != EXPLORER_KEY && pin.item.as_ref().is_some_and(&is_explorer) {
            pin.key = EXPLORER_KEY.to_owned();
        }
        let keep = keys.insert(pin.key.clone());
        if !keep
            && let Some(Focus::App { key, source, .. }) = focus.as_deref_mut()
            && source.is_some()
            && *source == pin.source
        {
            // The selected source is disappearing. Follow its group to the surviving pin.
            key.clone_from(&pin.key);
            *source = None;
        }
        keep
    });
    pins.iter().map(|p| PinKey { key: p.key.clone(), target: p.item.as_ref().and_then(&target) }).collect()
}

#[derive(Clone, Copy)]
pub enum Read {
    Shortcut,
    Identity,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadUpdate {
    Publish,
    Merge,
    Remove,
    Skip,
}

#[derive(Default)]
pub struct Reads {
    shortcut: Option<bool>,
    identity: Option<bool>,
}

impl Reads {
    pub fn complete(&mut self, read: Read, found: bool) -> ReadUpdate {
        let (current, other) = match read {
            Read::Shortcut => (&mut self.shortcut, self.identity),
            Read::Identity => (&mut self.identity, self.shortcut),
        };
        *current = Some(found);
        match (read, found, other) {
            (Read::Shortcut, true, Some(true)) => ReadUpdate::Merge,
            (_, true, _) => ReadUpdate::Publish,
            (_, false, Some(false)) => ReadUpdate::Remove,
            (_, false, _) => ReadUpdate::Skip,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn desktop_shortcuts_with_different_arguments_have_separate_buttons() {
        let exe = r"c:\apps\tool.exe";
        let mut pins = placeholders(2);
        let mut model = Model::default();
        for (slot, arguments) in ["--profile B", ""].into_iter().enumerate() {
            let key = group_key(exe.to_owned(), Some(exe), arguments);
            resolve(&mut pins, slot, Some((key, exe)));
        }
        model.pins = model_keys(&mut pins, None, |_| false, |target| Some((*target).to_owned()));
        model.upsert(42, exe);

        let groups = model.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].pin, Some(0));
        assert!(groups[0].wins.is_empty());
        assert_eq!(groups[1].pin, Some(1));
        assert_eq!(groups[1].wins, [42]);
    }

    #[test]
    fn focus_follows_the_same_pidl_after_its_key_changes() {
        let previous = [vec![1], vec![2]];
        let current = [vec![2], vec![1]];
        let mut pins = placeholders(2);
        let mut model = Model::default();
        resolve(&mut pins, 0, Some((r"c:\pins\app.lnk".into(), ())));
        resolve(&mut pins, 1, Some(("notes".into(), ())));
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        let mut focus = Some(Focus::at(1, &model.groups(), &pins));

        replace_native(&mut pins, &mut focus, &previous, current.len());
        resolve(&mut pins, 0, Some(("notes".into(), ())));
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        Focus::reconcile(&mut focus, &model.groups(), &pins, &current);
        assert_eq!(
            focus
                .as_ref()
                .unwrap()
                .slot(&model.groups(), &pins, &current),
            None
        );

        resolve(&mut pins, 1, Some(("vendor.app".into(), ())));
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        Focus::reconcile(&mut focus, &model.groups(), &pins, &current);
        assert_eq!(
            focus
                .as_ref()
                .unwrap()
                .slot(&model.groups(), &pins, &current),
            Some(2)
        );
    }

    #[test]
    fn reloading_pins_keeps_focus_on_the_same_app() {
        let mut pins = placeholders(3);
        let mut model = Model::default();
        for (slot, key) in ["edge", "calculator", "notes"].into_iter().enumerate() {
            resolve(&mut pins, slot, Some((key.into(), ())));
        }
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        let mut focus = Some(Focus::at(2, &model.groups(), &pins));

        replace_native(&mut pins, &mut focus, &[], 2);
        resolve(&mut pins, 1, Some(("notes".into(), ())));
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        Focus::reconcile(&mut focus, &model.groups(), &pins, &[]);
        assert_eq!(
            focus
                .as_ref()
                .and_then(|f| f.slot(&model.groups(), &pins, &[])),
            None
        );

        resolve(&mut pins, 0, Some(("calculator".into(), ())));
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        Focus::reconcile(&mut focus, &model.groups(), &pins, &[]);
        assert_eq!(
            focus
                .as_ref()
                .and_then(|f| f.slot(&model.groups(), &pins, &[])),
            Some(1)
        );
    }

    #[test]
    fn explorer_shortcut_and_files_share_one_group() {
        let mut pins = placeholders(1);
        let mut model = Model::default();
        model.upsert(42, EXPLORER_KEY);
        resolve(&mut pins, 0, Some((r"c:\windows\explorer.exe".into(), true)));

        model.pins = model_keys(&mut pins, None, |explorer| *explorer, |_| None);
        let groups = model.groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(model.click(&groups[0], false), crate::model::Action::Activate(42));
    }

    #[test]
    fn late_explorer_identity_merges_with_the_files_group() {
        let mut pins = placeholders(2);
        let mut model = Model::default();
        model.upsert(42, EXPLORER_KEY);
        resolve(&mut pins, 0, Some((r"c:\links\open files.lnk".into(), false)));
        resolve(&mut pins, 1, Some((EXPLORER_KEY.into(), true)));
        model.pins = model_keys(&mut pins, None, |explorer| *explorer, |_| None);
        let mut focus = Focus::at(1, &model.groups(), &pins);

        pins[0].item = Some(true);
        model.pins = model_keys(&mut pins, Some(&mut focus), |explorer| *explorer, |_| None);
        let groups = model.groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(pins[0].source, Some(0));
        assert_eq!(focus.slot(&groups, &pins, &[]), Some(1));
        assert_eq!(model.click(&groups[0], false), crate::model::Action::Activate(42));
    }

    #[test]
    fn focus_follows_a_selected_explorer_alias_to_the_surviving_pin() {
        let mut pins = placeholders(2);
        let mut model = Model::default();
        model.upsert(42, EXPLORER_KEY);
        resolve(&mut pins, 0, Some((EXPLORER_KEY.into(), true)));
        resolve(&mut pins, 1, Some((r"c:\links\open files.lnk".into(), false)));
        model.pins = model_keys(&mut pins, None, |explorer| *explorer, |_| None);
        let mut focus = Focus::at(2, &model.groups(), &pins);

        pins[1].item = Some(true);
        model.pins = model_keys(&mut pins, Some(&mut focus), |explorer| *explorer, |_| None);
        let groups = model.groups();
        assert_eq!(pins[0].source, Some(0));
        let slot = focus.slot(&groups, &pins, &[]);
        assert_eq!(slot, Some(1));
        assert_eq!(model.click(&groups[slot.unwrap() - 1], false), crate::model::Action::Activate(42));
    }

    #[test]
    fn focus_follows_a_selected_placeholder_resolving_to_explorer() {
        let mut pins = placeholders(2);
        let mut model = Model::default();
        resolve(&mut pins, 0, Some((EXPLORER_KEY.into(), true)));
        model.pins = model_keys(&mut pins, None, |explorer| *explorer, |_| None);
        let mut focus = Focus::at(2, &model.groups(), &pins);

        resolve(&mut pins, 1, Some((r"c:\windows\explorer.exe".into(), true)));
        model.pins = model_keys(&mut pins, Some(&mut focus), |explorer| *explorer, |_| None);
        assert_eq!(pins[0].source, Some(0));
        assert_eq!(focus.slot(&model.groups(), &pins, &[]), Some(1));
    }

    #[test]
    fn removing_a_placeholder_keeps_focus_on_the_same_running_app() {
        let mut pins: Vec<Pin<()>> = placeholders(1);
        let mut model = Model::default();
        model.upsert(10, "notes");
        model.upsert(11, "calculator");
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        let focus = Focus::at(2, &model.groups(), &pins);

        assert!(resolve(&mut pins, 0, None));
        model.pins.clear();
        assert_eq!(focus.slot(&model.groups(), &pins, &[]), Some(1));
        model.remove(10);
        assert_eq!(focus.slot(&model.groups(), &pins, &[]), None);
    }

    #[test]
    fn a_placeholder_keeps_focus_when_it_learns_its_identity() {
        let mut pins = placeholders(2);
        let mut model = Model::default();
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        let focus = Focus::at(2, &model.groups(), &pins);

        assert!(resolve(&mut pins, 0, None));
        assert!(resolve(&mut pins, 1, Some(("calculator".into(), ()))));
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        assert_eq!(focus.slot(&model.groups(), &pins, &[]), Some(1));
    }

    #[test]
    fn a_running_app_keeps_focus_when_a_pin_resolving_to_its_exe_absorbs_it() {
        let mut pins = placeholders(1);
        let mut model = Model::default();
        model.upsert(10, r"c:\apps\tool\tool.exe");
        model.pins = pins.iter().map(|pin| pin.key.as_str().into()).collect();
        let focus = Focus::at(2, &model.groups(), &pins);

        assert!(resolve(&mut pins, 0, Some(("vendor.tool".into(), ()))));
        model.pins = vec![crate::model::PinKey {
            key: "vendor.tool".into(),
            target: Some(r"c:\apps\tool\tool.exe".into()),
        }];
        assert_eq!(focus.slot(&model.groups(), &pins, &[]), Some(1));
    }

    #[test]
    fn removing_a_native_pin_keeps_focus_on_the_window_it_grouped() {
        let previous = [vec![1]];
        let mut pins = placeholders(1);
        let mut model = Model::default();
        model.upsert(10, r"c:\apps\tool\tool.exe");
        assert!(resolve(&mut pins, 0, Some(("vendor.tool".into(), ()))));
        model.pins = vec![crate::model::PinKey {
            key: "vendor.tool".into(),
            target: Some(r"c:\apps\tool\tool.exe".into()),
        }];
        let mut focus = Some(Focus::at(1, &model.groups(), &pins));

        replace_native(&mut pins, &mut focus, &previous, 0);
        model.pins.clear();
        Focus::reconcile(&mut focus, &model.groups(), &pins, &[]);
        assert_eq!(focus.as_ref().and_then(|f| f.slot(&model.groups(), &pins, &[])), Some(1));
    }

    #[test]
    fn pin_slots_fill_in_registry_order_despite_out_of_order_results() {
        let mut pins = placeholders(3);
        assert!(resolve(&mut pins, 2, Some(("last".into(), 3))));
        assert!(resolve(&mut pins, 0, Some(("first".into(), 1))));
        assert!(resolve(&mut pins, 1, None));
        assert!(!resolve(&mut pins, 1, Some(("stale".into(), 2))));
        assert_eq!(
            pins.iter().map(|pin| pin.key.as_str()).collect::<Vec<_>>(),
            ["first", "last"]
        );
        assert_eq!(
            pins.iter().map(|pin| pin.item.unwrap()).collect::<Vec<_>>(),
            [1, 3]
        );
    }

    #[test]
    fn a_pin_can_launch_when_only_the_shortcut_is_readable() {
        let mut reads = Reads::default();
        assert_eq!(reads.complete(Read::Identity, false), ReadUpdate::Skip);
        assert_eq!(reads.complete(Read::Shortcut, true), ReadUpdate::Publish);

        let mut reads = Reads::default();
        assert_eq!(reads.complete(Read::Shortcut, true), ReadUpdate::Publish);
        assert_eq!(reads.complete(Read::Identity, false), ReadUpdate::Skip);
    }

    #[test]
    fn a_late_shortcut_does_not_replace_the_resolved_identity() {
        let mut reads = Reads::default();
        assert_eq!(reads.complete(Read::Identity, true), ReadUpdate::Publish);
        assert_eq!(reads.complete(Read::Shortcut, true), ReadUpdate::Merge);

        let mut reads = Reads::default();
        assert_eq!(reads.complete(Read::Shortcut, true), ReadUpdate::Publish);
        assert_eq!(reads.complete(Read::Identity, true), ReadUpdate::Publish);
    }

    #[test]
    fn a_pin_is_removed_only_when_both_reads_fail() {
        for (first, second) in [
            (Read::Shortcut, Read::Identity),
            (Read::Identity, Read::Shortcut),
        ] {
            let mut reads = Reads::default();
            assert_eq!(reads.complete(first, false), ReadUpdate::Skip);
            assert_eq!(reads.complete(second, false), ReadUpdate::Remove);
        }
    }
}
