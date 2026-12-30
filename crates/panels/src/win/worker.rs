//! The thread that waits: Windows' clipboard history (WinRT calls that block) and a paste in
//! another window. It answers the UI thread with posted messages that own their data.
//!
//! The thread is a single-threaded apartment: Windows refuses the clipboard to any other
//! (`RO_E_UNSUPPORTED_FROM_MTA`). It pumps its messages while it waits, as such a thread must.

use super::{MSG_HISTORY, MSG_TABLE, input};
use crate::clip::{self, Body, Entry};
use crate::log;
use crate::model::History;
use crate::table;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::ApplicationModel::DataTransfer::*;
use windows::Foundation::EventHandler;
use windows::Graphics::Imaging::*;
use windows::Win32::Foundation::{CloseHandle, ERROR_TIMEOUT, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RegSetKeyValueW};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::INPUT;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostMessageW, QS_ALLINPUT,
    SMTO_ABORTIFHUNG, SW_SHOWNORMAL, SendMessageTimeoutW, WM_NULL,
};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};
use windows_core::{BOOL, HSTRING, Result, RuntimeType, w};

pub enum Job {
    /// Read the history again.
    Refresh,
    /// Put the entry on the clipboard and paste it in the window (its HWND).
    Paste(String, isize),
    Delete(String),
    Clear,
    Enable,
    /// Write the updated recent emoji list off the UI thread.
    SaveRecents(PathBuf, String),
    /// The panel closed: give the window the foreground back, type the keys it missed, and send on
    /// those held back.
    Back(Vec<INPUT>, isize),
    /// Let go of the history: the panel closed.
    Forget,
    Stop,
}

impl Job {
    /// What the user waits for: a read of the history gives way to it.
    fn is_pick(&self) -> bool {
        matches!(self, Job::Paste(..) | Job::Back(..))
    }
}

/// Whether the panel shows the clipboard: a change of the history is read only then.
pub static WATCHING: AtomicBool = AtomicBool::new(false);

/// The panel's window, as a number: a handle does not cross threads by itself.
#[derive(Clone, Copy)]
struct Panel(isize);

impl Panel {
    fn post(self, msg: u32, wparam: usize, lparam: isize) -> bool {
        // SAFETY: a post to a window that may be gone (then it fails).
        unsafe { PostMessageW(Some(HWND(self.0 as _)), msg, WPARAM(wparam), LPARAM(lparam)) }.is_ok()
    }

    /// Whether the user went to another window than the panel and the one it types in.
    fn left(self, window: HWND) -> bool {
        // SAFETY: a plain query.
        let front = unsafe { GetForegroundWindow() };
        !front.is_invalid() && front != window && front.0 as isize != self.0
    }

    /// Posts `data`, owned by the message until the window procedure takes it back.
    fn give<T>(self, msg: u32, data: T) {
        let raw = Box::into_raw(Box::new(data));
        if !self.post(msg, 0, raw as isize) {
            // SAFETY: the message did not leave, the box is still ours.
            drop(unsafe { Box::from_raw(raw) });
        }
    }
}

/// An auto-reset event of ours.
struct Bell(HANDLE);

// SAFETY: an event handle can be used from any thread.
unsafe impl Send for Bell {}
// SAFETY: as above; the kernel orders the calls.
unsafe impl Sync for Bell {}

impl Bell {
    fn new() -> Result<Self> {
        // SAFETY: a new unnamed event.
        unsafe { CreateEventW(None, false, false, None) }.map(Bell)
    }

    fn ring(&self) {
        // SAFETY: our own event, open as long as `self`.
        let _ = unsafe { SetEvent(self.0) };
    }

    /// Waits for a ring, and hands out this thread's messages meanwhile. False when `limit` ended
    /// first.
    fn wait(&self, limit: Option<Duration>) -> bool {
        let start = Instant::now();
        loop {
            let left = limit.map(|l| l.saturating_sub(start.elapsed()).as_millis() as u32);
            // SAFETY: waits on our own event, then drains this thread's queue.
            unsafe {
                match MsgWaitForMultipleObjectsEx(Some(&[self.0]), left.unwrap_or(INFINITE), QS_ALLINPUT, MWMO_INPUTAVAILABLE) {
                    WAIT_OBJECT_0 => return true,
                    WAIT_TIMEOUT => return false,
                    _ => {}
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        // SAFETY: our own event, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The way to hand the worker a job: the bell wakes it.
#[derive(Clone)]
pub struct Jobs {
    queue: Sender<Job>,
    bell: Option<Arc<Bell>>,
    /// The picks in the queue.
    picks: Arc<AtomicUsize>,
}

impl Jobs {
    pub fn send(&self, job: Job) {
        self.picks.fetch_add(usize::from(job.is_pick()), Ordering::Relaxed);
        if self.queue.send(job).is_ok()
            && let Some(bell) = &self.bell
        {
            bell.ring();
        }
    }
}

/// How long the history may take to read, and one entry of it: the source of an entry can be an
/// app that stopped answering.
const READ_LIMIT: Duration = Duration::from_secs(5);
const ENTRY_LIMIT: Duration = Duration::from_secs(2);

/// When a read of the history stops: at `end`, or when nobody waits for it any more.
struct Limit<'a> {
    end: Instant,
    picks: &'a AtomicUsize,
}

impl Limit<'_> {
    /// The panel left the page, or a pick waits behind the read.
    fn dropped(&self) -> bool {
        !WATCHING.load(Ordering::Relaxed) || self.picks.load(Ordering::Relaxed) > 0
    }

    /// The result of a WinRT call, waited for without holding up this thread's messages.
    fn wait<T: RuntimeType + 'static>(&self, op: IAsyncOperation<T>) -> Result<T> {
        const STEP: Duration = Duration::from_millis(30);
        if op.Status()? == AsyncStatus::Started {
            let bell = Arc::new(Bell::new()?);
            let done = bell.clone();
            op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
                done.ring();
                Ok(())
            }))?;
            while !bell.wait(Some(STEP)) {
                if self.dropped() || Instant::now() >= self.end {
                    let _ = op.Cancel();
                    return Err(ERROR_TIMEOUT.to_hresult().into());
                }
            }
        }
        op.GetResults()
    }
}

pub fn spawn(panel: HWND) -> Jobs {
    let (tx, rx) = channel();
    let bell = Bell::new().map(Arc::new).inspect_err(|e| log::line(&format!("panels: no event: {e}"))).ok();
    let (tx, panel) = (Jobs { queue: tx, bell: bell.clone(), picks: Arc::default() }, Panel(panel.0 as isize));
    let Some(bell) = bell else { return tx };
    let jobs = tx.clone();
    let spawned = std::thread::Builder::new().name("panels-worker".into()).spawn(move || {
        // SAFETY: COM for this thread only.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let start = Instant::now();
        let table = drawable_table().unwrap_or_else(|e| {
            log::line(&format!("panels: emoji font not read: {e}"));
            table::all()
        });
        log::line(&format!("panels: {} emojis and symbols the fonts draw, in {} ms", table.len(), start.elapsed().as_millis()));
        panel.give(MSG_TABLE, table);
        work(panel, jobs, &rx, &bell);
        if com {
            // SAFETY: balances the CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    });
    if let Err(e) = spawned {
        log::line(&format!("panels: worker not started: {e}"));
    }
    tx
}

fn work(panel: Panel, jobs: Jobs, rx: &Receiver<Job>, bell: &Bell) {
    let picks = jobs.picks.clone();
    let on_change = move || {
        if WATCHING.load(Ordering::Relaxed) {
            jobs.send(Job::Refresh);
        }
    };
    let on_change = Arc::new(on_change);
    let changed = on_change.clone();
    let history = Clipboard::HistoryChanged(&EventHandler::<ClipboardHistoryChangedEventArgs>::new(move |_, _| {
        changed();
        Ok(())
    }));
    let enabled = Clipboard::HistoryEnabledChanged(&EventHandler::<windows_core::IInspectable>::new(move |_, _| {
        on_change();
        Ok(())
    }));
    if let Some(e) = history.as_ref().err().or(enabled.as_ref().err()) {
        log::line(&format!("panels: history changes not followed: {e}"));
    }
    let mut items: Vec<(String, ClipboardHistoryItem)> = Vec::new();
    loop {
        let Ok(job) = rx.try_recv() else {
            bell.wait(None);
            continue;
        };
        picks.fetch_sub(usize::from(job.is_pick()), Ordering::Relaxed);
        let done = match job {
            Job::Stop => break,
            Job::Refresh => {
                refresh(panel, &picks, &mut items);
                Ok(())
            }
            Job::Forget => {
                items = Vec::new();
                Ok(())
            }
            Job::Paste(id, window) => paste(panel, &items, &id, HWND(window as _)),
            Job::Back(missed, window) => {
                back(panel, &missed, HWND(window as _));
                Ok(())
            }
            Job::Delete(id) => match items.iter().find(|(i, _)| *i == id) {
                Some((_, item)) => Clipboard::DeleteItemFromHistory(item).map(|_| refresh(panel, &picks, &mut items)),
                None => Ok(()),
            },
            Job::Clear => Clipboard::ClearHistory().map(|_| refresh(panel, &picks, &mut items)),
            Job::Enable => {
                enable();
                refresh(panel, &picks, &mut items);
                Ok(())
            }
            Job::SaveRecents(path, contents) => {
                let _ = std::fs::write(path, contents);
                Ok(())
            }
        };
        if let Err(e) = done {
            log::line(&format!("panels: clipboard: {}", e.code()));
        }
    }
    if let Ok(token) = history {
        let _ = Clipboard::RemoveHistoryChanged(token);
    }
    if let Ok(token) = enabled {
        let _ = Clipboard::RemoveHistoryEnabledChanged(token);
    }
}

/// Reads the history and hands it to the panel. The log gets the time it took, nothing else.
/// `items` stays what the panel shows: a read given up changes neither.
fn refresh(panel: Panel, picks: &AtomicUsize, items: &mut Vec<(String, ClipboardHistoryItem)>) {
    let start = Instant::now();
    let limit = Limit { end: start + READ_LIMIT, picks };
    let mut read_items = Vec::new();
    let read = read(&limit, &mut read_items);
    if limit.dropped() {
        return;
    }
    let (state, entries) = read.unwrap_or_else(|e| {
        log::line(&format!("panels: history not read: {}", e.code()));
        (History::Denied, Vec::new())
    });
    *items = read_items;
    log::line(&format!("panels: history {state:?} in {} ms", start.elapsed().as_millis()));
    panel.give(MSG_HISTORY, (state, entries));
}

fn read(limit: &Limit, items: &mut Vec<(String, ClipboardHistoryItem)>) -> Result<(History, Vec<Entry>)> {
    if !Clipboard::IsHistoryEnabled()? {
        return Ok((History::Off, Vec::new()));
    }
    let result = limit.wait(Clipboard::GetHistoryItemsAsync()?)?;
    match result.Status()? {
        ClipboardHistoryItemsResultStatus::Success => {}
        ClipboardHistoryItemsResultStatus::ClipboardHistoryDisabled => return Ok((History::Off, Vec::new())),
        _ => return Ok((History::Denied, Vec::new())),
    }
    let mut entries = Vec::new();
    for item in result.Items()? {
        let now = Instant::now();
        if limit.dropped() || now >= limit.end {
            break;
        }
        // An entry that cannot be read (its format is neither) is left out, not the whole list.
        if let Ok(Some(entry)) = entry(&item, &Limit { end: limit.end.min(now + ENTRY_LIMIT), ..*limit }) {
            items.push((entry.id.clone(), item));
            entries.push(entry);
        }
    }
    Ok((History::On, entries))
}

fn entry(item: &ClipboardHistoryItem, limit: &Limit) -> Result<Option<Entry>> {
    let (id, content) = (item.Id()?.to_string(), item.Content()?);
    if content.Contains(&StandardDataFormats::Text()?)? {
        let text = limit.wait(content.GetTextAsync()?)?;
        return Ok(Some(Entry::text(id, &text.to_string_lossy())));
    }
    if !content.Contains(&StandardDataFormats::Bitmap()?)? {
        return Ok(None);
    }
    let stream = limit.wait(limit.wait(content.GetBitmapAsync()?)?.OpenReadAsync()?)?;
    let decoder = limit.wait(BitmapDecoder::CreateAsync(&stream)?)?;
    // Twice the row's box, for a 200 % screen.
    let (width, height) = clip::fit(decoder.PixelWidth()?, decoder.PixelHeight()?, 560, 220);
    let small = BitmapTransform::new()?;
    small.SetScaledWidth(width)?;
    small.SetScaledHeight(height)?;
    small.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let pixels = limit.wait(decoder.GetPixelDataTransformedAsync(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Premultiplied,
        &small,
        ExifOrientationMode::IgnoreExifOrientation,
        ColorManagementMode::DoNotColorManage,
    )?)?
    .DetachPixelData()?
    .to_vec();
    let whole = pixels.len() == width as usize * height as usize * 4;
    Ok(whole.then_some(Entry { id, body: Body::Image { width, height, pixels } }))
}

fn paste(panel: Panel, items: &[(String, ClipboardHistoryItem)], id: &str, window: HWND) -> Result<()> {
    let item = items.iter().find(|(i, _)| i == id).map(|(_, item)| item);
    let status = item.map(Clipboard::SetHistoryItemAsContent).transpose();
    if !matches!(status, Ok(Some(SetHistoryItemAsContentStatus::Success))) {
        log::line(&format!("panels: entry not put on the clipboard: status {:?}", status.as_ref().ok().and_then(Option::as_ref).map(|s| s.0)));
        return status.map(|_| ());
    }
    // An app above our integrity level gets the foreground and the clipboard, not the keys.
    let back = !panel.left(window) && input::give_back(window);
    if back {
        wait_until_ready(window);
    }
    if !back || !input::paste() {
        log::line("panels: the window did not come back or took no paste");
    }
    Ok(())
}

/// The panel is closed: the foreground goes back, unless the user took it elsewhere, then what was
/// typed since.
fn back(panel: Panel, missed: &[INPUT], window: HWND) {
    if !panel.left(window) && input::give_back(window) && !missed.is_empty() {
        wait_until_ready(window);
        input::send(missed);
    }
    input::hold(false);
}

/// Waits until a UWP window that just came to the front has given the keyboard to its text field:
/// its frame is in front before the app itself, in another process, knows, and keys sent before are
/// lost.
fn wait_until_ready(window: HWND) {
    const MOST: Duration = Duration::from_millis(400);
    if class_name(window) != "ApplicationFrameWindow" {
        return;
    }
    let start = Instant::now();
    loop {
        let focus = focus(window);
        if focus != window {
            // It answers once it has handled what made it the focus.
            // SAFETY: a bounded send of a message every window accepts and ignores.
            unsafe { SendMessageTimeoutW(focus, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, MOST.as_millis() as u32, None) };
            return;
        }
        if start.elapsed() > MOST {
            return log::line("panels: the UWP window did not take the keyboard");
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

fn class_name(window: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: fills a local buffer.
    let n = unsafe { GetClassNameW(window, &mut name) };
    String::from_utf16_lossy(&name[..n.max(0) as usize])
}

/// The window that gets the keys sent to `window`.
fn focus(window: HWND) -> HWND {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: queries into a sized local.
    let known = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(window, None), &mut info) }.is_ok();
    if known && !info.hwndFocus.is_invalid() { info.hwndFocus } else { window }
}

/// Turns Windows' own clipboard history on, as Settings > System > Clipboard does; opens that page
/// when a policy keeps it off.
fn enable() {
    let on = 1u32;
    // SAFETY: writes a DWORD from a local.
    let r = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Clipboard"), w!("EnableClipboardHistory"), REG_DWORD.0, Some((&raw const on).cast()), 4)
    };
    for _ in 0..20 {
        if Clipboard::IsHistoryEnabled().unwrap_or(false) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    log::line(&format!("panels: history still off (registry {}), opening Settings", r.0));
    // SAFETY: opens a settings page by its URI.
    unsafe { ShellExecuteW(None, w!("open"), w!("ms-settings:clipboard"), None, None, SW_SHOWNORMAL) };
}

/// The table without the emojis the installed Segoe UI Emoji cannot draw. Symbols and kaomojis
/// stay: Windows takes their glyphs from any of its fonts.
fn drawable_table() -> Result<Vec<table::Entry>> {
    let text = render::text::Text::new()?;
    let format = text.format(super::draw::EMOJI_FONT, 20.0, DWRITE_FONT_WEIGHT_NORMAL, render::text::Align::Leading)?;
    // SAFETY: DirectWrite lookups into locals.
    let font = unsafe {
        let mut fonts = None;
        text.factory.GetSystemFontCollection(&mut fonts, false)?;
        let fonts = fonts.ok_or_else(windows_core::Error::empty)?;
        let (mut index, mut exists) = (0, BOOL(0));
        fonts.FindFamilyName(&HSTRING::from(super::draw::EMOJI_FONT), &mut index, &mut exists)?;
        if !exists.as_bool() {
            return Ok(table::all());
        }
        fonts.GetFontFamily(index)?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?
    };
    // SAFETY: a query on the font.
    let has = |c: char| unsafe { font.HasCharacter(c as u32) }.is_ok_and(|b| b.as_bool());
    let width = |s: &str| {
        let units: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a layout of a live buffer, measured into a local.
        unsafe {
            match text.factory.CreateTextLayout(&units, &format, 1000.0, 100.0) {
                Ok(layout) if layout.GetMetrics(&mut m).is_ok() => m.width,
                _ => 0.0,
            }
        }
    };
    let own = |g: table::Group| !matches!(g, table::Group::Symbols | table::Group::Kaomoji);
    Ok(table::all().into_iter().filter(|e| !own(e.group) || table::drawable(e.text, has, width)).collect())
}
