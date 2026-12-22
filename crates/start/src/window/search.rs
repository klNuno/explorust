//! Search inside Start: every key ranks apps and settings on the UI thread and draws at once
//! (timed from the key message to the frame DWM shows), files stream in from the index worker,
//! and the actions of the results.

use super::{Target, hide, launch, with};
use crate::index::{Batch, Index};
use crate::mft::Mft;
use crate::layout::flyout::At;
use crate::scene::{Act, Choice, Start, View};
use crate::search::{self, Kind};
use crate::sources::{self, Setting};
use crate::{apps, log, power};
use std::cell::{Cell, RefCell};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageTime, MSG, PM_NOREMOVE, PM_NOYIELD, PM_REMOVE, PeekMessageW, PostMessageW, WM_KEYDOWN};
use windows_core::HSTRING;

thread_local! {
    static INDEX: RefCell<Option<Index>> = const { RefCell::new(None) };
    static MFT: RefCell<Option<Mft>> = const { RefCell::new(None) };
    /// When the key of the current query was handled, for the file batches' timing.
    static KEY_AT: RefCell<Option<Instant>> = const { RefCell::new(None) };
    /// The generation whose first MFT rows were timed, and the key to rows on screen times.
    static MFT_TIMED: RefCell<(u64, Vec<f32>)> = const { RefCell::new((0, Vec::new())) };
    static HIGH_SURROGATE: Cell<Option<u16>> = const { Cell::new(None) };
}

/// A text key (letter, digit, space, backspace) is waiting in this thread's queue: its own
/// answer draws a frame, so the current one can skip drawing. Ctrl or Alt held, or any other
/// key, draws as usual (a shortcut or a dead key may not draw).
fn text_key_queued(hwnd: HWND) -> bool {
    // SAFETY: reads the modifier state of the message being handled.
    if unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 || GetKeyState(VK_MENU.0 as i32) < 0 } {
        return false;
    }
    let mut msg = MSG::default();
    // SAFETY: looks at the first queued key down without removing it.
    if !unsafe { PeekMessageW(&mut msg, Some(hwnd), WM_KEYDOWN, WM_KEYDOWN, PM_NOREMOVE | PM_NOYIELD) }.as_bool() {
        return false;
    }
    let vk = msg.wParam.0 as u16;
    matches!(vk, 0x08 | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x69)
}

const CALCULATOR: &str = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";

/// Starts the index worker and the Settings loader.
pub fn start(hwnd: HWND, icon_px: i32) {
    INDEX.with(|i| *i.borrow_mut() = Some(Index::start(hwnd, icon_px)));
    MFT.with(|i| *i.borrow_mut() = Some(Mft::start(hwnd, icon_px)));
    let target = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("start-settings".into()).spawn(move || {
        // SAFETY: COM for this worker (indirect strings from package resources); the box goes to the UI thread.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let t = Instant::now();
            let v = sources::load_settings();
            log::line(&format!("settings: loaded in {} ms", t.elapsed().as_millis()));
            let b = Box::into_raw(Box::new(v));
            if PostMessageW(Some(HWND(target as _)), super::WM_SETTINGS, WPARAM(0), LPARAM(b as isize)).is_err() {
                drop(Box::from_raw(b));
            }
            if com {
                CoUninitialize();
            }
        }
    });
}

pub fn settings_loaded(v: Vec<Setting>) {
    with(|s| {
        s.settings_index = v.iter().map(|x| search::Entry::new(&x.name, &x.keywords)).collect();
        s.settings = v;
        s.warm();
    });
}

/// A typed UTF-16 unit from WM_CHAR. Search answers once for a supplementary character.
pub fn ch(unit: u16) {
    if (0xd800..=0xdbff).contains(&unit) {
        HIGH_SURROGATE.set(Some(unit));
        return;
    }
    let lead = HIGH_SURROGATE.take();
    let c = if (0xdc00..=0xdfff).contains(&unit) {
        lead.and_then(|lead| char::decode_utf16([lead, unit]).next()?.ok())
    } else {
        char::from_u32(u32::from(unit))
    };
    if let Some(c) = c.filter(|c| !c.is_control()) {
        super::flyout::close();
        let mut buffer = [0; 4];
        let text = c.encode_utf8(&mut buffer);
        answer("character", |edit, query| edit.replace(query, text));
    } else {
        super::redraw();
    }
}

pub fn reset_input() {
    HIGH_SURROGATE.set(None);
}

fn qpc() -> i64 {
    let mut v = 0;
    // SAFETY: writes the counter into a local.
    let _ = unsafe { QueryPerformanceCounter(&mut v) };
    v
}

/// The QPC time of the first vblank after `at`, when DWM composes the frame presented before it,
/// and the refresh period, from DWM's timing info.
fn next_vblank(at: i64) -> Option<(i64, i64)> {
    let mut t = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    // SAFETY: fills a local struct sized above.
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t) }.ok()?;
    let period = t.qpcRefreshPeriod as i64;
    if period <= 0 {
        return None;
    }
    let mut v = t.qpcVBlank as i64;
    if v < at {
        v += ((at - v) / period + 1) * period;
    }
    Some((v, period))
}

/// How long a key waits for explorust-index's rows before its frame is drawn without them: the
/// pipe answers in 1 to 8 ms while apps rank, so most keys show their files in their own frame.
const MFT_WAIT_MS: f32 = 6.0;

fn to_entries(s: &crate::scene::Start, hits: Vec<crate::index::FileHit>) -> Vec<crate::scene::FileEntry> {
    hits.into_iter()
        .map(|h| crate::scene::FileEntry {
            icon: h.icon.as_ref().and_then(|i| s.bitmap(i)),
            name: h.name,
            path: h.path,
            type_text: h.type_text,
            folder: h.folder,
            rank: h.rank,
            modified: h.modified,
        })
        .collect()
}

/// Waits up to `MFT_WAIT_MS` after `t0` for the MFT rows of `generation` and adds them; other file
/// batches that come meanwhile are handled as usual. True when the rows came.
fn wait_mft_rows(hwnd: HWND, generation: u64, t0: Instant) -> bool {
    let up = MFT.with(|m| m.borrow().as_ref().is_some_and(Mft::up));
    if !up {
        return false;
    }
    let mut msg = MSG::default();
    while t0.elapsed().as_secs_f32() * 1000.0 < MFT_WAIT_MS {
        // SAFETY: takes only the file batches posted to this window; the box is made by `index::post`.
        if unsafe { PeekMessageW(&mut msg, Some(hwnd), crate::index::WM_FILES, crate::index::WM_FILES, PM_REMOVE) }.as_bool() {
            // SAFETY: made by Box::into_raw in a worker and posted once.
            let b = *unsafe { Box::from_raw(msg.lParam.0 as *mut Batch) };
            if b.source == "mft" && b.generation == generation {
                return with(|s| {
                    let e = to_entries(s, b.hits);
                    s.add_files(generation, e, false)
                })
                .unwrap_or(false);
            }
            // The key's frame follows: no draw of its own.
            apply_files(b, false);
        } else {
            std::thread::yield_now();
        }
    }
    false
}

pub(super) fn answer(key: &str, edit: impl FnOnce(&mut crate::edit::Edit, &str) -> String) {
    let mut freq = 0;
    // SAFETY: writes the frequency into a local.
    let _ = unsafe { QueryPerformanceFrequency(&mut freq) };
    let ms = |a: i64, b: i64| (b - a) as f32 * 1000.0 / freq.max(1) as f32;
    let q0 = qpc();
    // SAFETY: the time of the key message being handled and the tick now, both in ms.
    let queued = unsafe { (GetTickCount() as i32).wrapping_sub(GetMessageTime()) };
    let t0 = Instant::now();
    // The pipe query goes out first, so the service answers while apps and settings rank.
    let Some((q, generation, hwnd)) = with(|s| {
        if !s.shown {
            return None;
        }
        let q = edit(&mut s.edit, &s.query);
        s.focus_search();
        (q != s.query).then_some((q, s.found.generation + 1, s.hwnd))
    }).flatten() else {
        super::redraw();
        return;
    };
    MFT.with(|i| {
        if let Some(i) = i.borrow().as_ref() {
            i.query(generation, &q);
        }
    });
    INDEX.with(|i| {
        if let Some(i) = i.borrow().as_ref() {
            i.query(generation, &q);
        }
    });
    KEY_AT.with(|k| *k.borrow_mut() = Some(t0));
    // The log says how much was typed, never what.
    let typed = q.chars().count();
    let Some(ranked) = with(|s| {
        let g = s.set_query(q.clone());
        debug_assert_eq!(g, generation);
        t0.elapsed().as_secs_f32() * 1000.0
    }) else {
        return;
    };
    // SAFETY: the time of the key message being handled.
    let msg_time = unsafe { GetMessageTime() } as u32;
    if text_key_queued(hwnd) {
        let n = with(|s| {
            let e = s.pending_search_keys.get_or_insert((0, msg_time));
            e.0 += 1;
            e.0
        })
        .unwrap_or(0);
        log::line(&format!("search key {key}, {typed} typed: queue {} ms, ranked {ranked:.2} ms, frame left to the queued key ({n} so far)", queued.max(0)));
        return;
    }
    let rows = !q.trim().is_empty() && wait_mft_rows(hwnd, generation, t0);
    let waited = t0.elapsed().as_secs_f32() * 1000.0;
    let Some(Some((coalesced, apps, settings, calc, files_n))) = with(|s| {
        let coalesced = s.pending_search_keys;
        if let Err(e) = s.draw() {
            let pending = s.pending_search_keys.get_or_insert((0, msg_time));
            pending.0 += 1;
            log::line(&format!("search key: draw failed: {e}"));
            return None;
        }
        Some((coalesced, s.found.apps.len(), s.found.settings.len(), s.found.calc.is_some(), s.found.files.len()))
    }) else {
        return;
    };
    let qp = qpc();
    let present = ms(q0, qp);
    let vblank = next_vblank(qp);
    let queued = queued.max(0) as f32;
    let (frame, refresh) = vblank.map_or((present, 0.0), |(v, p)| (ms(q0, v), ms(0, p)));
    // Timed from the oldest key this frame answers for when earlier keys left it their frame.
    let since_oldest = coalesced.map(|(_, t)| msg_time.wrapping_sub(t) as i32 as f32).unwrap_or(0.0).max(0.0);
    let total = queued + frame + since_oldest;
    log::line(&format!(
        "search key {key}, {typed} typed: queue {queued} ms, ranked {ranked:.2} ms, mft rows {}, presented {present:.1} ms, shown at the vblank {frame:.1} ms (refresh {refresh:.1} ms), key to frame {total:.1} ms{}{}; apps {apps}, settings {settings}, files {files_n}{}",
        if rows { format!("in this frame at {waited:.1} ms") } else { format!("not in this frame (waited {waited:.1} ms)") },
        coalesced.map(|(n, _)| format!(" from the oldest of {} keys ({since_oldest:.0} ms before this one)", n + 1)).unwrap_or_default(),
        if total <= 16.0 { "" } else { " (over 16)" },
        if calc { ", calculator" } else { "" }
    ));
    if rows {
        mft_timed(generation, total, files_n, "in the key's frame");
    }
}

/// Records the key to MFT rows on screen time of `generation` once, with p50 and p95 every 30 keys.
fn mft_timed(generation: u64, on_screen: f32, n: usize, how: &str) {
    MFT_TIMED.with(|m| {
        let mut m = m.borrow_mut();
        if m.0 == generation {
            return;
        }
        m.0 = generation;
        m.1.push(on_screen);
        log::line(&format!("search mft rows: {n} file rows on screen {on_screen:.1} ms after the key, {how}{}", if on_screen <= 16.0 { "" } else { " (over 16)" }));
        if m.1.len() % 30 == 0 {
            let v = &m.1[m.1.len() - 30..];
            log::line(&format!("search mft rows: last 30 keys, key to rows on screen p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms", percentile(v, 0.5), percentile(v, 0.95), percentile(v, 1.0)));
        }
    });
}

/// A batch of files from the index worker. The MFT rows come first with no icon (timed from the
/// key to the vblank that shows them, p50 and p95 every 30 keys), their icons in a second batch.
pub fn files(b: Batch) {
    // A text key waiting draws everything with its own frame.
    let draw = with(|s| s.hwnd).is_some_and(|h| !text_key_queued(h));
    apply_files(b, draw);
}

fn apply_files(b: Batch, draw: bool) {
    let after = KEY_AT.with(|k| k.borrow().map(|t| t.elapsed().as_secs_f32() * 1000.0)).unwrap_or(0.0);
    let n = b.hits.len();
    let t = Instant::now();
    let icons = b.source == crate::mft::ICONS;
    let shown = with(|s| {
        let entries = to_entries(s, b.hits);
        let ok = if icons { s.update_files(b.generation, entries) } else { s.add_files(b.generation, entries, b.done) };
        if ok && draw && let Err(e) = s.draw() {
            log::line(&format!("search files: draw failed: {e}"));
            return None;
        }
        ok.then_some(s.found.generation)
    })
    .flatten();
    let Some(generation) = shown else { return };
    let drawn = t.elapsed().as_secs_f32() * 1000.0;
    if b.source == "mft" && n > 0 && draw {
        let mut freq = 0;
        // SAFETY: writes the frequency into a local.
        let _ = unsafe { QueryPerformanceFrequency(&mut freq) };
        let now = qpc();
        let wait = next_vblank(now).map_or(0.0, |(v, _)| (v - now) as f32 * 1000.0 / freq.max(1) as f32);
        mft_timed(generation, after + drawn + wait, n, &format!("a later frame (batch at {after:.1} ms, drawn {drawn:.1} ms)"));
    } else if n > 0 || b.done {
        log::line(&format!(
            "search files: +{n} from {}{} at {after:.1} ms after the key (source {:.1} ms), {}",
            b.source,
            if b.done { ", done" } else { "" },
            b.ms,
            if draw { format!("drawn in {drawn:.1} ms") } else { "drawn with the key's frame".into() },
        ));
    }
}

fn percentile(v: &[f32], p: f32) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    s[((s.len() - 1) as f32 * p).round() as usize]
}

/// What the selected result and one of its actions point at.
enum Do {
    App(String, Act),
    Setting(String),
    Path(String, bool, Act),
    Calc(String, Act),
}

/// Runs action `i` of the selected result.
pub fn run_action(i: usize) {
    if let Some(what) = with(|s| target(s, i)).flatten() {
        run(what);
    }
}

/// Action `i` of the selected result.
fn target(s: &Start, i: usize) -> Option<Do> {
    let h = s.selected()?;
    let act = *s.actions_of(h).get(i)?;
    Some(match h.kind {
        Kind::App => Do::App(s.apps[h.index].aumid.clone(), act),
        Kind::Setting => Do::Setting(s.settings[h.index].link.clone()),
        Kind::File | Kind::Folder => {
            let f = &s.found.files[h.index];
            Do::Path(f.path.clone(), f.folder, act)
        }
        Kind::Calc => Do::Calc(s.found.calc.clone()?.1, act),
    })
}

fn run(what: Do) {
    let hwnd = super::menu_hwnd();
    match what {
        Do::App(aumid, Act::Open) => launch(Target::App(aumid), "search"),
        Do::App(aumid, Act::RunAs) => {
            log::line(&format!("search action run as administrator: {aumid}"));
            background("run as admin", move || sources::shell_execute(&format!("shell:AppsFolder\\{aumid}"), Some("runas"), None));
            hide(false, "launched");
        }
        Do::App(aumid, Act::Location) => {
            folder_action(move || sources::shell_execute(&format!("shell:AppsFolder\\{aumid}"), Some("openfilelocation"), None));
        }
        Do::App(aumid, a @ (Act::Pin | Act::Unpin)) => {
            with(|s| {
                if a == Act::Pin {
                    s.pins.push(aumid.clone());
                } else {
                    s.pins.retain(|p| !p.eq_ignore_ascii_case(&aumid));
                }
                apps::save_pins(&s.pins);
                s.dirty = true;
            });
            super::redraw();
            log::line(&format!("search action {}: {aumid}", if a == Act::Pin { "pin" } else { "unpin" }));
        }
        Do::Setting(link) => {
            log::line(&format!("search action open setting {link}"));
            let l = link.clone();
            background("setting", move || sources::shell_execute(&l, None, None));
            hide(false, "launched");
        }
        Do::Path(path, false, Act::Open) => launch(Target::File(path), "search"),
        Do::Path(path, true, Act::Open) => {
            // A folder opens in File Explorer: never start explorer.exe from a test session.
            folder_action(move || sources::shell_execute(&path, None, None));
        }
        Do::Path(path, _, Act::Location) => folder_action(move || open_location(&path)),
        Do::Path(path, _, _) => {
            let ok = sources::copy_text(hwnd, &path);
            log::line(&format!("search action copy full path: {}", if ok { "copied" } else { "clipboard busy" }));
            hide(true, "copied");
        }
        Do::Calc(v, Act::Copy) => {
            let ok = sources::copy_text(hwnd, &v);
            log::line(&format!("search action copy calculator result: {}", if ok { "copied" } else { "clipboard busy" }));
            hide(true, "copied");
        }
        Do::Calc(_, _) => launch(Target::App(CALCULATOR.into()), "search calculator"),
        Do::App(..) => {}
    }
}

/// Runs a shell call on a worker thread (COM up), logging a failure.
pub(super) fn background(what: &'static str, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let _ = std::thread::Builder::new().name("start-action".into()).spawn(move || {
        // SAFETY: COM for this worker thread, balanced below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let t = Instant::now();
        match f() {
            Ok(()) => log::line(&format!("search action {what}: done in {} ms", t.elapsed().as_millis())),
            Err(e) => log::line(&format!("search action {what}: failed: {e}")),
        }
        if com {
            // SAFETY: balances the call above.
            unsafe { CoUninitialize() };
        }
    });
}

/// Opens a folder window, which is File Explorer until explorust's own: logged only in the dev exe.
fn folder_action(f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    if power::is_dry() {
        log::line("search action folder: dry run, a folder window would start explorer.exe");
        hide(true, "folder dry run");
        return;
    }
    background("folder", f);
    hide(false, "launched");
}

fn open_location(path: &str) -> Result<(), String> {
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: parses the path, opens its folder with it selected, frees the ID list.
    unsafe {
        SHParseDisplayName(&HSTRING::from(path), None, &mut pidl, 0, None).map_err(|e| format!("parse: {e}"))?;
        let r = SHOpenFolderAndSelectItems(pidl, None, 0).map_err(|e| format!("SHOpenFolderAndSelectItems: {e}"));
        CoTaskMemFree(Some(pidl as _));
        r
    }
}

/// Everything result row `i` can do, at a point. What it runs is fixed now: files found meanwhile
/// may move the rows.
pub fn context(i: usize, x: f32, y: f32, keyboard: bool) {
    let Some((choices, targets)) = with(|s| {
        if s.view != View::Search {
            return None;
        }
        s.found.sel = Some(i);
        s.dirty = true;
        let acts = s.actions();
        let choices: Vec<_> = acts.iter().enumerate().map(|(k, &act)| Choice::new(k as u32, act.glyph(), s.act_label(act))).collect();
        let targets: Vec<_> = (0..acts.len()).filter_map(|k| target(s, k)).collect();
        (choices.len() == targets.len()).then_some((choices, targets))
    })
    .flatten() else {
        return;
    };
    super::flyout::open(At::Point(x, y), choices, keyboard, move |k| {
        if let Some(what) = targets.into_iter().nth(k as usize) {
            run(what);
        }
    });
}
