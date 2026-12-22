//! Identifies the native actions Start offers for an AppsFolder item.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    PinTaskbar,
    UnpinTaskbar,
    Uninstall,
}

impl Action {
    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::PinTaskbar | Self::UnpinTaskbar => "\u{E90E}",
            Self::Uninstall => "\u{E74D}",
        }
    }

    pub(crate) fn label(self, french: bool) -> &'static str {
        match (self, french) {
            (Self::PinTaskbar, false) => "Pin to taskbar",
            (Self::PinTaskbar, true) => "Épingler à la barre des tâches",
            (Self::UnpinTaskbar, false) => "Unpin from taskbar",
            (Self::UnpinTaskbar, true) => "Détacher de la barre des tâches",
            (Self::Uninstall, false) => "Uninstall",
            (Self::Uninstall, true) => "Désinstaller",
        }
    }
}

pub(crate) fn classify(verb: &str, label: &str) -> Option<Action> {
    match verb.to_ascii_lowercase().as_str() {
        "taskbarpin" => Some(Action::PinTaskbar),
        "taskbarunpin" => Some(Action::UnpinTaskbar),
        "uninstall" => Some(Action::Uninstall),
        "" => {
            let label = label.replace('&', "").to_lowercase();
            let label = label.trim().trim_end_matches(['.', '\u{2026}']);
            [Action::PinTaskbar, Action::UnpinTaskbar, Action::Uninstall]
                .into_iter()
                .find(|action| {
                    label == action.label(false).to_lowercase()
                        || label == action.label(true).to_lowercase()
                })
        }
        _ => None,
    }
}

pub(crate) fn taskbar_fallback(
    native: impl IntoIterator<Item = Action>,
    pinned: Option<bool>,
) -> Option<Action> {
    if native.into_iter().any(|action| action != Action::Uninstall) {
        return None;
    }
    Some(if pinned? { Action::UnpinTaskbar } else { Action::PinTaskbar })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_missing_taskbar_actions_without_replacing_native_ones() {
        assert_eq!(
            taskbar_fallback([Action::Uninstall], Some(false)),
            Some(Action::PinTaskbar)
        );
        assert_eq!(
            taskbar_fallback([], Some(true)),
            Some(Action::UnpinTaskbar)
        );
        assert_eq!(taskbar_fallback([], None), None);
        assert_eq!(taskbar_fallback([Action::PinTaskbar], Some(false)), None);
        assert_eq!(taskbar_fallback([Action::UnpinTaskbar], Some(true)), None);
    }

    #[test]
    fn surfaces_only_recognized_native_app_actions() {
        assert_eq!(classify("taskbarpin", ""), Some(Action::PinTaskbar));
        assert_eq!(classify("TASKBARUNPIN", ""), Some(Action::UnpinTaskbar));
        assert_eq!(classify("uninstall", ""), Some(Action::Uninstall));
        assert_eq!(classify("delete", "Uninstall"), None);
        assert_eq!(classify("pintostartscreen", "Pin to Start"), None);
    }

    #[test]
    fn accepts_exact_labels_when_the_shell_omits_a_canonical_verb() {
        assert_eq!(
            classify("", "Épingler à la barre des &tâches"),
            Some(Action::PinTaskbar)
        );
        assert_eq!(classify("", "&Désinstaller"), Some(Action::Uninstall));
        assert_eq!(classify("", "&Uninstall..."), Some(Action::Uninstall));
        assert_eq!(classify("", "Uninstall other programs"), None);
    }
}
