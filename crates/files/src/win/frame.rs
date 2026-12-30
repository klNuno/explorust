//! A File Explorer window: our chrome on a composition swap chain over Mica at the top, Windows'
//! `ExplorerBrowser` (one per tab) below it. The frame is custom (the tab strip is the caption)
//! but keeps Windows' resize borders, shadow, rounded corners and animations.

use crate::address::TypedAddress;
use crate::edit::LineEdit;
use crate::history::Move;
use crate::layout::{self as L, Cmd, Hit};
use crate::panes::Panes;
use crate::shortcuts::{Shortcut, shortcut};
use crate::stops::{self, Stop};
use crate::text::Strings;
use crate::win::chrome::{self, TabView};
use crate::win::details::Pane;
use crate::win::gfx::{Canvas, Shared};
use crate::completions::Completions;
use crate::contextual::Extra;
use crate::restyle::Restyle;
use crate::win::shell::{self, Pidl};
use crate::win::tab::{self, Tab};
use crate::win::input::{self, BrowserInput};
use crate::win::{address, breadcrumb, clipboard, drops, folder_options, icons, log, menus, operations, search, share, shellwindows, tree};
use render::style::{self, Native, Part, WindowStyle};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, BeginPaint, ClientToScreen, EndPaint, FillRect, GetStockObject, HBRUSH, HDC,
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::System::Com::IServiceProvider;
use windows::Win32::UI::Shell::{
    DefSubclassProc, FOLDERVIEWMODE, FVM_AUTO, IInputObject, IShellView, SIGDN_DESKTOPABSOLUTEEDITING, SVGIO_ALLVIEW, SVGIO_SELECTION,
    SVSI_DESELECTOTHERS, SVSI_ENSUREVISIBLE, SVSI_FOCUSED, SVSI_SELECT, SVUIA_ACTIVATE_FOCUS, SetWindowSubclass,
};
use windows_core::Interface;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{PCWSTR, w};

mod command_menus;
mod context_menus;
mod extras;
mod dragged;
mod full_screen;
mod tips;
mod panes;

pub use dragged::{drag_held, drag_left, dragged_over, folder_at};

const CLASS: PCWSTR = w!("explorust.FilesWindow");
pub const MSG_RELAYOUT: u32 = 0x8000 + 0x123;
/// A browser or a caller of the window list queued a destination.
const MSG_BROWSE: u32 = 0x8000 + 0x124;
/// A middle click on the items view selected what it hit: open it in a tab.
const MSG_MIDDLE: u32 = 0x8000 + 0x125;
const MSG_HISTORY: u32 = 0x8000 + 0x12D;
/// A restyle deferred while the frame was borrowed.
const MSG_RESTYLE: u32 = 0x8000 + 0x131;
/// A new tab's folder resolved off this window's STA waits in its frame's `new_tabs`.
const MSG_NEW_TAB: u32 = 0x8000 + 0x132;
/// A command bar menu to open (`Frame::asked`).
const MSG_COMMAND_MENU: u32 = 0x8000 + 0x133;
/// `WM_POPUPSYSTEMMENU`: the taskbar asks a window for its menu (lParam: a screen point).
const MSG_SYSTEM_MENU: u32 = 0x0313;
/// How far a second window on the same folder sits from the first, in DIPs.
const NEW_WINDOW_OFFSET: f32 = 26.0;

/// Resolves `folder` on its own STA and queues it on the frame's `new_tabs` with a payload-free
/// wake to `hwnd`, so a slow redirected folder never freezes a live window. The frame owns the
/// result: closing it drops what its window never took.
fn resolve_new_tab(hwnd: HWND, folder: crate::start_folder::StartFolder, queue: Arc<Completions<Option<Pidl>>>) {
    let target = hwnd.0 as isize;
    let spawned = std::thread::Builder::new().name("files-new-tab".into()).spawn(move || {
        // SAFETY: an STA for this thread's Shell parsing, released before it ends.
        let ole = unsafe { windows::Win32::System::Ole::OleInitialize(None) }.is_ok();
        let t = Instant::now();
        let start = shell::open_start_folder(folder);
        log::line(&format!("new tab {folder:?} resolved in {:.1} ms off the window thread", t.elapsed().as_secs_f64() * 1000.0));
        if !queue.push(start, || unsafe { PostMessageW(Some(HWND(target as _)), MSG_NEW_TAB, WPARAM(0), LPARAM(0)) }.is_ok()) {
            log::line(&format!("new tab {folder:?}: its window closed first"));
        }
        if ole {
            unsafe { windows::Win32::System::Ole::OleUninitialize() };
        }
    });
    if let Err(e) = spawned {
        log::line(&format!("new tab: no resolver thread: {e}"));
    }
}
const TIMER_CLIPBOARD_NOTICE: usize = 3;
const TIMER_ADDRESS_SCROLL: usize = 4;
const TIMER_TIP: usize = 5;
const TIMER_REVEAL: usize = 6;
const ADDRESS_SCROLL_INTERVAL_MS: u32 = 30;

type DetailsKey = (usize, usize, Option<Pidl>, i32, render::style::roles::Roles, (i32, i32, u32));

pub struct Frame {
    pub hwnd: HWND,
    canvas: Canvas,
    tabs: Vec<Tab>,
    active: usize,
    reload_folder: Arc<Mutex<Option<String>>>,
    next_id: usize,
    hover: Hit,
    pressed: Hit,
    spans: Vec<L::HitSpan>,
    /// The chrome's keyboard stops as last drawn, and the one with the focus.
    stops: Vec<Stop>,
    focus: Option<Hit>,
    crumb_request: usize,
    crumb_menu: Option<(POINT, Pidl)>,
    crumb_worker: Option<breadcrumb::Worker>,
    address: Option<LineEdit>,
    address_pointer_x: Option<i32>,
    address_scroll: Option<f32>,
    address_scroll_timer: bool,
    addresses: address::Addresses,
    search: LineEdit,
    search_focus: bool,
    /// The right-click menu of the text box being edited is open.
    text_menu: bool,
    /// The command bar's menu to open next.
    asked: Option<Cmd>,
    /// The buttons that come with the folder and the selection, what they were made for, and
    /// where they are.
    extras: Vec<Extra>,
    extras_for: Option<extras::Made>,
    extra_spans: Vec<L::HitSpan>,
    extra_spans_width: Option<u32>,
    details_for: Option<DetailsKey>,
    selection_changes: usize,
    search_worker: Option<search::Worker>,
    operations: Option<operations::Worker>,
    clipboard_notice: Option<menu::TrackingTip>,
    /// How often the tree was asked for the current folder, whose branches it fills on its own time.
    reveal_tries: usize,
    /// The tooltip of the hovered control.
    tip: Option<menu::TrackingTip>,
    sharing: Option<share::Registration>,
    share_available: bool,
    details: Option<Pane>,
    panes: Panes,
    full_screen: Option<full_screen::Before>,
    /// Wheel movement too small for a zoom notch yet.
    wheel_rest: i32,
    s: &'static Strings,
    icons: HashMap<usize, ID2D1Bitmap1>,
    icon_cache: icons::Cache<ID2D1Bitmap1>,
    icon_worker: Option<icons::Worker>,
    window_active: bool,
    tracking: bool,
    parked: bool,
    initial_view_themed: bool,
    initial_navigation_failed: bool,
    /// Client size and DPI of the last layout.
    laid_out: (i32, i32, u32),
    /// When the window was asked for, until its view is ready (logged then).
    pub opened: Option<Instant>,
    /// Cookie of the window in the shell's window list.
    listing: Option<shellwindows::Listing>,
    /// The first frame of the chrome sent to the composition since `show`.
    presented: Option<Instant>,
    /// An item (absolute ID list) to select once its folder shows.
    select: Option<Pidl>,
    /// A tab dragged off the strip, torn into a new window on release.
    tear: Option<usize>,
    /// New tabs resolved off this window's STA, until the window opens them or closes.
    new_tabs: Arc<Completions<Option<Pidl>>>,
}

struct FrameSlot {
    frame: RefCell<Frame>,
    navigation_wake: Cell<bool>,
    search_wake: Cell<bool>,
    crumb_wake: Cell<bool>,
    icon_wake: Cell<bool>,
    operation_wake: Cell<Option<usize>>,
    /// Coalesced selection-change wake: set while a MSG_SELECTION is queued.
    selection_wake: Cell<bool>,
    /// A selection-change message that arrived while the frame was borrowed.
    selection_deferred: Cell<bool>,
    /// A style change that arrived while the frame was borrowed (a nested menu or COM loop).
    restyle: Restyle,
    /// A new tab's wake that arrived while the frame was borrowed.
    new_tab_wake: Cell<bool>,
    minimized: Cell<bool>,
}

impl FrameSlot {
    fn with<R>(&self, hwnd: HWND, f: impl FnOnce(&mut Frame) -> R) -> Option<R> {
        let mut frame = self.frame.try_borrow_mut().ok()?;
        let result = f(&mut frame);
        drop(frame);
        if self.navigation_wake.replace(false) {
            unsafe { let _ = PostMessageW(Some(hwnd), tab::MSG_NAVIGATION, WPARAM(0), LPARAM(0)); }
        }
        if self.search_wake.replace(false) {
            unsafe { let _ = PostMessageW(Some(hwnd), search::MSG_RESULTS, WPARAM(0), LPARAM(0)); }
        }
        if self.crumb_wake.replace(false) {
            unsafe { let _ = PostMessageW(Some(hwnd), breadcrumb::MSG_CHILDREN, WPARAM(0), LPARAM(0)); }
        }
        if self.icon_wake.replace(false) {
            unsafe { let _ = PostMessageW(Some(hwnd), icons::MSG_ICON, WPARAM(0), LPARAM(0)); }
        }
        if let Some(worker) = self.operation_wake.take() {
            unsafe { let _ = PostMessageW(Some(hwnd), operations::MSG_OPERATION, WPARAM(worker), LPARAM(0)); }
        }
        if self.selection_deferred.replace(false) {
            unsafe { let _ = PostMessageW(Some(hwnd), tab::MSG_SELECTION, WPARAM(0), LPARAM(0)); }
        }
        if self.new_tab_wake.replace(false) {
            unsafe { let _ = PostMessageW(Some(hwnd), MSG_NEW_TAB, WPARAM(0), LPARAM(0)); }
        }
        if self.restyle.borrow_ended() {
            unsafe { let _ = PostMessageW(Some(hwnd), MSG_RESTYLE, WPARAM(0), LPARAM(0)); }
        }
        Some(result)
    }
}

thread_local! {
    static FRAMES: RefCell<Vec<(HWND, Rc<FrameSlot>)>> = const { RefCell::new(Vec::new()) };
    static SHARED: RefCell<Option<(Rc<Shared>, &'static Strings)>> = const { RefCell::new(None) };
    static NEW_WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
    /// A frame that warms up, and the cloaked window around it.
    static STAGE: Cell<Option<(HWND, HWND)>> = const { Cell::new(None) };
    static BROWSES: RefCell<Vec<(HWND, usize, Pidl)>> = const { RefCell::new(Vec::new()) };
    static NAVIGATION: RefCell<Vec<(HWND, usize, tab::Navigation)>> = const { RefCell::new(Vec::new()) };
}

/// Registers the window class and keeps the shared drawing devices and command window.
pub fn init(sh: Rc<Shared>, s: &'static Strings, cmd: HWND) {
    SHARED.with(|x| *x.borrow_mut() = Some((sh, s)));
    NEW_WINDOW.with(|c| c.set(Some(cmd)));
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassExW(&class);
    }
}

fn find(hwnd: HWND) -> Option<Rc<FrameSlot>> {
    FRAMES.with(|f| f.borrow().iter().find(|(h, _)| *h == hwnd).map(|(_, r)| r.clone()))
}

/// A style.json or theme change: the frame margins and the chrome follow. The native panes keep
/// Windows' own opaque fill. A frame busy further up the stack retries once its borrow ends.
fn restyle(hwnd: HWND) {
    let Some(slot) = find(hwnd) else { return };
    let busy = slot.frame.try_borrow_mut().is_err();
    if !slot.restyle.request(busy) || slot.with(hwnd, |f| {
        if let Some(s) = SHARED.with(|x| x.borrow().as_ref().map(|shared| shared.1)) && !std::ptr::eq(s, f.s) {
            f.s = s;
            f.extra_spans_width = None;
            if let Some(details) = &mut f.details {
                details.forget();
            }
        }
        f.extend_frame();
        f.draw();
    }).is_none() {
        return;
    }
    unsafe {
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN);
    }
}

/// The language changed: the texts of this thread's frames are read again and drawn.
fn speak(hwnd: HWND) {
    let s = crate::text::for_language(&super::ui_language());
    SHARED.with(|x| {
        if let Some(shared) = x.borrow_mut().as_mut() {
            shared.1 = s;
        }
    });
    restyle(hwnd);
}

/// Runs `f` on the frame of `hwnd` unless it is already in use further up the stack.
fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Frame) -> R) -> Option<R> {
    find(hwnd)?.with(hwnd, f)
}

fn owner_route(defview: HWND, view: &IShellView, items: bool) -> Option<menu::OwnerRoute> {
    let hwnd = unsafe { GetAncestor(defview, GA_ROOT) };
    let commands = NEW_WINDOW.with(Cell::get)?.0 as isize;
    let frame = hwnd.0 as isize;
    let selection = if items { shell::selection(view).ok() } else { None };
    let target = if items {
        let first = selection.as_deref().and_then(|items| match items {
            [item] => Some(item.clone()),
            _ => None,
        });
        first.map(operations::PasteTarget::Selection)
    } else {
        shell::view_folder(view).map(operations::PasteTarget::Folder)
    };
    let handles_paste = target.is_some();
    let paste = with(hwnd, |frame| {
        let tab = frame.tab()?;
        if tab.shell_view().as_ref() != Some(view) {
            return None;
        }
        let id = tab.id;
        let target = target?;
        frame.operation_worker().map(|worker| worker.paste_destination(id, target, HWND(commands as _)))
    }).flatten();
    Some(Arc::new(move |verb| match verb {
        menu::OwnerVerb::Cut | menu::OwnerVerb::Copy if items => {
            if let Some(items) = selection.as_ref().filter(|items| !items.is_empty()) {
                clipboard::publish(HWND(commands as _), items.clone(), verb == menu::OwnerVerb::Cut);
            }
            true
        }
        menu::OwnerVerb::Paste if handles_paste => {
            if let Some(destination) = &paste {
                destination.submit();
            }
            true
        }
        menu::OwnerVerb::NewTab if items => {
            let folders: Vec<Pidl> = selection.iter().flatten().filter_map(|p| shell::folder_target(&p.item().ok()?)).collect();
            open_behind(HWND(frame as _), &folders);
            true
        }
        _ => false,
    }))
}

/// Opens `folders` in tabs behind the active one.
pub fn open_behind(hwnd: HWND, folders: &[Pidl]) {
    with(hwnd, |frame| {
        // Each tab goes right after the active one: the last folder first keeps their order.
        for folder in folders.iter().rev() {
            if let Err(e) = frame.add_background_tab(folder) {
                log::line(&format!("new tab behind failed: {e}"));
            }
        }
        frame.draw();
    });
}

/// Opens `folder` in the active tab.
pub fn open_here(hwnd: HWND, folder: &Pidl) {
    with(hwnd, |frame| frame.tab().map(|tab| tab.browse(folder)));
}

fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 }
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    r
}

/// Creates a hidden window on `place`, its view loading; `show` puts it on screen.
pub fn create(place: &Pidl, x: i32, y: i32, reload_folder: Arc<Mutex<Option<String>>>) -> windows_core::Result<HWND> {
    let (sh, s) = SHARED.with(|x| x.borrow().clone()).ok_or_else(windows_core::Error::empty)?;
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            w!("File Explorer"),
            // DWM still paints caption buttons for WS_SYSMENU when maximized, and animates the opening
            // of a window with WS_CAPTION only.
            (WS_OVERLAPPEDWINDOW & !WS_SYSMENU) | WS_CLIPCHILDREN,
            x,
            y,
            1100,
            680,
            None,
            None,
            Some(inst.into()),
            None,
        )?;
        // The prepared window never reaches composition, including during shell view creation.
        cloak(hwnd, true);
        // explorust knows its folder windows by their class; Smooth and other taskbars need Explorer's id.
        if let Err(error) = shelldata::items::set_window_app_id(hwnd, Some("Microsoft.Windows.Explorer")) {
            log::line(&format!("Files window {:#x}, app id: {error}", hwnd.0 as usize));
        }
        let k = scale(hwnd);
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        style::bind_with_repaint(hwnd, Part::Files, WindowStyle {
            native: Native::Mica, border: DWMWA_COLOR_DEFAULT, corner: DWMWCP_DEFAULT, popup: false,
        }, Some(restyle));
        shell::allow_dark(hwnd);
        let rc = client(hwnd);
        let chrome_height = (L::CHROME_H * k).ceil() as u32;
        let canvas = match Canvas::new(sh, hwnd, rc.right as u32, chrome_height, 96.0 * k) {
            Ok(canvas) => canvas,
            Err(error) => {
                let _ = DestroyWindow(hwnd);
                return Err(error);
            }
        };
        let frame = Frame {
            hwnd,
            canvas,
            tabs: Vec::new(),
            active: 0,
            reload_folder,
            next_id: 1,
            hover: Hit::None,
            pressed: Hit::None,
            spans: Vec::new(),
            stops: Vec::new(),
            focus: None,
            crumb_request: 0,
            crumb_menu: None,
            crumb_worker: None,
            address: None,
            address_pointer_x: None,
            address_scroll: None,
            address_scroll_timer: false,
            addresses: address::Addresses::new(),
            search: LineEdit::default(),
            search_focus: false,
            text_menu: false,
            asked: None,
            reveal_tries: 0,
            extras: Vec::new(),
            extras_for: None,
            extra_spans: Vec::new(),
            extra_spans_width: None,
            details_for: None,
            selection_changes: 0,
            search_worker: None,
            operations: None,
            clipboard_notice: None,
            tip: None,
            sharing: None,
            share_available: share::available(),
            details: None,
            panes: Panes { navigation: shell::navigation_pane_visible(), preview: shell::right_pane() == crate::panes::Right::Preview },
            full_screen: None,
            wheel_rest: 0,
            s,
            icons: HashMap::new(),
            icon_cache: icons::Cache::default(),
            icon_worker: None,
            window_active: false,
            tracking: false,
            parked: true,
            initial_view_themed: false,
            initial_navigation_failed: false,
            laid_out: (0, 0, 0),
            opened: None,
            listing: None,
            presented: None,
            select: None,
            tear: None,
            new_tabs: Arc::default(),
        };
        let rc = Rc::new(FrameSlot {
            frame: RefCell::new(frame), navigation_wake: Cell::new(false), search_wake: Cell::new(false),
            crumb_wake: Cell::new(false),
            icon_wake: Cell::new(false),
            operation_wake: Cell::new(None),
            selection_wake: Cell::new(false),
            selection_deferred: Cell::new(false),
            restyle: Restyle::default(),
            new_tab_wake: Cell::new(false),
            minimized: Cell::new(false),
        });
        FRAMES.with(|f| f.borrow_mut().push((hwnd, rc.clone())));
        drops::register(hwnd);
        // The frame becomes the whole window except Windows' resize borders.
        let prepared = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)
            .and_then(|()| {
                rc.with(hwnd, |fr| {
                    fr.extend_frame();
                    fr.add_tab(place)
                }).expect("new frame is not borrowed")
            });
        if let Err(error) = prepared {
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
        Ok(hwnd)
    }
}

pub enum Preparation {
    Waiting,
    Ready,
    Failed,
}

/// Retarget the initial tab while keeping its prepared frame and ExplorerBrowser alive.
pub fn retarget_spare(hwnd: HWND, place: &Pidl, selection: Option<Pidl>, requested: Instant) -> bool {
    with(hwnd, |f| {
        f.parked = true;
        f.initial_view_themed = false;
        f.initial_navigation_failed = false;
        f.opened = Some(requested);
        f.select = selection;
        f.icons.clear();
        f.active = 0;
        if let Some(tab) = f.tabs.first_mut() {
            tab.history.clear();
            tab.title.clear();
            tab.crumbs.clear();
            tab.item = None;
            tab.path = None;
            tab.clear_search(false);
            if tab.browse(place).is_ok() {
                return true;
            }
        }
        f.tabs.clear();
        f.add_tab(place).is_ok()
    }).unwrap_or(false)
}

/// The first navigation fills the caption, address bar and native items view while hidden.
pub fn prepare(hwnd: HWND) -> Preparation {
    with(hwnd, |f| {
        if f.initial_navigation_failed {
            return Preparation::Failed;
        }
        let Some(browser) = f.tab().filter(|tab| tab.history.current().is_some()).map(|tab| tab.browser().id) else {
            return Preparation::Waiting;
        };
        // An initial view notification may have arrived while BrowseToIDList held the frame.
        if !f.initial_view_themed {
            f.view_created(browser);
        }
        f.parked = false;
        f.restore_panes();
        f.window_active = true;
        f.draw();
        Preparation::Ready
    }).unwrap_or(Preparation::Failed)
}

/// Gives a window prepared ahead the panes chosen since.
pub fn restore_panes(hwnd: HWND) {
    with(hwnd, Frame::restore_panes);
}

/// Shows a prepared window to User32 only, inside a window that DWM keeps cloaked: Windows' items
/// view lays out, fetches its icons and free space and paints for a visible window alone, and all
/// of that would wait for the first opening. The outer one is a tool window that takes no
/// activation, in no taskbar, no Alt+Tab and no focus order. DWM animates the first show of a
/// top-level window alone, which is why the frame is a child until `rest`.
pub fn warm(hwnd: HWND) {
    // SAFETY: windows of this thread, and a style of our own window that is hidden while it changes.
    let stage = unsafe {
        let mut at = RECT::default();
        let _ = GetWindowRect(hwnd, &mut at);
        let Ok(stage) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Static"), None, WS_POPUP | WS_CLIPCHILDREN,
            at.left, at.top, at.right - at.left, at.bottom - at.top, None, None, None, None,
        ) else {
            log::line("Files spare: no window to warm it in");
            return;
        };
        cloak(stage, true);
        let _ = SetWindowSubclass(stage, Some(pass_on), 0, hwnd.0 as usize);
        let _ = ShowWindow(stage, SW_SHOWNA);
        set_child(hwnd, true);
        let _ = SetParent(hwnd, Some(stage));
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        stage
    };
    STAGE.set(Some((hwnd, stage)));
    repaint(hwnd);
}

/// The stage hears what Windows and Settings tell every top-level window. The frame is none while it
/// is a child, and would open in the last language or with the last folder options.
unsafe extern "system" fn pass_on(stage: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, frame: usize) -> LRESULT {
    // SAFETY: a message for both windows of this thread, its text alive until this returns.
    unsafe {
        if matches!(msg, WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE) {
            SendMessageW(HWND(frame as _), msg, Some(wp), Some(lp));
        }
        DefSubclassProc(stage, msg, wp, lp)
    }
}

/// Hides a window after `warm`, as it was. The view keeps its items, their icons and their places.
pub fn rest(hwnd: HWND) {
    let Some((_, stage)) = STAGE.take().filter(|&(warmed, _)| warmed == hwnd) else { return };
    // SAFETY: windows of this thread; the outer one goes once the frame left it.
    unsafe {
        let mut at = RECT::default();
        let _ = GetWindowRect(stage, &mut at);
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = SetParent(hwnd, None);
        set_child(hwnd, false);
        let _ = SetWindowPos(hwnd, None, at.left, at.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        let _ = DestroyWindow(stage);
    }
    cloak(hwnd, true);
}

fn set_child(hwnd: HWND, on: bool) {
    let child = WS_CHILD.0 as isize;
    // SAFETY: a style of our own window, hidden while it changes.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, if on { style | child } else { style & !child });
    }
}

/// Whether the active tab's view has items yet.
pub fn has_items(hwnd: HWND) -> bool {
    with(hwnd, |f| f.tab().and_then(Tab::folder_view))
        .flatten()
        // SAFETY: a call to the view on its own thread, with the frame free again.
        .is_some_and(|view| unsafe { view.ItemCount(SVGIO_ALLVIEW) }.is_ok_and(|count| count > 0))
}

/// When a window was on screen, and what it took.
pub struct Shown {
    pub shown: Instant,
    /// The first frame of the chrome; none when nothing changed since the window was prepared.
    pub presented: Option<Instant>,
    /// The items and the panes, for the first time.
    pub painted: Instant,
    /// False when Windows left the window behind the one in front.
    pub front: bool,
    pub activated: Instant,
}

/// Puts a prepared window on screen. Nothing here may wait for another process: the key press is
/// already behind.
pub fn show(hwnd: HWND) -> Shown {
    with(hwnd, |f| f.presented = None);
    unsafe {
        // The focus rectangle waits for the keyboard, unless the keyboard opened the window.
        SendMessageW(hwnd, WM_CHANGEUISTATE, Some(WPARAM(UIS_INITIALIZE as usize)), Some(LPARAM(0)));
        // A window prepared ahead is under those used since: its first frame would be too.
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        // DWM animates a window that is shown, not one that is uncloaked.
        cloak(hwnd, false);
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        let shown = Instant::now();
        repaint(hwnd);
        let painted = Instant::now();
        let front = SetForegroundWindow(hwnd).as_bool();
        let activated = Instant::now();
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd);
        Shown { shown, presented: with(hwnd, |f| f.presented).flatten(), painted, front, activated }
    }
}

/// Puts a window on screen in the shell's window list.
pub fn list(hwnd: HWND, place: &Pidl) {
    let listing = shellwindows::register(hwnd, place);
    if with(hwnd, |f| f.listing = listing).is_none() && let Some(listing) = listing {
        listing.revoke();
    }
}

/// Lays the window out, and paints it when it comes back from minimized. False when its frame is
/// busy.
fn relayout(hwnd: HWND) -> bool {
    let done = with(hwnd, |f| f.layout()).is_some();
    if done && find(hwnd).is_some_and(|slot| slot.minimized.replace(false)) {
        repaint(hwnd);
    }
    done
}

/// Paints the window and its panes before returning.
fn repaint(hwnd: HWND) {
    // SAFETY: a repaint of our own window.
    let _ = unsafe { RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW | RDW_ALLCHILDREN) };
}

fn cloak(hwnd: HWND, hide: bool) {
    let value = i32::from(hide);
    if let Err(error) = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&value as *const i32).cast(), 4) } {
        log::line(&format!("Files window {:#x}, cloak {hide}: {error}", hwnd.0 as usize));
    }
}

/// Selects `item` (absolute) once the active tab shows its folder.
pub fn select_after(hwnd: HWND, item: Pidl) {
    with(hwnd, |f| {
        f.select = Some(item);
        f.select_pending();
    });
}

/// The file system path (if any) and the display name of the folder `hwnd` shows.
pub fn location(hwnd: HWND) -> Option<(Option<String>, String)> {
    with(hwnd, |f| f.tab().map(|t| (t.path.clone(), t.title.clone()))).flatten()
}

/// The active tab's view.
pub fn active_view(hwnd: HWND) -> Option<IShellView> {
    with(hwnd, |f| f.tab().and_then(|t| t.shell_view())).flatten()
}

/// The active tab's browser as a service provider.
pub fn browser_services(hwnd: HWND) -> Option<IServiceProvider> {
    with(hwnd, |f| f.tab().and_then(|t| t.browser().eb.cast().ok())).flatten()
}

/// Navigates the active tab to `place` from the message loop (a COM caller is on the stack).
pub fn browse_later(hwnd: HWND, place: Pidl) {
    browse_tab_later(hwnd, 0, place);
}

pub fn browse_tab_later(hwnd: HWND, id: usize, place: Pidl) {
    unsafe {
        if PostMessageW(Some(hwnd), MSG_BROWSE, WPARAM(0), LPARAM(0)).is_ok() {
            BROWSES.with(|pending| pending.borrow_mut().push((hwnd, id, place)));
        }
    }
}

pub fn browser_navigated(hwnd: HWND, id: usize, event: tab::Navigation) {
    if unsafe { PostMessageW(Some(hwnd), tab::MSG_NAVIGATION, WPARAM(0), LPARAM(0)) }.is_ok() {
        NAVIGATION.with(|pending| pending.borrow_mut().push((hwnd, id, event)));
    }
}

/// Coalesces rapid selection notifications so a multi-item change repaints the chrome once.
pub fn selection_changed(hwnd: HWND) {
    let Some(slot) = find(hwnd) else { return };
    if !slot.selection_wake.replace(true)
        && unsafe { PostMessageW(Some(hwnd), tab::MSG_SELECTION, WPARAM(0), LPARAM(0)) }.is_err()
    {
        slot.selection_wake.set(false);
    }
}

/// A middle click on a folder in an items view opens it in a new tab, as Explorer does. The view
/// has no hit test, so the click is replayed as a left click (which selects what it hits) and the
/// frame reads the selection after it.
pub fn middle_click(msg: &MSG) -> bool {
    if msg.message != WM_MBUTTONUP && msg.message != WM_MBUTTONDOWN {
        return false;
    }
    unsafe {
        let class = class_of(msg.hwnd);
        if class == "SysTreeView32" {
            // The press alone would already select the folder and take the current tab there.
            return if msg.message == WM_MBUTTONUP { tree::middle_click(msg.hwnd, msg.pt) } else { tree::is_ours(msg.hwnd) };
        }
        if class != "DirectUIHWND" {
            return false;
        }
        let parent = GetParent(msg.hwnd).unwrap_or_default();
        if class_of(parent) != "SHELLDLL_DefView" {
            return false;
        }
        let root = GetAncestor(msg.hwnd, GA_ROOT);
        if find(root).is_none() {
            return false;
        }
        if msg.message == WM_MBUTTONUP {
            let _ = PostMessageW(Some(msg.hwnd), WM_LBUTTONDOWN, WPARAM(1), msg.lParam);
            let _ = PostMessageW(Some(msg.hwnd), WM_LBUTTONUP, WPARAM(0), msg.lParam);
            let _ = PostMessageW(Some(root), MSG_MIDDLE, WPARAM(0), LPARAM(0));
        }
    }
    true
}

pub fn set_opened(hwnd: HWND, t: Instant) {
    with(hwnd, |f| {
        // A prepared tab already sent NavigationComplete. Charging its next user navigation
        // to this open includes the time spent between opening the window and selecting a folder.
        f.opened = (!f.view_ready()).then_some(t);
    });
}

/// Releases this STA's windows and devices before OLE is uninitialized.
pub fn clear_thread() {
    let all: Vec<HWND> = FRAMES.with(|f| f.borrow().iter().map(|(h, _)| *h).collect());
    for h in all {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
            // DWM gets the intact window for its hide transition, before the browser drops its view.
            let _ = DwmFlush();
            let _ = DestroyWindow(h);
        }
    }
    SHARED.with(|shared| shared.borrow_mut().take());
}

/// Intercept queued input before native browser children consume it. Sent app commands can also
/// reach the frame directly, via DefWindowProc's parent forwarding.
pub fn browser_history(msg: &MSG) -> bool {
    let Some(action) = input::browser_history(msg.message, msg.wParam, msg.lParam) else { return false };
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    if find(root).is_none() {
        return false;
    }
    post_history(root, action);
    true
}

fn post_history(hwnd: HWND, action: BrowserInput) {
    if let BrowserInput::Navigate(direction) = action {
        let forward = usize::from(direction == Move::Forward);
        unsafe { let _ = PostMessageW(Some(hwnd), MSG_HISTORY, WPARAM(forward), LPARAM(0)); }
    }
}

/// Ctrl+wheel over the items: the next view, as in Explorer (`zoom`). The view itself ignores it.
pub fn wheel_zoom(msg: &MSG) -> bool {
    if msg.message != WM_MOUSEWHEEL || !key_down(VK_CONTROL) {
        return false;
    }
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    let (x, y) = point(msg.lParam);
    let delta = (msg.wParam.0 >> 16) as u16 as i16;
    with(root, |f| f.zoom(POINT { x, y }, i32::from(delta))).unwrap_or(false)
}

/// Keys of the message loop: Explorer's shortcuts, then the view's own accelerators (F2,
/// Delete, Ctrl+C...). True when the message was used.
pub fn accelerator(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
        return false;
    }
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    match with(root, |f| f.accelerator(msg)) {
        Some(Accelerator::Handled) => true,
        // Both pump messages or create a window: the frame is free by then.
        Some(Accelerator::SystemMenu) => {
            context_menus::system_at_corner(root);
            true
        }
        // The view can synchronously open a context menu. Release the frame borrow first.
        Some(Accelerator::Panes(browser, forward)) => {
            // The browser walks its own panes (S_OK); past the last one (S_FALSE, which windows-rs
            // gives as a success too) it is the chrome's turn.
            let inside = unsafe { (Interface::vtable(&browser).TranslateAcceleratorIO)(browser.as_raw(), msg) } == S_OK;
            log::line(&format!("keyboard: the panes {} the focus", if inside { "keep" } else { "leave" }));
            if !inside {
                with(root, |f| f.focus_chrome(None, forward));
            }
            true
        }
        Some(Accelerator::Leave(browser)) => {
            if let Err(e) = unsafe { browser.UIActivateIO(true, msg) } {
                log::line(&format!("keyboard: the panes refuse the focus: {e}"));
                with(root, |f| f.focus_view());
            }
            true
        }
        Some(Accelerator::Shell(view)) => (unsafe { view.TranslateAccelerator(msg) }) == S_OK,
        _ => false,
    }
}

enum Accelerator {
    Ignored,
    Handled,
    SystemMenu,
    Shell(IShellView),
    /// Tab or F6 in the browser's panes (forward or back), then from the chrome into them.
    Panes(IInputObject, bool),
    Leave(IInputObject),
}

pub fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

impl Frame {
    fn scale(&self) -> f32 {
        scale(self.hwnd)
    }

    /// Height of the chrome, none in full screen.
    fn chrome_px(&self) -> i32 {
        if self.full_screen.is_some() {
            return 0;
        }
        (L::CHROME_H * self.scale()).ceil() as i32
    }

    fn extend_frame(&self) {
        let m = MARGINS {
            cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: self.chrome_px(), cyBottomHeight: 0
        };
        // A refused extension leaves no backdrop under the chrome: this window paints its solid
        // colour until a later extension succeeds. The callers draw next.
        let ok = unsafe { DwmExtendFrameIntoClientArea(self.hwnd, &m) }.is_ok();
        let _ = style::report_margins(self.hwnd, ok);
    }

    fn view_rect(&self) -> RECT {
        let r = client(self.hwnd);
        let right = if self.details.is_some() { self.detail_rect().left } else { r.right };
        RECT { left: 0, top: self.chrome_px(), right, bottom: r.bottom }
    }

    fn detail_rect(&self) -> RECT {
        let mut bounds = client(self.hwnd);
        let scale = self.scale();
        let width = (bounds.right as f32 / scale * 0.3).clamp(180.0, 280.0);
        bounds.left = (bounds.right - (width * scale).round() as i32).max(0);
        bounds.top = self.chrome_px();
        bounds
    }

    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn view_ready(&self) -> bool {
        self.tab().is_some_and(|tab| tab.history.current().is_some())
    }

    fn add_tab(&mut self, place: &Pidl) -> windows_core::Result<()> {
        let id = self.next_id;
        self.next_id += 1;
        let t = Tab::new(self.hwnd, id, self.view_rect(), self.panes)?;
        t.browse(place)?;
        self.suspend_search();
        if let Some(old) = self.tab() {
            old.show(false);
        }
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        Ok(())
    }

    /// A tab after the active one that loads behind it (middle click).
    fn add_background_tab(&mut self, place: &Pidl) -> windows_core::Result<()> {
        let id = self.next_id;
        self.next_id += 1;
        let t = Tab::new(self.hwnd, id, self.view_rect(), self.panes)?;
        t.show(false);
        t.browse(place)?;
        self.tabs.insert(self.active + 1, t);
        Ok(())
    }

    /// Middle click replayed: the folder the click selected opens in a background tab.
    fn middle_open(&mut self) {
        let Some(item) = self.tab().and_then(|t| t.shell_view()).as_ref().and_then(shell::single_selection) else {
            return;
        };
        let Some(p) = shell::folder_target(&item) else { return };
        match self.add_background_tab(&p) {
            Ok(()) => log::line(&format!("middle click: {:?} opened in tab {}", shell::name(&item, windows::Win32::UI::Shell::SIGDN_NORMALDISPLAY), self.active + 2)),
            Err(e) => log::line(&format!("middle click tab failed: {e}")),
        }
        self.draw();
    }

    /// The window list follows the active tab.
    fn tell_list(&self) {
        // Results are not the folder: a program that opens it gets a window that shows it.
        if let Some(listing) = self.listing && self.tab().is_some_and(|t| !t.query.is_empty()) {
            if let Some(results) = Pidl::parse("search-ms:") {
                listing.navigate(&results);
            }
            return;
        }
        if let (Some(listing), Some(p)) = (self.listing, self.tab().and_then(|t| t.history.current())) {
            listing.navigate(p);
        }
    }

    fn switch(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.suspend_search();
        if let Some(t) = self.tab() {
            t.show(false);
        }
        self.active = i;
        if let Some(t) = self.tab() {
            t.set_rect(self.view_rect());
            t.show(true);
        }
        self.sync_edit();
        self.submit_search(true);
        self.title();
        self.tell_list();
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let active_closed = i == self.active;
        if active_closed {
            self.suspend_search();
        }
        let t = self.tabs.remove(i);
        self.icons.remove(&t.id);
        drop(t);
        if self.active >= self.tabs.len() || i < self.active {
            self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
        }
        if let Some(t) = self.tab() {
            t.set_rect(self.view_rect());
            t.show(true);
        }
        self.sync_edit();
        if active_closed {
            self.submit_search(true);
            self.tell_list();
        }
        self.title();
    }

    fn title(&self) {
        if let Some(t) = self.tab() {
            // Capture the active folder here, on its own STA. Reload needs no call into the
            // view or its namespace provider while the shell is shutting down.
            let folder = t.path.clone().or_else(|| t.history.current().map(Pidl::display)).filter(|s| !s.is_empty());
            *self.reload_folder.lock().unwrap() = folder;
            let w = shelldata::wide(&format!("{} - File Explorer", t.title));
            unsafe {
                let _ = SetWindowTextW(self.hwnd, PCWSTR(w.as_ptr()));
            }
        }
    }

    pub fn draw(&mut self) {
        if self.parked {
            return;
        }
        self.refresh_extras();
        let k = self.scale();
        let w = client(self.hwnd).right as f32 / k;
        let full_screen = self.full_screen.is_some();
        let tabs: Vec<TabView> =
            self.tabs.iter().map(|t| TabView { title: &t.title, icon: self.icons.get(&t.id) }).collect();
        let t = self.tabs.get(self.active);
        let folder_view = t.and_then(|t| t.folder_view());
        let ready = folder_view.is_some();
        let selected = folder_view.as_ref().map_or(0, |view| unsafe { view.ItemCount(SVGIO_SELECTION).unwrap_or(0) });
        let create = t.is_some_and(|t| t.path.is_some() && t.query.is_empty());
        // This window's own plan, as DWM took its backdrop and its latest frame extension.
        let (applied, plan) = style::settled(self.hwnd, Part::Files);
        let roles = render::style::roles::Roles::of(&plan);
        self.canvas.set_roles(roles);
        let width_bits = w.to_bits();
        if self.extra_spans_width != Some(width_bits) {
            self.extra_spans = chrome::extra_spans(&self.canvas, w, self.s, &self.extras);
            self.extra_spans_width = Some(width_bits);
        }
        let view = chrome::View {
            w,
            bottom: L::chrome_bottom(k),
            material: applied.material,
            base: style::plan_base(&plan),
            contrast: plan.contrast.is_some(),
            tabs,
            active: self.active,
            can_back: t.is_some_and(|t| t.history.can_back() || !t.query.is_empty()),
            can_forward: t.map(|t| t.history.can_forward()).unwrap_or(false),
            can_up: t.is_some_and(|t| t.can_up() || !t.query.is_empty()),
            crumbs: t.map(|t| t.crumbs.iter().map(|c| c.0.as_str()).collect()).unwrap_or_default(),
            address: self.address.as_ref(),
            address_scroll: self.address_scroll,
            search: &self.search,
            search_focus: self.search_focus,
            hover: self.hover,
            pressed: self.pressed,
            focus: self.focus.filter(|_| unsafe { GetFocus() } == self.hwnd),
            selection: selected > 0,
            share: self.share_available,
            paste: ready && create && clipboard::can_paste(),
            create,
            ready,
            details: self.details.is_some(),
            extras: &self.extra_spans,
            window_active: self.window_active,
            maximized: unsafe { IsZoomed(self.hwnd) }.as_bool(),
            s: self.s,
        };
        self.canvas.begin();
        // The canvas lies over the items: in full screen it stays, transparent.
        let mut spans = if full_screen { Vec::new() } else { chrome::draw(&self.canvas, &view) };
        match self.canvas.end() {
            Ok(()) => {
                self.presented.get_or_insert_with(Instant::now);
            }
            Err(e) => log::line(&format!("draw failed: {e}")),
        }
        let stops = if full_screen { Vec::new() } else { view.stops() };
        spans.extend_from_slice(&self.extra_spans);
        self.spans = spans;
        self.stops = stops;
        if let Some(pane) = self.details.as_mut() {
            let details_key = (
                t.map_or(0, |tab| tab.browser().id),
                self.selection_changes,
                t.and_then(|tab| tab.history.current().cloned()),
                selected,
                roles,
                self.laid_out,
            );
            if self.details_for.as_ref() != Some(&details_key) {
                let detail_item = match selected {
                    0 => t.and_then(|tab| tab.item.clone()),
                    1 => t.and_then(Tab::shell_view).as_ref().and_then(shell::single_selection),
                    _ => None,
                };
                match pane.draw(detail_item.as_ref(), selected, roles, self.s) {
                    Ok(()) => self.details_for = Some(details_key),
                    Err(error) => log::line(&format!("details draw failed: {error}")),
                }
            }
        }
    }

    fn layout(&mut self) {
        let r = client(self.hwnd);
        let k = self.scale();
        let now = (r.right, r.bottom, unsafe { GetDpiForWindow(self.hwnd) });
        if now == self.laid_out {
            return;
        }
        self.laid_out = now;
        self.address_scroll = None;
        self.resize_canvas(r.right, k);
        self.addresses.place(self.hwnd, k, r.right as f32 / k);
        let details = self.detail_rect();
        if let Some(pane) = self.details.as_mut() {
            if let Err(error) = pane.place(details, k) {
                log::line(&format!("details resize failed: {error}"));
            }
        }
        self.extend_frame();
        if let Some(t) = self.tab() {
            t.set_rect(self.view_rect());
        }
        self.draw();
    }

    fn resize_canvas(&mut self, width: i32, scale: f32) {
        if let Err(error) = self.canvas.resize(width as u32, (L::CHROME_H * scale).ceil() as u32, 96.0 * scale) {
            log::line(&format!("resize failed: {error}"));
        }
    }

    fn hit(&self, x_px: i32, y_px: i32) -> Hit {
        let k = self.scale();
        let rect = client(self.hwnd);
        let w = rect.right as f32 / k;
        L::hit(x_px as f32 / k, y_px as f32 / k, w, self.tabs.len(), self.active, &self.spans, self.share_available)
    }

    fn set_hover(&mut self, h: Hit) {
        if self.hover != h {
            self.hover = h;
            self.draw();
            self.tip_pointer_moved();
        }
    }

    /// Moves the keyboard to the chrome's stop after `from`. False past the last one.
    fn focus_chrome(&mut self, from: Option<Hit>, forward: bool) -> bool {
        let Some(to) = stops::next(&self.stops, from, forward) else { return false };
        self.focus_stop(to);
        true
    }

    fn focus_stop(&mut self, stop: Hit) {
        self.focus = None;
        match stop {
            Hit::Address => self.edit_address(),
            Hit::Search => self.edit_search(),
            _ => {
                self.end_edit();
                self.focus = Some(stop);
                unsafe {
                    let _ = SetFocus(Some(self.hwnd));
                }
                self.draw();
            }
        }
    }

    fn focus_view(&self) {
        if let Some(v) = self.tab().and_then(|t| t.shell_view()) {
            unsafe {
                let _ = v.UIActivate(SVUIA_ACTIVATE_FOCUS.0 as u32);
            }
        }
        let view_window = self.tab().and_then(|t| t.shell_view()).and_then(|view| unsafe { view.GetWindow().ok() });
        if let Some(t) = view_window.or_else(|| self.tab().and_then(|t| t.window())) {
            unsafe {
                if GetFocus() == self.hwnd {
                    let _ = SetFocus(Some(t));
                }
            }
        }
    }

    /// The folder on screen as the address box writes it.
    fn address_text(&self) -> String {
        self.tab()
            .and_then(|t| t.item.as_ref())
            .map(|i| shell::fs_path(i).unwrap_or_else(|| shell::name(i, SIGDN_DESKTOPABSOLUTEEDITING)))
            .unwrap_or_default()
    }

    fn edit_address(&mut self) {
        self.show_chrome();
        self.addresses.close();
        self.release_address_pointer();
        self.address_scroll = None;
        let text = self.address_text();
        let mut e = LineEdit::default();
        e.set(&text);
        self.address = Some(e);
        self.search_focus = false;
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        self.draw();
        self.toggle_history();
    }

    /// Opens the list of the addresses typed before, or closes it.
    fn toggle_history(&mut self) {
        let k = self.scale();
        self.addresses.history(self.hwnd, k, client(self.hwnd).right as f32 / k);
    }

    fn address_pointer(&mut self, x: i32, extend: bool, drag: bool) -> bool {
        let k = self.scale();
        let width = client(self.hwnd).right as f32 / k;
        let Some(edit) = self.address.as_mut() else { return false };
        let (position, scroll, keep_scrolling) =
            chrome::address_hit(&self.canvas, edit, width, self.address_scroll, x as f32 / k, drag);
        self.address_scroll = Some(scroll);
        edit.seek_utf16(position, extend);
        self.draw();
        keep_scrolling
    }

    fn move_address_pointer(&mut self, x: i32) -> bool {
        let Some(last) = self.address_pointer_x else { return false };
        self.address_pointer_x = Some(x);
        if x != last {
            self.scroll_address_drag();
        }
        true
    }

    fn scroll_address_drag(&mut self) {
        let scrolling = self.address_pointer_x.is_some_and(|x| self.address_pointer(x, true, true));
        if scrolling == self.address_scroll_timer {
            return;
        }
        if scrolling {
            // The pointer can stop moving at a monitor edge while text remains hidden.
            self.address_scroll_timer = unsafe {
                SetTimer(Some(self.hwnd), TIMER_ADDRESS_SCROLL, ADDRESS_SCROLL_INTERVAL_MS, None)
            } != 0;
        } else {
            self.stop_address_drag_timer();
        }
    }

    fn stop_address_drag_timer(&mut self) {
        if std::mem::take(&mut self.address_scroll_timer) {
            unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_ADDRESS_SCROLL); }
        }
    }

    fn cancel_address_drag(&mut self) -> bool {
        self.stop_address_drag_timer();
        self.address_pointer_x.take().is_some()
    }

    fn release_address_pointer(&mut self) {
        if self.cancel_address_drag() {
            unsafe { let _ = ReleaseCapture(); }
        }
    }

    fn edit_search(&mut self) {
        self.show_chrome();
        self.addresses.close();
        self.release_address_pointer();
        self.address = None;
        self.search_focus = true;
        self.search.select_all();
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        self.draw();
    }

    fn end_edit(&mut self) {
        self.addresses.close();
        self.release_address_pointer();
        self.address = None;
        self.search_focus = false;
        self.draw();
    }

    fn act(&mut self, h: Hit) {
        let k = self.scale();
        self.crumb_menu = None;
        match h {
            Hit::Back => self.go(Move::Back),
            Hit::Forward => self.go(Move::Forward),
            Hit::Up => {
                if !self.clear_search() {
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        t.invalidate_address();
                        t.up();
                    }
                }
            }
            Hit::Refresh => {
                if let Some(t) = self.tab() {
                    t.refresh()
                }
            }
            Hit::Crumb(i) => {
                if let Some(p) = self.tab().and_then(|tab| tab.crumbs.get(i).map(|(_, p)| p.clone())) {
                    self.browse_active(&p);
                }
            }
            Hit::CrumbChildren(_) | Hit::CrumbAncestors(_) => self.open_breadcrumb_menu(h, k),
            Hit::Address => self.edit_address(),
            Hit::Search => self.edit_search(),
            Hit::Tab(i) => self.switch(i),
            Hit::TabClose(i) => self.close_tab(i),
            Hit::NewTab => self.new_tab(),
            Hit::TabsBack => self.switch(L::tab_strip(client(self.hwnd).right as f32 / k, self.tabs.len(), self.active).visible.start.saturating_sub(1)),
            Hit::TabsForward => self.switch(L::tab_strip(client(self.hwnd).right as f32 / k, self.tabs.len(), self.active).visible.end),
            Hit::Cmd(c) => self.command(c),
            Hit::Min => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Hit::Max => unsafe {
                let zoomed = IsZoomed(self.hwnd).as_bool();
                let _ = ShowWindow(self.hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            },
            Hit::Close => unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                return;
            },
            Hit::None | Hit::Caption => {}
        }
        self.draw();
    }

    fn open_breadcrumb_menu(&mut self, hit: Hit, scale: f32) {
        let Some(span) = self.spans.iter().find(|span| span.hit == hit) else { return };
        let Some(tab) = self.tab() else { return };
        let mut at = POINT {
            x: (span.left * scale).round() as i32,
            y: ((L::BOX_TOP + L::BOX_H) * scale).round() as i32,
        };
        unsafe { let _ = ClientToScreen(self.hwnd, &mut at); }
        match hit {
            Hit::CrumbAncestors(count) => {
                let entries: Vec<_> = tab.crumbs.iter().take(count).cloned().collect();
                if let Some(folder) = breadcrumb::choose(self.hwnd, &entries, at) {
                    self.browse_active(folder);
                }
            }
            Hit::CrumbChildren(index) => {
                let Some((_, parent)) = tab.crumbs.get(index) else { return };
                let Some(source) = tab.history.current().cloned() else { return };
                let parent = parent.clone();
                let id = tab.id;
                self.crumb_request = self.crumb_request.wrapping_add(1);
                self.crumb_menu = Some((at, source));
                if self.crumb_worker.is_none() {
                    match breadcrumb::Worker::new(self.hwnd) {
                        Ok(worker) => self.crumb_worker = Some(worker),
                        Err(error) => log::line(&format!("Files breadcrumb worker failed: {error}")),
                    }
                }
                if let Some(worker) = &self.crumb_worker {
                    worker.submit(id, self.crumb_request, parent);
                }
            }
            _ => {}
        }
    }

    fn breadcrumb_results(&mut self) {
        if let Some(reply) = self.crumb_worker.as_ref().and_then(breadcrumb::Worker::take)
            && reply.generation == self.crumb_request
            && let Some((at, source)) = self.crumb_menu.take()
            && self.tab().is_some_and(|t| t.id == reply.tab && t.history.current() == Some(&source))
            && let Some(folder) = breadcrumb::choose(self.hwnd, &reply.entries, at)
        {
            self.browse_active(folder);
        }
    }

    fn go(&mut self, m: Move) {
        if m == Move::Back && self.clear_search() {
            return;
        }
        if m == Move::Forward && self.tab().is_some_and(|tab| tab.history.can_forward()) {
            self.clear_search();
        }
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.invalidate_address();
            t.go(m);
        }
    }

    fn new_tab(&mut self) {
        let folder = shell::new_tab_folder();
        if folder.may_block() {
            resolve_new_tab(self.hwnd, folder, Arc::clone(&self.new_tabs));
        } else if let Some(start) = shell::open_start_folder(folder) {
            self.open_new_tab(&start);
        }
    }

    /// Opens the new tabs the resolver queued.
    fn new_tab_results(&mut self) {
        while let Some(start) = self.new_tabs.take() {
            if let Some(start) = start {
                self.open_new_tab(&start);
            }
        }
    }

    fn open_new_tab(&mut self, start: &Pidl) {
        if let Err(e) = self.add_tab(start) {
            log::line(&format!("new tab failed: {e}"));
        }
        self.sync_edit();
    }

    fn command(&mut self, c: Cmd) {
        let Some(t) = self.tab() else { return };
        let fv = t.folder_view();
        let sv = t.shell_view();
        let r = match c {
            Cmd::Cut | Cmd::Copy | Cmd::Delete => {
                let Some(view) = &sv else { return };
                let Ok(items) = shell::selection(view) else { return };
                if !items.is_empty() {
                    if c == Cmd::Delete {
                        self.submit_operation(t.id, operations::Action::Delete { items, results: t.index_results_id() });
                    } else if let Some(commands) = NEW_WINDOW.with(Cell::get) {
                        clipboard::publish(commands, items, c == Cmd::Cut);
                    }
                }
                return;
            }
            Cmd::Rename => {
                let Some(v) = fv.as_ref().filter(|v| shell::has_selection(v)) else { return };
                unsafe { v.DoRename() }
            }
            Cmd::Share => {
                let Some(view) = &sv else { return };
                if !self.share_available || !fv.as_ref().is_some_and(shell::has_selection) {
                    return;
                }
                self.sharing = None;
                share::open(self.hwnd, view).map(|registration| self.sharing = Some(registration))
            }
            Cmd::Paste => {
                let folder = sv.as_ref().and_then(shell::view_folder);
                if let (Some(folder), Some(commands)) = (folder, NEW_WINDOW.with(Cell::get)) {
                    let id = t.id;
                    if let Some(worker) = self.operation_worker() {
                        worker.paste_destination(id, operations::PasteTarget::Folder(folder), commands).submit();
                    }
                }
                return;
            }
            // Their menus open once the frame is free.
            Cmd::New | Cmd::Sort | Cmd::View | Cmd::More | Cmd::Extra(_) => {
                self.asked = Some(c);
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), MSG_COMMAND_MENU, WPARAM(0), LPARAM(0));
                }
                return;
            }
            Cmd::Details => self.choose_details(),
        };
        log::line(&format!("command {c:?}: {r:?}"));
    }

    /// The tab, where files can be made: not among search results, nor off the disk.
    fn tab_to_fill(&self) -> Option<&Tab> {
        self.tab().filter(|tab| tab.path.is_some() && tab.query.is_empty())
    }

    fn new_folder(&mut self, at: POINT) {
        let Some(tab) = self.tab_to_fill() else { return };
        if tab.shell_view().is_some_and(|view| menu::new_item(&view, at, self.s.new, self.s.folder)) {
            return;
        }
        if let Some(folder) = tab.history.current().cloned() {
            self.submit_operation(tab.id, operations::Action::NewFolder(folder, self.s.new_folder));
        }
    }

    fn accelerator(&mut self, msg: &MSG) -> Accelerator {
        self.hide_tip();
        let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
        let ctrl = key_down(VK_CONTROL);
        let alt = key_down(VK_MENU);
        let shift = key_down(VK_SHIFT);
        let in_frame = msg.hwnd == self.hwnd;
        let in_edit = if in_frame { self.address.is_some() || self.search_focus } else { class_of(msg.hwnd) == "Edit" };
        let items = self.tab().filter(|_| !in_frame && !in_edit).and_then(|t| t.focused_items(msg.hwnd));
        if vk == VK_N && crate::file_commands::new_folder_shortcut(in_edit && !in_frame, ctrl, shift, alt) {
            if in_edit {
                self.end_edit();
            }
            let mut at = POINT { x: 0, y: self.chrome_px() };
            unsafe { let _ = ClientToScreen(self.hwnd, &mut at); }
            self.new_folder(at);
            return Accelerator::Handled;
        }
        if vk == VK_F4 && !alt {
            if self.address.is_none() {
                self.edit_address();
            } else {
                self.toggle_history();
            }
            return Accelerator::Handled;
        }
        if (vk == VK_TAB || vk == VK_F6) && !ctrl && !alt && self.full_screen.is_none() && (in_frame || !in_edit) {
            let browser = self.tab().and_then(|t| t.browser().eb.cast::<IInputObject>().ok());
            let Some(browser) = browser else { return Accelerator::Ignored };
            if !in_frame {
                return Accelerator::Panes(browser, !shift);
            }
            let from = if self.address.is_some() { Some(Hit::Address) } else if self.search_focus { Some(Hit::Search) } else { self.focus };
            // F6 goes from one part of the window to the next, Tab from one control to the next.
            if vk == VK_TAB && self.focus_chrome(from, !shift) {
                return Accelerator::Handled;
            }
            self.focus = None;
            self.end_edit();
            return Accelerator::Leave(browser);
        }
        if let Some(focus) = self.focus.filter(|_| in_frame && !in_edit) {
            match vk {
                VK_RETURN | VK_SPACE if !ctrl && !alt => {
                    self.act(focus);
                    return Accelerator::Handled;
                }
                VK_LEFT | VK_RIGHT if !ctrl && !alt => {
                    if let Some(to) = stops::beside(&self.stops, focus, vk == VK_RIGHT) {
                        self.focus_stop(to);
                    }
                    return Accelerator::Handled;
                }
                VK_ESCAPE => {
                    self.focus = None;
                    self.focus_view();
                    self.draw();
                    return Accelerator::Handled;
                }
                _ => {}
            }
        }
        let ours = match vk {
            VK_ESCAPE if !in_edit && self.clear_search() => {
                self.draw();
                return Accelerator::Handled;
            }
            VK_LEFT if alt => Some(Hit::Back),
            VK_RIGHT if alt => Some(Hit::Forward),
            VK_UP if alt => Some(Hit::Up),
            VK_BACK if !ctrl && !alt && crate::edit::backspace_navigates(in_edit, items.is_some()) => Some(Hit::Back),
            VK_F5 => Some(Hit::Refresh),
            VK_F4 if alt => Some(Hit::Close),
            VK_L if ctrl => Some(Hit::Address),
            VK_D if alt => Some(Hit::Address),
            VK_W if ctrl => Some(Hit::TabClose(self.active)),
            _ => None,
        };
        if let Some(h) = ours {
            self.act(h);
            return Accelerator::Handled;
        }
        if let Some(chord) = shortcut(vk.0, ctrl, shift, alt) {
            return self.shortcut(chord);
        }
        if vk == VK_TAB && ctrl {
            let n = self.tabs.len();
            if n > 1 {
                let next = if key_down(VK_SHIFT) { (self.active + n - 1) % n } else { (self.active + 1) % n };
                self.switch(next);
                self.draw();
            }
            return Accelerator::Handled;
        }
        let Some(view) = items else { return Accelerator::Ignored };
        if !alt && !key_down(VK_SHIFT) {
            let command = match (ctrl, vk) {
                (true, VK_X) => Some(Cmd::Cut),
                (true, VK_C) => Some(Cmd::Copy),
                (true, VK_V) => Some(Cmd::Paste),
                // A synthetic results folder needs the completion to remove the deleted row.
                (false, VK_DELETE) if self.tab().and_then(Tab::index_results_id).is_some() => Some(Cmd::Delete),
                _ => None,
            };
            if let Some(command) = command {
                self.act(Hit::Cmd(command));
                return Accelerator::Handled;
            }
        }
        Accelerator::Shell(view)
    }

    fn shortcut(&mut self, chord: Shortcut) -> Accelerator {
        let pane = match chord {
            Shortcut::Search => return self.press(Hit::Search),
            Shortcut::NewTab => return self.press(Hit::NewTab),
            Shortcut::Tab(index) => return self.press(Hit::Tab(index)),
            Shortcut::LastTab => return self.press(Hit::Tab(self.tabs.len().saturating_sub(1))),
            Shortcut::SystemMenu => return Accelerator::SystemMenu,
            Shortcut::NewWindow => {
                self.new_window();
                return Accelerator::Handled;
            }
            Shortcut::FullScreen => {
                self.toggle_full_screen();
                return Accelerator::Handled;
            }
            Shortcut::RevealInTree => {
                self.reveal_tries = 0;
                self.reveal_in_tree();
                return Accelerator::Handled;
            }
            Shortcut::PreviewPane => self.choose_preview(),
            Shortcut::DetailsPane => self.choose_details(),
        };
        log::line(&format!("{chord:?}: {pane:?}"));
        self.draw();
        Accelerator::Handled
    }

    fn press(&mut self, hit: Hit) -> Accelerator {
        self.act(hit);
        Accelerator::Handled
    }

    /// Another window on the current folder, a step below and to the right of this one.
    fn new_window(&self) {
        let Some(place) = self.tab().and_then(|t| t.history.current().cloned()) else { return };
        let mut now = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let step = (NEW_WINDOW_OFFSET * self.scale()).round() as i32;
        let mut at = RECT::default();
        let placed = unsafe { GetWindowPlacement(self.hwnd, &mut now).is_ok() && GetWindowRect(self.hwnd, &mut at).is_ok() };
        // A maximized or full screen window gives no corner to step from.
        let beside = placed && now.showCmd == SW_SHOWNORMAL.0 as u32 && self.full_screen.is_none();
        super::views::open_folder(place, beside.then_some((at.left + step, at.top + step)));
    }

    /// A Ctrl+wheel movement at screen point `at`. False leaves it to the window under it.
    fn zoom(&mut self, at: POINT, delta: i32) -> bool {
        let under = unsafe { WindowFromPoint(at) };
        let Some(tab) = self.tab().filter(|t| t.focused_items(under).is_some()) else { return false };
        let Some(view) = tab.folder_view() else { return false };
        let notches = crate::zoom::notches(&mut self.wheel_rest, delta);
        let (mut mode, mut size) = (FVM_AUTO, 0);
        if unsafe { view.GetViewModeAndIconSize(&mut mode, &mut size) }.is_err() {
            return false;
        }
        let now = crate::view_mode::Mode { view: mode.0, icon_size: size };
        let next = (0..notches.abs()).fold(now, |mode, _| crate::zoom::step(mode, notches > 0));
        if next != now {
            let set = unsafe { view.SetViewModeAndIconSize(FOLDERVIEWMODE(next.view), next.icon_size) };
            log::line(&format!("wheel zoom {now:?} -> {next:?}: {set:?}"));
        }
        true
    }

    /// Keys while the address or search box has the focus.
    fn edit_key(&mut self, vk: VIRTUAL_KEY) -> bool {
        self.edit_chord(vk, key_down(VK_CONTROL), key_down(VK_SHIFT))
    }

    fn edit_chord(&mut self, vk: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        let searching = self.search_focus;
        let Some(e) = (if searching { Some(&mut self.search) } else { self.address.as_mut() }) else { return false };
        match vk {
            VK_UP | VK_DOWN if !searching => return self.addresses.step(vk == VK_DOWN),
            VK_LEFT => e.left_with_selection(shift),
            VK_RIGHT => e.right_with_selection(shift),
            VK_HOME => e.edge(false, shift),
            VK_END => e.edge(true, shift),
            VK_DELETE => e.delete(),
            VK_A if ctrl => e.select_all(),
            VK_C | VK_X if ctrl => {
                let text = e.selected_text();
                if !text.is_empty() && menus::copy_text(self.hwnd, &text) && vk == VK_X {
                    e.delete();
                }
            }
            VK_V if ctrl => {
                if let Some(s) = menus::clipboard_text(self.hwnd) {
                    e.insert(&s);
                }
            }
            VK_ESCAPE => {
                if !searching && self.addresses.close_suggestions() {
                    return true;
                }
                if searching {
                    self.clear_search();
                }
                self.end_edit();
                self.focus_view();
                return true;
            }
            VK_RETURN => {
                if searching {
                    self.end_edit();
                    self.submit_search(true);
                    self.focus_view();
                } else {
                    let text = self.addresses.selected().map(str::to_owned).unwrap_or_else(|| e.text());
                    self.navigate_address(&text);
                }
                return true;
            }
            _ => return false,
        }
        if searching {
            self.search_changed();
        } else {
            if vk != VK_C {
                self.address_scroll = None;
            }
            if vk == VK_DELETE || (ctrl && (vk == VK_V || vk == VK_X)) {
                self.address_changed();
            }
        }
        self.draw();
        true
    }

    fn address_changed(&mut self) {
        self.address_scroll = None;
        if let Some(edit) = &self.address {
            self.addresses.changed(self.hwnd, edit.text());
        }
    }

    fn navigate_address(&mut self, text: &str) {
        self.end_edit();
        self.go_to(text);
        self.focus_view();
    }

    fn go_to(&mut self, text: &str) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let request = tab.invalidate_address();
        let id = tab.id;
        let folder = tab.path.clone();
        self.submit_operation(id, operations::Action::Address { text: text.trim().to_owned(), folder, request });
    }

    fn submit_operation(&mut self, tab: usize, action: operations::Action) {
        if let Some(worker) = self.operation_worker() {
            worker.submit(tab, action);
        }
    }

    fn operation_worker(&mut self) -> Option<&operations::Worker> {
        if self.operations.is_none() {
            match operations::Worker::new(self.hwnd) {
                Ok(worker) => self.operations = Some(worker),
                Err(error) => log::line(&format!("Files operation worker failed: {error}")),
            }
        }
        self.operations.as_ref()
    }

    fn operation_results(&mut self, worker_id: usize) {
        self.drain_navigation();
        let Some(worker) = self.operations.as_ref().filter(|worker| worker.id == worker_id) else { return };
        for response in worker.take() {
            match response {
                operations::Response::Address { tab, request, text, destination } => {
                    if let Some(index) = self.tabs.iter().position(|t| t.id == tab && t.address_generation == request) {
                        match destination {
                            Ok(folder) => self.browse_tab_at(index, &folder, Some(TypedAddress { request, text })),
                            Err(_) => unsafe { let _ = MessageBeep(MB_ICONWARNING); },
                        }
                    }
                }
                operations::Response::Refresh { tab, folder } => {
                    if let Some(t) = self.tabs.iter().find(|t| t.id == tab && t.query.is_empty() && t.history.current() == Some(&folder)) {
                        t.refresh();
                    }
                }
                operations::Response::Deleted { tab, results, items } => {
                    if let Some(t) = self.tabs.iter().find(|t| t.id == tab) {
                        t.remove_index_results(results, &items);
                    }
                }
                operations::Response::ClipboardTimedOut => self.show_clipboard_notice(),
            }
        }
    }

    fn show_clipboard_notice(&mut self) {
        let hwnd = self.hwnd;
        if self.clipboard_notice.is_none() {
            self.clipboard_notice = menu::TrackingTip::new(hwnd);
        }
        let k = self.scale();
        let Some(tip) = self.clipboard_notice.as_mut() else { return };
        let mut position = POINT { x: client(hwnd).right / 2, y: (L::CHROME_H * k) as i32 };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut position);
            if SetTimer(Some(hwnd), TIMER_CLIPBOARD_NOTICE, 5000, None) != 0 {
                tip.show(self.s.clipboard_timeout, position.x, position.y);
            }
        }
    }

    fn browse_active(&mut self, folder: &Pidl) {
        self.browse_tab(0, folder);
    }

    fn browse_tab(&mut self, id: usize, folder: &Pidl) {
        let index = if id == 0 { Some(self.active) } else { self.tabs.iter().position(|t| t.id == id) };
        let Some(index) = index else { return };
        self.browse_tab_at(index, folder, None);
    }

    fn browse_tab_at(&mut self, index: usize, folder: &Pidl, typed: Option<TypedAddress>) {
        if index == self.active {
            self.clear_search();
        }
        let tab = &mut self.tabs[index];
        if typed.is_none() {
            tab.invalidate_address();
        }
        if index != self.active {
            tab.clear_search(false);
        }
        let _ = tab.browse_with_address(folder, typed);
    }

    fn sync_edit(&mut self) {
        self.release_address_pointer();
        self.address = None;
        self.addresses.close();
        let query = self.tab().map(|t| t.query.clone()).unwrap_or_default();
        self.search.set(&query);
        self.search.end();
        self.search_focus = false;
    }

    fn cancel_search_work(&mut self) {
        if let Some(worker) = &self.search_worker {
            worker.cancel();
        }
    }

    fn suspend_search(&mut self) {
        self.cancel_search_work();
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.invalidate_search(true);
        }
    }

    fn clear_search(&mut self) -> bool {
        if self.tab().is_none_or(|tab| tab.query.is_empty()) {
            return false;
        }
        self.cancel_search_work();
        self.tabs[self.active].clear_search(true);
        self.search = LineEdit::default();
        self.tell_list();
        true
    }

    fn search_changed(&mut self) {
        let query = self.search.text();
        if query.trim().is_empty() {
            self.clear_search();
            return;
        }
        if self.tab().is_none_or(|tab| tab.query == query) {
            return;
        }
        self.cancel_search_work();
        let tab = &mut self.tabs[self.active];
        let first = tab.query.is_empty();
        tab.query = query;
        // Results of Windows Search come late: the rows of the old text must not wait for them.
        if tab.index_results_id().is_none() {
            tab.dismiss_results(true);
        }
        tab.begin_search();
        if first {
            self.tell_list();
        }
        self.submit_search(false);
    }

    fn submit_search(&mut self, immediate: bool) {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| !tab.query.is_empty()) else { return };
        let Some(folder) = tab.history.current().cloned() else { return };
        tab.bump_search_generation();
        tab.begin_search();
        let request = search::Request {
            tab: tab.id,
            generation: tab.generation,
            folder,
            path: tab.path.clone(),
            query: tab.query.trim().to_owned(),
            immediate,
        };
        if self.search_worker.is_none() {
            match search::Worker::new(self.hwnd) {
                Ok(worker) => self.search_worker = Some(worker),
                Err(e) => log::line(&format!("search worker failed: {e}")),
            }
        }
        if let Some(worker) = &self.search_worker {
            worker.submit(request);
        }
    }

    fn search_results(&mut self) {
        if let Some(response) = self.search_worker.as_ref().and_then(search::Worker::take) {
            self.apply_search(response);
        }
    }

    fn apply_search(&mut self, response: search::Response) {
        let Some(t) = self.tabs.get_mut(self.active).filter(|t| t.id == response.tab && t.generation == response.generation) else {
            return;
        };
        let result = response.results.and_then(|hits| {
            let indexed = matches!(hits, search::Results::Indexed { .. });
            let first = !matches!(hits, search::Results::Indexed { first: false, .. });
            let browser = t.search_browser(indexed)?;
            search::present(browser, hits)?;
            Ok(first)
        });
        match result {
            Ok(false) => return,
            Ok(true) => {
                t.show_results(true);
                log::line(&format!("tab {}: search presented", t.id));
                // Enter came before the results: the keyboard waits in the folder they now cover.
                if t.folder_has_focus() {
                    self.focus_view();
                }
            }
            Err(e) => {
                log::line(&format!("tab {}: search in {:?} failed: {e}", t.id, t.path));
                t.dismiss_results(true);
                self.cancel_search_work();
            }
        }
        if self.search_focus {
            unsafe { let _ = SetFocus(Some(self.hwnd)); }
        }
        self.draw();
    }

    fn navigated(&mut self, id: usize, p: Pidl) {
        let active_id = self.tab().map(|t| t.id);
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        let place = p.clone();
        t.navigated(p);
        log::line(&format!("tab {id}: displaying {:?}", t.path.as_deref().unwrap_or(&t.title)));
        let title = t.title.clone();
        let cached = self.icon_cache.get(&place).cloned();
        // The icon of a virtual folder can change by itself: the Recycle Bin, full then empty.
        let ask = cached.is_none() || t.path.is_none();
        match cached {
            Some(cached) => self.icons.insert(id, cached),
            None => self.icons.remove(&id),
        };
        if ask {
            if self.icon_worker.is_none() {
                match icons::Worker::new(self.hwnd) {
                    Ok(worker) => self.icon_worker = Some(worker),
                    Err(error) => log::line(&format!("icon worker failed: {error}")),
                }
            }
            if let Some(worker) = &self.icon_worker {
                worker.request(id, place);
            }
        }
        if let Some(t0) = self.opened.take() {
            log::line(&format!(
                "view ready on {title:?}: {:.1} ms after the open",
                t0.elapsed().as_secs_f64() * 1000.0
            ));
        }
        if active_id == Some(id) {
            self.title();
            self.tell_list();
            self.select_pending();
        }
        self.draw();
    }

    fn icon_results(&mut self) {
        let Some(ready) = self.icon_worker.as_ref().map(icons::Worker::take_all) else { return };
        let mut changed = false;
        for icons::Ready { tab, place, image: (w, h, px) } in ready {
            let Ok(bitmap) = self.canvas.bitmap(w, h, &px) else { continue };
            self.icon_cache.insert(place.clone(), bitmap.clone());
            if self.tabs.iter().any(|t| t.id == tab && t.history.current() == Some(&place)) {
                self.icons.insert(tab, bitmap);
                changed = true;
            }
        }
        if changed {
            self.draw();
        }
    }

    fn drain_navigation(&mut self) {
        loop {
            let event = NAVIGATION.with(|pending| {
                let mut pending = pending.borrow_mut();
                let index = pending.iter().position(|(window, _, _)| *window == self.hwnd)?;
                Some(pending.remove(index))
            });
            let Some((_, browser, event)) = event else { break };
            self.navigation_event(browser, event);
        }
    }

    fn navigation_event(&mut self, browser: usize, event: tab::Navigation) {
        let Some(index) = self.tabs.iter().position(|t| t.folder_browser(browser)) else { return };
        let id = self.tabs[index].id;
        match event {
            tab::Navigation::Complete(place, typed) => {
                if let Some(text) = typed.and_then(|typed| typed.accepted(self.tabs[index].address_generation)) {
                    self.submit_operation(id, operations::Action::RecordAddress(text));
                }
                let changed = self.tabs[index].history.current().is_some_and(|old| !old.equivalent(&place));
                if changed {
                    self.tabs[index].invalidate_address();
                    if index == self.active {
                        self.clear_search();
                    } else {
                        self.tabs[index].clear_search(false);
                    }
                }
                self.navigated(id, place);
            }
            tab::Navigation::Failed(target) => {
                if self.parked && index == self.active && !self.view_ready() {
                    self.initial_navigation_failed = true;
                }
                log::line(&format!("tab {id}: navigation failed for {:?} (ExplorerBrowser event)", target.map(|p| p.display())));
            }
        }
    }

    /// Selects the item a caller asked for when the active tab shows its folder.
    fn select_pending(&mut self) {
        let Some(item) = self.select.take() else { return };
        let Some(t) = self.tab() else { return };
        let same = match (item.parent(), t.history.current()) {
            (Some(a), Some(b)) => unsafe { windows::Win32::UI::Shell::ILIsEqual(a.as_ptr(), b.as_ptr()) }.as_bool(),
            _ => false,
        };
        if !same {
            self.select = Some(item);
            return;
        }
        let Some(v) = t.shell_view() else { return };
        let flags = (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32;
        let r = unsafe { v.SelectItem(item.last(), flags) };
        log::line(&format!("select {:?}: {r:?}", item.display()));
    }

    /// Ends a tab drag that left the strip: the tab closes here and its folder is returned for a
    /// window of its own.
    fn tear_off(&mut self) -> Option<Pidl> {
        let i = self.tear.take()?;
        self.pressed = Hit::None;
        let place = self.tabs.get(i).and_then(|t| t.history.current().cloned())?;
        self.close_tab(i);
        self.draw();
        log::line(&format!("tab {i} torn off into a new window"));
        Some(place)
    }

    fn view_created(&mut self, id: usize) {
        let Some((tab, browser)) = self.tabs.iter().find_map(|tab| Some((tab, tab.source(id)?))) else { return };
        if let Some(root) = browser.window() {
            shell::dark_children(root);
            if self.parked && tab.id == self.tabs[self.active].id {
                self.initial_view_themed = true;
            }
        }
        if let Some(view) = browser.shell_view() {
            menu::hook_for_owner(&view, owner_route);
            if tab.folder_browser(id) {
                tab::watch_folder_layout(&view, id);
                if let Ok(tree) = tab.tree() {
                    tree::watch(&tree);
                }
            }
        }
        self.draw();
    }
}

fn point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32)
}

fn track(hwnd: HWND, nonclient: bool) {
    let mut t = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: if nonclient { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE },
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe {
        let _ = TrackMouseEvent(&mut t);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(action) = input::browser_history(msg, wp, lp) {
        post_history(hwnd, action);
        return LRESULT(1);
    }
    unsafe {
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 => {
                // Keep Windows' left, right and bottom frame (the resize borders), drop its caption.
                let params = lp.0 as *mut NCCALCSIZE_PARAMS;
                let top = (*params).rgrc[0].top;
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                (*params).rgrc[0].top = top;
                if IsZoomed(hwnd).as_bool() {
                    let dpi = GetDpiForWindow(hwnd);
                    (*params).rgrc[0].top +=
                        GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                }
                r
            }
            WM_NCHITTEST => {
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                if r.0 != HTCLIENT as isize {
                    return r;
                }
                let (sx, sy) = point(lp);
                let mut p = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut p);
                let k = scale(hwnd);
                if p.y < (5.0 * k) as i32 && !IsZoomed(hwnd).as_bool() {
                    return LRESULT(HTTOP as isize);
                }
                let h = with(hwnd, |f| f.hit(p.x, p.y)).unwrap_or(Hit::None);
                LRESULT(match h {
                    Hit::Caption => HTCAPTION,
                    Hit::Min => HTMINBUTTON,
                    Hit::Max => HTMAXBUTTON,
                    Hit::Close => HTCLOSE,
                    _ => HTCLIENT,
                } as isize)
            }
            WM_NCMOUSEMOVE => {
                let h = match wp.0 as u32 {
                    HTMINBUTTON => Hit::Min,
                    HTMAXBUTTON => Hit::Max,
                    HTCLOSE => Hit::Close,
                    _ => Hit::None,
                };
                with(hwnd, |f| {
                    if !f.tracking {
                        track(hwnd, true);
                        f.tracking = true;
                    }
                    f.set_hover(h)
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCLBUTTONDOWN if matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) => {
                let h = match wp.0 as u32 {
                    HTMINBUTTON => Hit::Min,
                    HTMAXBUTTON => Hit::Max,
                    _ => Hit::Close,
                };
                with(hwnd, |f| {
                    f.pressed = h;
                    f.draw()
                });
                LRESULT(0)
            }
            WM_NCLBUTTONUP if matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) => {
                let h = match wp.0 as u32 {
                    HTMINBUTTON => Hit::Min,
                    HTMAXBUTTON => Hit::Max,
                    _ => Hit::Close,
                };
                with(hwnd, |f| {
                    let was = std::mem::replace(&mut f.pressed, Hit::None);
                    if was == h {
                        f.act(h);
                    } else {
                        f.draw();
                    }
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lp);
                with(hwnd, |f| {
                    if f.move_address_pointer(x) {
                        return;
                    }
                    if !f.tracking {
                        track(hwnd, false);
                        f.tracking = true;
                    }
                    if let Hit::Tab(i) = f.pressed {
                        let k = f.scale();
                        let off = y < (-24.0 * k) as i32 || y > ((L::TABSTRIP_H + 24.0) * k) as i32;
                        if off && f.tabs.len() > 1 && f.tear.is_none() {
                            f.tear = Some(i);
                            let _ = SetCursor(LoadCursorW(None, IDC_SIZEALL).ok());
                        }
                    }
                    let h = f.hit(x, y);
                    f.set_hover(h)
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                with(hwnd, |f| {
                    f.tracking = false;
                    if f.pressed == Hit::None {
                        f.set_hover(Hit::None);
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = point(lp);
                with(hwnd, |f| {
                    let h = f.hit(x, y);
                    f.hide_tip();
                    f.crumb_menu = None;
                    f.focus = None;
                    if h == Hit::Address && f.address.is_some() {
                        f.address_pointer_x = Some(x);
                        f.address_pointer(x, key_down(VK_SHIFT), false);
                        let _ = SetCapture(hwnd);
                        return;
                    }
                    if matches!(h, Hit::Address | Hit::Search) {
                        f.act(h);
                        return;
                    }
                    if f.address.is_some() || f.search_focus {
                        f.end_edit();
                    }
                    f.pressed = h;
                    let _ = SetCapture(hwnd);
                    f.draw();
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = point(lp);
                if with(hwnd, |f| {
                    f.move_address_pointer(x);
                    f.cancel_address_drag()
                }).unwrap_or(false) {
                    let _ = ReleaseCapture();
                    return LRESULT(0);
                }
                let _ = ReleaseCapture();
                if let Some(Some(place)) = with(hwnd, |f| f.tear_off()) {
                    let mut at = POINT::default();
                    let _ = GetCursorPos(&mut at);
                    let k = scale(hwnd);
                    crate::win::views::open_folder(place, Some((at.x - (120.0 * k) as i32, at.y - (20.0 * k) as i32)));
                    return LRESULT(0);
                }
                with(hwnd, |f| {
                    let was = std::mem::replace(&mut f.pressed, Hit::None);
                    let h = f.hit(x, y);
                    if was == h && h != Hit::None {
                        f.act(h);
                    } else {
                        f.draw();
                    }
                });
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                with(hwnd, Frame::cancel_address_drag);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MBUTTONUP => {
                let (x, y) = point(lp);
                with(hwnd, |f| {
                    if let Hit::Tab(i) = f.hit(x, y) {
                        f.close_tab(i);
                        f.draw();
                    }
                });
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = point(lp);
                with(hwnd, Frame::hide_tip);
                context_menus::show(hwnd, x, y);
                LRESULT(0)
            }
            // The default handling of the button down waits for the up and eats it.
            WM_NCRBUTTONDOWN if wp.0 as u32 == HTCAPTION => LRESULT(0),
            WM_NCRBUTTONUP if wp.0 as u32 == HTCAPTION => {
                let (x, y) = point(lp);
                context_menus::system(hwnd, POINT { x, y });
                LRESULT(0)
            }
            MSG_SYSTEM_MENU => {
                let (x, y) = point(lp);
                context_menus::system(hwnd, POINT { x, y });
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let used = with(hwnd, |f| f.edit_key(VIRTUAL_KEY(wp.0 as u16))).unwrap_or(false);
                if used { LRESULT(0) } else { DefWindowProcW(hwnd, msg, wp, lp) }
            }
            WM_CHAR => {
                let c = wp.0 as u32;
                with(hwnd, |f| {
                    let searching = f.search_focus;
                    let e = if searching { Some(&mut f.search) } else { f.address.as_mut() };
                    let Some(e) = e else { return };
                    if c == 8 {
                        e.backspace();
                    } else if let Some(ch) = char::from_u32(c).filter(|ch| !ch.is_control()) {
                        e.insert(&ch.to_string());
                    } else {
                        return;
                    }
                    if searching {
                        f.search_changed();
                    } else {
                        f.address_changed();
                    }
                    f.draw();
                });
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                with(hwnd, |f| {
                    let stop = f.focus.take().is_some();
                    // Its own menu only borrows the focus of a text box.
                    if f.text_menu {
                        return;
                    }
                    if stop || f.address.is_some() || f.search_focus {
                        f.end_edit();
                    }
                });
                LRESULT(0)
            }
            WM_SETFOCUS => {
                with(hwnd, |f| {
                    if f.address.is_none() && !f.search_focus && f.focus.is_none() {
                        f.focus_view();
                    }
                });
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if !IsWindowVisible(hwnd).as_bool() {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let active = (wp.0 & 0xffff) != 0;
                let listing = with(hwnd, |f| {
                    let changed = f.window_active != active;
                    f.window_active = active;
                    f.hide_tip();
                    if changed {
                        f.draw();
                    }
                    f.listing
                });
                if let Some(Some(listing)) = listing {
                    listing.activated(active);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            // A minimized window has no client area: panes laid out in it come back white until they
            // paint again.
            WM_SIZE if wp.0 == SIZE_MINIMIZED as usize => {
                if let Some(slot) = find(hwnd) {
                    slot.minimized.set(true);
                }
                LRESULT(0)
            }
            WM_SIZE => {
                if !relayout(hwnd) {
                    let _ = PostMessageW(Some(hwnd), MSG_RELAYOUT, WPARAM(0), LPARAM(0));
                }
                LRESULT(0)
            }
            WM_MOVE => {
                with(hwnd, |f| {
                    let k = f.scale();
                    f.addresses.place(hwnd, k, client(hwnd).right as f32 / k);
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            address::MSG_COMPLETE => {
                with(hwnd, |f| {
                    let k = f.scale();
                    f.addresses.complete(hwnd, k, client(hwnd).right as f32 / k);
                });
                LRESULT(0)
            }
            WM_DRAWITEM => {
                address::draw_row(&*(lp.0 as *const _));
                LRESULT(1)
            }
            address::MSG_PICK => {
                with(hwnd, |f| {
                    if let Some(path) = f.addresses.pick(wp.0, lp.0 as usize).map(str::to_owned) {
                        f.navigate_address(&path);
                    }
                });
                LRESULT(0)
            }
            MSG_RELAYOUT => {
                relayout(hwnd);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(lp.0 as *mut MINMAXINFO);
                let k = scale(hwnd);
                mm.ptMinTrackSize = POINT { x: (520.0 * k) as i32, y: (320.0 * k) as i32 };
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                // Black is transparent in the extended frame: Mica shows under the chrome.
                let r = client(hwnd);
                FillRect(HDC(wp.0 as _), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                LRESULT(1)
            }
            WM_PAINT => {
                let mut ps = Default::default();
                BeginPaint(hwnd, &mut ps);
                with(hwnd, |f| f.draw());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            tab::MSG_NAVIGATION => {
                if let Some(slot) = find(hwnd) && slot.with(hwnd, Frame::drain_navigation).is_none() {
                    slot.navigation_wake.set(true);
                }
                LRESULT(0)
            }
            tab::MSG_VIEW => {
                with(hwnd, |f| f.view_created(wp.0));
                LRESULT(0)
            }
            tab::MSG_FOLDER_LAYOUT => {
                with(hwnd, |f| {
                    if let Some(tab) = f.tab().filter(|tab| tab.folder_browser(wp.0)) {
                        tab.layout_results();
                    }
                });
                LRESULT(0)
            }
            tab::MSG_SELECTION => {
                if let Some(slot) = find(hwnd) {
                    slot.selection_wake.set(false);
                    if slot.with(hwnd, |f| {
                        f.selection_changes += 1;
                        f.draw();
                    }).is_none() {
                        slot.selection_deferred.set(true);
                    }
                }
                LRESULT(0)
            }
            MSG_COMMAND_MENU => {
                if let Some(Some(command)) = with(hwnd, |f| f.asked.take()) {
                    command_menus::show(hwnd, command);
                }
                LRESULT(0)
            }
            // The folder options changed: the views are not told by themselves.
            WM_SETTINGCHANGE if folder_options::is_change(lp) => {
                let views = with(hwnd, |f| f.tabs.iter().filter_map(Tab::shell_view).collect::<Vec<_>>()).unwrap_or_default();
                for view in views {
                    if let Ok(window) = view.GetWindow() {
                        SendMessageW(window, WM_SETTINGCHANGE, Some(wp), Some(lp));
                    }
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_SETTINGCHANGE if render::lang::is_change(lp) => {
                speak(hwnd);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CLIPBOARDUPDATE => {
                with(hwnd, |f| f.draw());
                LRESULT(0)
            }
            search::MSG_RESULTS => {
                if let Some(slot) = find(hwnd) && slot.with(hwnd, Frame::search_results).is_none() {
                    // A popup or COM call can dispatch this while the outer handler holds the
                    // frame. The worker waits for its single pending response to be consumed.
                    slot.search_wake.set(true);
                    log::line("search wake deferred while the frame is busy");
                }
                LRESULT(0)
            }
            operations::MSG_OPERATION => {
                if let Some(slot) = find(hwnd) && slot.with(hwnd, |f| f.operation_results(wp.0)).is_none() {
                    slot.operation_wake.set(Some(wp.0));
                }
                LRESULT(0)
            }
            breadcrumb::MSG_CHILDREN => {
                if let Some(slot) = find(hwnd) && slot.with(hwnd, Frame::breadcrumb_results).is_none() {
                    slot.crumb_wake.set(true);
                }
                LRESULT(0)
            }
            icons::MSG_ICON => {
                if let Some(slot) = find(hwnd) && slot.with(hwnd, Frame::icon_results).is_none() {
                    slot.icon_wake.set(true);
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_REVEAL => {
                with(hwnd, Frame::reveal_in_tree);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_TIP => {
                with(hwnd, Frame::show_tip);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_CLIPBOARD_NOTICE => {
                let _ = KillTimer(Some(hwnd), TIMER_CLIPBOARD_NOTICE);
                with(hwnd, |f| {
                    if let Some(tip) = &mut f.clipboard_notice {
                        tip.hide();
                    }
                });
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_ADDRESS_SCROLL => {
                with(hwnd, |f| {
                    if f.address_scroll_timer {
                        f.scroll_address_drag();
                    }
                });
                LRESULT(0)
            }
            WM_CLOSE | WM_SYSCOMMAND
                if msg == WM_CLOSE || wp.0 & 0xfff0 == SC_CLOSE as usize => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                // No program finds the window while it closes.
                if let Some(Some(listing)) = with(hwnd, |f| f.listing.take()) {
                    listing.revoke();
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_DESTROY => {
                drops::revoke(hwnd);
                let _ = shelldata::items::set_window_app_id(hwnd, None);
                let _ = windows::Win32::System::DataExchange::RemoveClipboardFormatListener(hwnd);
                BROWSES.with(|pending| pending.borrow_mut().retain(|(window, _, _)| *window != hwnd));
                NAVIGATION.with(|pending| pending.borrow_mut().retain(|(window, _, _)| *window != hwnd));
                if let Some(Some(listing)) = with(hwnd, |f| {
                    f.new_tabs.close();
                    f.operations.take();
                    f.search_worker.take();
                    f.crumb_worker.take();
                    f.icon_worker.take();
                    f.addresses.shutdown();
                    f.details.take();
                    f.tip.take();
                    f.clipboard_notice.take();
                    f.sharing.take();
                    f.icons.clear();
                    f.icon_cache.clear();
                    f.tabs.clear();
                    f.reload_folder.lock().unwrap().take();
                    f.listing.take()
                }) {
                    listing.revoke();
                }
                FRAMES.with(|f| f.borrow_mut().retain(|(h, _)| *h != hwnd));
                PostQuitMessage(0);
                LRESULT(0)
            }
            MSG_BROWSE => {
                with(hwnd, |f| {
                    let next = BROWSES.with(|pending| {
                        let mut pending = pending.borrow_mut();
                        let index = pending.iter().position(|(window, _, _)| *window == hwnd)?;
                        Some(pending.remove(index))
                    });
                    if let Some((_, browser, p)) = next {
                        let id = if browser == 0 { Some(0) } else {
                            f.tabs.iter().find(|t| t.source(browser).is_some()).map(|t| t.id)
                        };
                        let Some(id) = id else { return };
                        log::line(&format!("tab {id}: in-place browse {:?}", p.display()));
                        f.browse_tab(id, &p);
                    }
                });
                LRESULT(0)
            }
            MSG_MIDDLE => {
                with(hwnd, |f| f.middle_open());
                LRESULT(0)
            }
            MSG_NEW_TAB => {
                if let Some(slot) = find(hwnd) && slot.with(hwnd, Frame::new_tab_results).is_none() {
                    // A toolbar menu or COM call dispatched it while the frame is borrowed: the
                    // folder stays queued and the wake comes back once the borrow ends.
                    slot.new_tab_wake.set(true);
                }
                LRESULT(0)
            }
            MSG_HISTORY => {
                with(hwnd, |f| f.act(if wp.0 == 0 { Hit::Back } else { Hit::Forward }));
                LRESULT(0)
            }
            MSG_RESTYLE => {
                restyle(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
