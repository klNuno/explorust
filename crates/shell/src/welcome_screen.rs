//! The end of Windows' Welcome screen. Explorer keeps it over the desktop until the desktop is
//! drawn; for another shell Windows takes it away as soon as the process starts, unless the
//! installer said that the shell does it (`guard/src/reg.rs`, `set_ends_welcome`). Then nothing of
//! our own start shows: not the empty screen, not a bar that gives its place to Smooth's.
//!
//! The guard does it in our place when we do not in time, and Windows itself after half a minute.

use crate::{components, events, log};
use std::time::{Duration, Instant};

/// Made by Windows for each session, set once.
pub const EVENT: &str = "ShellDesktopSwitchEvent";
/// How long the programs that draw the desktop (Smooth, a live wallpaper) can keep the Welcome
/// screen once our own desktop is there. A live wallpaper took 4.5 s to come on a fast PC.
const LIMIT: Duration = Duration::from_secs(6);
const LOOK: Duration = Duration::from_millis(30);

/// What the startup apps still add to the desktop's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Awaited {
    pub smooth: bool,
    pub wallpaper: bool,
}

/// Takes the Welcome screen away once the desktop is drawn, `awaited` included. Nothing to do when
/// it is gone already: a reload, or an install without the value.
pub fn end_when_drawn(awaited: Awaited) {
    if events::Owned::is_signalled(EVENT) {
        return;
    }
    let started = Instant::now();
    let ended = std::thread::Builder::new().name("welcome-screen".into()).spawn(move || {
        let drawn = || {
            components::painted(bus::Owner::Desktop)
                && !(awaited.smooth && taskbar::smooth_is_awaited())
                && !(awaited.wallpaper && !desktop::wallpaper_app_shown())
        };
        while !drawn() && started.elapsed() < LIMIT {
            std::thread::sleep(LOOK);
        }
        end(&format!("{} ms after our desktop ({awaited:?}, drawn {})", started.elapsed().as_millis(), drawn()));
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
