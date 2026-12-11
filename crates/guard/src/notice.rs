//! The one message after a fallback the user did not ask for. It waits a few seconds so
//! explorer's taskbar is up behind it, then offers to try explorust again now (the live switch,
//! the default), to stay on Windows until the next sign-in (nothing to do), and, only once
//! problems repeat, to go back to Windows for good (`--uninstall`, which asks Windows for the
//! right to remove the files; `policy::problem_choices`). Shown once.

use crate::policy::{Choice, problem_choices};
use crate::ui::{self, Icon, tr};
use crate::{log, reg};
use std::time::Duration;

pub enum Notice {
    /// A problem in this session; the reason, in English, goes behind "Details".
    Problem(String),
    /// explorust has been turned off (the Shell value is gone): problems at `policy::MAX_STREAK`
    /// logons in a row, or its files are missing. The reason goes behind "Details".
    TurnedOff(String),
    /// explorer's taskbar did not come up either: how to start it by hand.
    NoShell,
}

const TRY_NOW: i32 = 100;
const NEXT_SIGN_IN: i32 = 101;
const UNINSTALL: i32 = 102;

/// Shown on its own thread a moment after explorer's taskbar answers, so the dialog sits over a
/// painted desktop.
pub fn show_later(n: Notice) {
    let _ = std::thread::Builder::new().name("notice".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        show(n);
    });
}

fn log_path() -> String {
    log::dir().join("guard.log").display().to_string()
}

fn show(n: Notice) {
    match n {
        Notice::Problem(why) => {
            let details = format!("{why}\n\n{}: {}", tr("Journal", "Log"), log_path());
            // A logon problem was counted before this shows; a live switch counts none.
            let buttons: Vec<(i32, &str)> = problem_choices(reg::problem_streak()).iter().map(|choice| match choice {
                Choice::TryNow => (TRY_NOW, tr(
                    "Réessayer explorust maintenant\nRepasse sur explorust sans fermer la session.",
                    "Try explorust again now\nSwitches back to explorust without signing out.",
                )),
                Choice::NextSignIn => (NEXT_SIGN_IN, tr(
                    "Garder Windows pour cette session\nexplorust revient la prochaine fois que vous vous connectez.",
                    "Keep Windows for this session\nexplorust comes back the next time you sign in.",
                )),
                Choice::Uninstall => (UNINSTALL, tr(
                    "Revenir à Windows pour de bon\nDésinstalle explorust. Windows demande votre accord.",
                    "Go back to Windows for good\nUninstalls explorust. Windows asks for your permission.",
                )),
            }).collect();
            let pick = ui::choose(
                Icon::Warning,
                tr("explorust a eu un problème, Windows a repris la main", "explorust ran into a problem, Windows took over"),
                tr(
                    "La barre des tâches et l'Explorateur de Windows sont revenus. Vos fenêtres ouvertes n'ont pas bougé.",
                    "The Windows taskbar and File Explorer are back. Your open windows were not touched.",
                ),
                &buttons,
                false,
                Some(&details),
            );
            let picked = match pick {
                TRY_NOW => "try now",
                UNINSTALL => "uninstall",
                _ => "next sign-in",
            };
            log::line(&format!("notice: problem shown, user picked {picked}"));
            match pick {
                TRY_NOW => try_now(),
                UNINSTALL => crate::uninstall::start_detached(),
                _ => {}
            }
        }
        Notice::TurnedOff(why) => {
            let details = format!("{why}\n\n{}: {}", tr("Journal", "Log"), log_path());
            ui::tell(
                Icon::Warning,
                tr("explorust est désactivé", "explorust is turned off"),
                tr(
                    "Il ne pouvait plus démarrer correctement, alors Windows est revenu pour de bon. Pour le réessayer, relancez l'installation. Pour le supprimer : Paramètres > Applications > explorust > Désinstaller.",
                    "It could no longer start properly, so Windows is back for good. To try it again, run the installer again. To remove it: Settings > Apps > explorust > Uninstall.",
                ),
                Some(&details),
            );
            log::line("notice: turned off shown");
        }
        Notice::NoShell => {
            ui::tell(
                Icon::Warning,
                tr("La barre des tâches de Windows ne démarre pas", "The Windows taskbar does not start"),
                tr(
                    "Appuyez sur Ctrl+Maj+Échap, puis Exécuter une nouvelle tâche, tapez explorer.exe et validez. Si rien ne change, fermez la session et rouvrez-la.",
                    "Press Ctrl+Shift+Esc, then Run new task, type explorer.exe and press Enter. If nothing changes, sign out and sign in again.",
                ),
                Some(&log_path()),
            );
            log::line("notice: no shell shown");
        }
    }
}

/// The live switch beside this guard, as the Start menu's "Switch to explorust" runs it.
fn try_now() {
    let Ok(exe) = std::env::current_exe() else { return };
    let switch = exe.with_file_name(crate::switch_events::SWITCH_EXE);
    match std::process::Command::new(&switch).arg("--switch").spawn() {
        Ok(child) => log::line(&format!("notice: switch started, pid {}", child.id())),
        Err(e) => log::line(&format!("notice: {} did not start: {e}", switch.display())),
    }
}
