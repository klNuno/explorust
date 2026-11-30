//! Class and process identity for windows that otherwise qualify for a task button.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    App,
    AppFrame,
    Files,
}

const FILES_FRAME_CLASS: &str = "explorust.FilesWindow";
pub(crate) const EXPLORER_ID: &str = "Microsoft.Windows.Explorer";
pub(crate) const EXPLORER_KEY: &str = "microsoft.windows.explorer";

pub(crate) fn classify(class: &str, pid: u32, shell_pid: u32) -> Option<Kind> {
    if pid == 0 {
        return None;
    }
    match class {
        FILES_FRAME_CLASS => Some(Kind::Files),
        _ if pid == shell_pid => None,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        | "Windows.UI.Core.CoreWindow" => None,
        "ApplicationFrameWindow" => Some(Kind::AppFrame),
        _ => Some(Kind::App),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Model};

    #[test]
    fn files_frame_uses_the_explorer_pin_and_activates_from_another_app() {
        let pid = 10;
        let mut model = Model::default();
        model.pins.push(EXPLORER_ID.to_lowercase().as_str().into());
        if classify(FILES_FRAME_CLASS, pid, pid) == Some(Kind::Files) {
            model.upsert(42, EXPLORER_KEY);
        }
        model.set_active(Some(100));
        let group = &model.groups()[0];
        assert_eq!(model.click(group, false), Action::Activate(42));
        assert_eq!(group.wins, [42]);
        model.set_active(Some(42));
        assert!(model.is_active(group));
    }

    #[test]
    fn internal_shell_windows_stay_excluded() {
        let pid = 10;
        for class in ["Shell_TrayWnd", "Progman", "explorust.Start", "explorust.Popup"] {
            assert_eq!(classify(class, pid, pid), None, "{class}");
        }
        assert_eq!(classify(FILES_FRAME_CLASS, 0, pid), None);
    }
}
