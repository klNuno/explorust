//! A prepared window goes on screen, and the log gets the split of the time it took. Nothing is
//! written before the content is complete: a line in the log is a file opened and closed.

use super::{frame, log, place, shell::Pidl, views::Open};
use crate::placement::{Placement, Rect};
use crate::settle::{BEHIND, ON_SCREEN, Settle, TICK};
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Where the window asked for came from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Ready before the request.
    Prepared,
    /// Started before the request, which waited for the end of it.
    Joined,
    New,
}

pub struct Opening {
    label: String,
    origin: Origin,
    requested: Instant,
    queued_ms: u32,
    at: Option<Rect>,
    placed: Instant,
    screen: frame::Shown,
}

impl Opening {
    pub fn show(hwnd: HWND, folder: &Pidl, label: &str, request: &Open, origin: Origin) -> Self {
        // A tab torn off moves to its drop point when reusing a prepared spare; a restored window
        // keeps its cascade step.
        let mut at = None;
        if let Some(launch) = request.placement.center_on() {
            at = place::center(hwnd, launch);
        } else if let Placement::At(x, y) = request.placement && origin != Origin::New {
            // SAFETY: moves our own window, still hidden.
            let _ = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
        let placed = Instant::now();
        let screen = frame::show(hwnd);
        frame::list(hwnd, folder);
        Self { label: label.into(), origin, requested: request.requested, queued_ms: request.queued_ms, at, placed, screen }
    }

    /// Writes the split, in milliseconds after the command reached Files; `queued` is the time the
    /// key's message waited before that. `content` is none for a window closed before its end.
    pub fn report(self, content: Option<&Settle>) {
        let ms = |at: Instant| at.duration_since(self.requested).as_secs_f64() * 1000.0;
        let origin = match self.origin {
            Origin::Prepared => "prepared window",
            Origin::Joined => "window being prepared",
            Origin::New => "new window",
        };
        let front = if self.screen.front { "in front" } else { "not in front" };
        let at = self.at.map_or_else(String::new, |at| format!(", placed at {},{} {}x{}", at.left, at.top, at.width(), at.height()));
        log::line(&format!(
            "open {}: revealed by {:.1} ms after the command ({origin}, queued {} ms), {front}{at}",
            self.label, ms(self.screen.activated), self.queued_ms
        ));
        let chrome = self.screen.presented.map_or_else(|| "kept".into(), |at| format!("{:.1}", ms(at)));
        let content = content.map_or_else(
            || "closed before its content was complete".into(),
            |settle| format!("content complete {:.1} ({} paints after the first)", ms(settle.complete()), settle.paints()),
        );
        log::line(&format!(
            "open {} timing, ms after the command: queued -{}, placed {:.1}, shown {:.1}, chrome presented {chrome}, items painted {:.1}, activated {:.1}, {content}",
            self.label, self.queued_ms, ms(self.placed), ms(self.screen.shown), ms(self.screen.painted), ms(self.screen.activated)
        ));
    }
}

/// What a window is watched for.
enum Subject {
    Opening(Opening),
    /// A spare that warms up, since then.
    Spare(Instant),
}

/// The paints of a window, watched until its content is complete.
pub struct Watch {
    settle: Settle,
    ticks: Ticks,
    subject: Subject,
}

impl Watch {
    /// Follows a window just shown.
    pub fn opening(opening: Opening) -> Self {
        Self { settle: Settle::new(opening.screen.painted, ON_SCREEN), ticks: Ticks::start(), subject: Subject::Opening(opening) }
    }

    /// Shows a spare behind the scenes (`frame::warm`) and follows it.
    pub fn warm(hwnd: HWND) -> Self {
        let since = Instant::now();
        frame::warm(hwnd);
        Self { settle: Settle::new(Instant::now(), BEHIND), ticks: Ticks::start(), subject: Subject::Spare(since) }
    }

    pub fn is_spare(&self) -> bool {
        matches!(self.subject, Subject::Spare(_))
    }

    /// Follows the messages of the window's thread, each once it is handled. True when the content
    /// is complete.
    pub fn saw(&mut self, msg: &MSG, hwnd: HWND) -> bool {
        if msg.message == WM_PAINT {
            self.settle.paint(Instant::now());
        }
        self.ticks.sent(msg) && self.settle.done(Instant::now(), frame::has_items(hwnd))
    }

    /// Writes what was measured: at the end of the content (`complete`), or of a window closed
    /// before it.
    pub fn report(self, label: &str, complete: bool) {
        match self.subject {
            Subject::Opening(opening) => opening.report(complete.then_some(&self.settle)),
            Subject::Spare(since) if complete => log::line(&format!(
                "{label} spare warmed: content complete in {:.1} ms, {} paints after the first",
                self.settle.complete().duration_since(since).as_secs_f64() * 1000.0, self.settle.paints()
            )),
            Subject::Spare(_) => {}
        }
    }
}

/// A timer of this thread, as long as the value lives.
struct Ticks(usize);

impl Ticks {
    fn start() -> Self {
        // SAFETY: a timer without a window or a callback; its message reaches the thread's loop.
        Self(unsafe { SetTimer(None, 0, TICK.as_millis() as u32, None) })
    }

    fn sent(&self, msg: &MSG) -> bool {
        msg.message == WM_TIMER && msg.hwnd.is_invalid() && msg.wParam.0 == self.0
    }
}

impl Drop for Ticks {
    fn drop(&mut self) {
        // SAFETY: the timer `start` made, on the same thread.
        let _ = unsafe { KillTimer(None, self.0) };
    }
}
