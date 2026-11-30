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

    pub fn slot<T>(&self, groups: &[Group], pins: &[Pin<T>]) -> Option<usize> {
        let Self::App { key, source, win } = self else {
            return Some(0);
        };
        source
            .and_then(|source| {
                groups
                    .iter()
                    .position(|g| g.pin.is_some_and(|p| pins[p].source == Some(source)))
            })
            .or_else(|| groups.iter().position(|g| g.key == *key))
            .or_else(|| win.and_then(|w| groups.iter().position(|g| g.wins.contains(&w))))
            .map(|i| i + 1)
    }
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
        assert_eq!(focus.slot(&groups, &pins), Some(1));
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
        let slot = focus.slot(&groups, &pins);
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
        assert_eq!(focus.slot(&model.groups(), &pins), Some(1));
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
        assert_eq!(focus.slot(&model.groups(), &pins), Some(1));
        model.remove(10);
        assert_eq!(focus.slot(&model.groups(), &pins), None);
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
        assert_eq!(focus.slot(&model.groups(), &pins), Some(1));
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
        assert_eq!(focus.slot(&model.groups(), &pins), Some(1));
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
