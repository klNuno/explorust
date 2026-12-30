//! The end of Windows' Welcome screen. Explorer keeps it over the desktop until the desktop is
//! drawn; for another shell Windows takes it away as soon as the process starts, unless the
//! installer said that the shell does it (`guard/src/reg.rs`, `set_ends_welcome`). Then nothing of
//! our own start shows: not the empty screen, not a bar that gives its place to Smooth's.
//!
//! The guard does it in our place when we do not in time, and Windows itself after half a minute.

use crate::{components, events, log};
use std::path::Path;
use std::time::{Duration, Instant};

/// Made by Windows for each session, set once.
pub const EVENT: &str = "ShellDesktopSwitchEvent";
/// How long the programs that draw the desktop (Smooth, a live wallpaper) can keep the Welcome
/// screen once our own desktop is there. A live wallpaper took 4.5 s to come on a fast PC.
const LIMIT: Duration = Duration::from_secs(6);
const LOOK: Duration = Duration::from_millis(30);
/// In the log folder: those that came too late the last time. Nothing waits for them until they
/// come in time again, so that one that draws nothing (no wallpaper chosen, a crash) costs its wait
/// once and not at every sign-in.
const LATE: &str = "welcome-late.txt";

/// What the startup apps still add to the desktop's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Awaited {
    pub smooth: bool,
    pub wallpaper: bool,
}

impl Awaited {
    fn any(self) -> bool {
        self.smooth || self.wallpaper
    }

    fn except(self, others: Self) -> Self {
        Self { smooth: self.smooth && !others.smooth, wallpaper: self.wallpaper && !others.wallpaper }
    }

    /// Those of them that are still not there.
    fn missing(self) -> Self {
        Self {
            smooth: self.smooth && taskbar::smooth_is_awaited(),
            wallpaper: self.wallpaper && !desktop::wallpaper_app_shown(),
        }
    }

    fn read(mark: &Path) -> Self {
        let text = std::fs::read_to_string(mark).unwrap_or_default();
        let named = |name| text.lines().any(|line| line == name);
        Self { smooth: named("smooth"), wallpaper: named("wallpaper") }
    }

    fn write(self, mark: &Path) -> std::io::Result<()> {
        if !self.any() {
            return match std::fs::remove_file(mark) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let names = [(self.smooth, "smooth\n"), (self.wallpaper, "wallpaper\n")];
        std::fs::write(mark, names.iter().filter(|(late, _)| *late).map(|(_, name)| *name).collect::<String>())
    }
}

/// Takes the Welcome screen away once the desktop is drawn, `awaited` included. Nothing to do when
/// it is gone already: a reload, or an install without the value.
pub fn end_when_drawn(awaited: Awaited) {
    if events::Owned::is_signalled(EVENT) {
        return;
    }
    let started = Instant::now();
    let ended = std::thread::Builder::new().name("welcome-screen".into()).spawn(move || {
        let until = |done: &dyn Fn() -> bool| {
            while !done() && started.elapsed() < LIMIT {
                std::thread::sleep(LOOK);
            }
        };
        let mark = log::dir().join(LATE);
        let was_late = Awaited::read(&mark);
        let waits_for = awaited.except(was_late);
        until(&|| components::painted(bus::Owner::Desktop) && !waits_for.missing().any());
        end(&format!("{} ms after our desktop (for {waits_for:?}, without {:?})", started.elapsed().as_millis(), awaited.missing()));
        until(&|| !awaited.missing().any());
        let late = awaited.missing();
        if late != was_late && let Err(e) = late.write(&mark) {
            log::line(&format!("Welcome screen: could not note who came late: {e}"));
        }
    });
    if let Err(e) = ended {
        end(&format!("no thread to wait for the desktop ({e})"));
    }
}

fn end(when: &str) {
    match events::set_existing(EVENT) {
        Ok(()) => log::line(&format!("Welcome screen ended {when}")),
        Err(e) => log::line(&format!("Welcome screen not ended: {e}")),
    }
}

/// Waits until it is gone, for what must not start behind it.
pub fn wait_end(limit: Duration) {
    if let Some(event) = events::Owned::open_for_wait(EVENT) {
        event.wait(limit.as_millis() as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_that_came_late_is_not_waited_for_the_next_time() {
        let folder = std::env::temp_dir().join(format!("explorust-late-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mark = folder.join(LATE);
        let both = Awaited { smooth: true, wallpaper: true };
        let wallpaper = Awaited { wallpaper: true, ..Awaited::default() };
        assert_eq!(both.except(Awaited::read(&mark)), both);
        wallpaper.write(&mark).unwrap();
        assert_eq!(Awaited::read(&mark), wallpaper);
        assert_eq!(both.except(Awaited::read(&mark)), Awaited { smooth: true, ..Awaited::default() });
        // It came in time again.
        Awaited::default().write(&mark).unwrap();
        Awaited::default().write(&mark).unwrap();
        assert_eq!(Awaited::read(&mark), Awaited::default());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
