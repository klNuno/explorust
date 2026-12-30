//! Explicit session switch for the setup and Start menu shortcut. The shortcuts of the guard come
//! through here too (`guard::apps`).

#![windows_subsystem = "windows"]

mod switch;

use guard::ui::{self, tr};
use guard::{install, log};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

fn main() {
    let code = match std::env::args().nth(1).as_deref() {
        None | Some("--switch") => switch::run(),
        Some("--switch-worker") => switch::run_worker(),
        Some("--watch-switch") => switch::watcher::run(std::env::args().skip(2)),
        Some("--close-folder") => switch::folder_close::run(std::env::args().skip(2)),
        Some(command @ ("--uninstall" | "--fallback" | "--update")) => hand_to_guard(command),
        _ => 2,
    };
    std::process::exit(code as i32);
}

/// Starts the guard with `command`, and lets its window come in front as this click would have.
fn hand_to_guard(command: &str) -> u32 {
    let guard = install::dir().join(install::GUARD_EXE);
    match std::process::Command::new(guard).arg(command).spawn() {
        Ok(child) => {
            // SAFETY: takes no pointer. Refused when the click was not ours to pass on.
            let _ = unsafe { AllowSetForegroundWindow(child.id()) };
            0
        }
        Err(e) => {
            log::line(&format!("switch: start the guard with {command}: {e}"));
            let details = log::dir().join("guard.log").display().to_string();
            ui::tell(
                ui::Icon::Warning,
                tr("explorust n'a pas pu lancer cette action", "explorust could not start this action"),
                tr("Consultez le journal pour en savoir plus.", "See the log for details."),
                Some(&details),
            );
            1
        }
    }
}
