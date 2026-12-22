use crate::pictures;
use crate::view::{self, Action, Ground, Hit, Model, Page, Scene, tr};
use render::kit;
use render::style::{self, Document, Part, Style};
use settings::layout::{MIN_H, MIN_W, START_H, START_W};
use settings::options::TASKBAR;
use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_COLOR_DEFAULT, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    PAINTSTRUCT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, Result, w};

mod input;
mod registry;
use input::window_proc;

const CLASS: PCWSTR = w!("explorust.Settings");
const TIMER_SAVE: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The thread of [`pictures`] read something.
pub const WM_PICTURES: u32 = WM_APP + 1;

thread_local! {
    static UI: RefCell<Option<Window>> = const { RefCell::new(None) };
}

struct Window {
    hwnd: HWND,
    scale: f32,
    px: SIZE,
    model: Model,
    scene: Scene,
    hits: Vec<Hit>,
    /// The scroll `hits` were placed with.
    drawn_scroll: f32,
    pressed: Option<Action>,
    dragging: Option<Hit>,
    pending_opacity: Option<(Part, u8)>,
    tracking: bool,
    exe: PathBuf,
    /// The width the wallpaper was last read at.
    picture_width: u32,
    /// When the last frame was drawn, while something moves.
    last: Option<Instant>,
    /// The opaque fill under the layers while no material is drawn ([`settings::backdrop::fill`]).
    base: Option<[f32; 4]>,
}

/// Settings' own material (Mica with the shell popups' rules) in Windows' state now, and the
/// fill it paints under its layers when DWM draws none. Called again when that state changes.
fn apply_material(hwnd: HWND) -> Option<[f32; 4]> {
    let plan = style::apply(
        hwnd,
        style::WindowStyle {
            native: style::Native::Mica,
            border: DWMWA_COLOR_DEFAULT,
            corner: DWMWCP_ROUND,
            popup: true,
        },
        Part::Files.defaults(),
    );
    settings::backdrop::fill(&plan)
}

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    UI.with(|ui| ui.try_borrow_mut().ok()?.as_mut().map(f))
}

fn french() -> bool {
    render::lang::ui_language() & 0x3ff == 0x0c
}

pub fn report_error(detail: &str) {
    let title = tr(french(), "explorust settings", "Paramètres d’explorust");
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(detail),
            &HSTRING::from(title),
            MB_ICONERROR | MB_OK,
        )
    };
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Session(HANDLE);
impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn run() -> Result<()> {
    unsafe {
        let mutex = CreateMutexW(None, false, w!(r"Local\explorust-settings"))?;
        let duplicate = GetLastError() == ERROR_ALREADY_EXISTS;
        let _session = Session(mutex);
        if duplicate {
            if let Ok(existing) = FindWindowW(CLASS, None) {
                if IsIconic(existing).as_bool() {
                    let _ = ShowWindow(existing, SW_RESTORE);
                }
                let _ = SetForegroundWindow(existing);
            }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _com = Com;
        let fr = french();
        let exe = std::env::current_exe()?;
        let instance = GetModuleHandleW(None)?;
        let icon_id = PCWSTR(1usize as *const u16);
        let large = LoadIconW(Some(instance.into()), icon_id).unwrap_or_default();
        let small = LoadImageW(
            Some(instance.into()),
            icon_id,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
        .unwrap_or_default();
        let title = HSTRING::from(tr(fr, "explorust settings", "Paramètres d’explorust"));
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: large,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            &title,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            START_W as i32,
            START_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small.0 as isize)),
        );
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let area = info.rcWork;
            let width = ((START_W * scale) as i32).min(area.right - area.left);
            let height = ((START_H * scale) as i32).min(area.bottom - area.top);
            let x = area.left + (area.right - area.left - width) / 2;
            let y = area.top + (area.bottom - area.top - height) / 2;
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let base = apply_material(hwnd);
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let px = client_size(hwnd);
        let surface = render::Surface::new(hwnd, px.cx.max(1) as u32, px.cy.max(1) as u32)?;
        surface.ctx.SetDpi(96.0 * scale, 96.0 * scale);
        let scene = Scene::new(surface, &exe.to_string_lossy())?;
        let doc = Document::load();
        let model = Model {
            page: Page::ALL[0],
            hovered: None,
            focused: None,
            keyboard: false,
            accent: kit::accent(),
            light: registry::light_theme(),
            undo: None,
            values: read_values(),
            scroll: 0.0,
            fr,
            error: doc.is_err(),
            doc: doc.unwrap_or_default(),
        };
        UI.with(|slot| {
            *slot.borrow_mut() = Some(Window {
                hwnd,
                model,
                scene,
                scale,
                px,
                hits: Vec::new(),
                drawn_scroll: 0.0,
                pressed: None,
                dragging: None,
                pending_opacity: None,
                tracking: false,
                exe,
                picture_width: 0,
                last: None,
                base,
            })
        });
        with(Window::redraw);
        with(|ui| ui.read_pictures(true));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(windows_core::Error::from_thread()),
                0 => break,
                _ => {
                    DispatchMessageW(&message);
                }
            }
        }
        UI.with(|slot| slot.borrow_mut().take());
    }
    Ok(())
}

fn read_values() -> Vec<Option<u32>> {
    TASKBAR.iter().map(|item| registry::read(item.store)).collect()
}

fn client_size(hwnd: HWND) -> SIZE {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    SIZE {
        cx: r.right,
        cy: r.bottom,
    }
}

impl Window {
    fn height(&self) -> f32 {
        self.px.cy as f32 / self.scale
    }

    fn width(&self) -> f32 {
        self.px.cx as f32 / self.scale
    }

    fn redraw(&mut self) {
        if self.px.cx <= 0 || self.px.cy <= 0 {
            return;
        }
        // A resize or a reload can shorten the page: clamp against the layout drawn now.
        self.model.scroll = self.scene.clamp_scroll(&self.model, self.width(), self.height());
        let now = Instant::now();
        // The first frame of a movement counts as one of a 60 Hz screen.
        let dt = self.last.map_or(1.0 / 60.0, |last| (now - last).as_secs_f32());
        let ground = Ground { w: self.width(), h: self.height(), base: self.base, dt, animate: kit::animations() };
        let Ok(frame) = self.scene.draw(&self.model, ground) else { return };
        self.hits = frame.hits;
        self.drawn_scroll = frame.scroll;
        self.last = frame.moving.then_some(now);
        if frame.moving {
            // The next frame, once the messages in line are done; presenting waits for the screen.
            // SAFETY: the window this thread owns.
            let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        }
    }

    /// Reads the wallpaper as wide as the window, so that the miniature stays sharp.
    fn read_pictures(&mut self, icons: bool) {
        self.picture_width = (self.px.cx.max(1) as u32).clamp(1000, 3840);
        pictures::spawn(self.hwnd, self.picture_width, icons);
    }

    /// The wallpaper or the icons were read.
    fn pictures(&mut self) {
        let ready = pictures::take();
        if let Some(wallpaper) = &ready.wallpaper {
            self.scene.set_wallpaper(wallpaper);
        }
        if let Some(icons) = &ready.icons {
            self.scene.set_icons(icons);
        }
        self.redraw();
    }

    /// Transparency, energy saver, High Contrast, the theme or composition changed: the
    /// material is applied again and the window repainted with its new fill.
    fn restyle(&mut self) {
        self.base = apply_material(self.hwnd);
        self.model.accent = kit::accent();
        self.model.light = registry::light_theme();
        self.redraw();
    }

    fn resized(&mut self) {
        let px = client_size(self.hwnd);
        if px.cx == 0 || px.cy == 0 {
            return;
        }
        let scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0;
        if self.px != px {
            if self
                .scene
                .surface
                .resize(px.cx as u32, px.cy as u32)
                .is_err()
            {
                return;
            }
            self.px = px;
        }
        self.scale = scale;
        unsafe { self.scene.surface.ctx.SetDpi(96.0 * scale, 96.0 * scale) };
        // Clearly wider than the picture, not at each step of a border being dragged.
        if self.px.cx.min(3840) as u32 > self.picture_width / 4 * 5 {
            self.read_pictures(false);
        }
        self.redraw();
    }

    fn commit(&mut self, edit: impl FnOnce(&mut Document)) {
        let result = Document::load().and_then(|mut doc| {
            edit(&mut doc);
            doc.save()?;
            Ok(doc)
        });
        self.after_save(result);
    }

    /// Runs `edit`, the change of the button `done`, which then offers to undo it.
    fn replace(&mut self, done: Action, edit: impl FnOnce(&mut Self)) {
        let before = self.model.doc.clone();
        edit(self);
        if !self.model.error {
            self.model.undo = Some((done, before));
            self.model.focused = Some(Action::Undo);
            self.redraw();
        }
    }

    fn after_save(&mut self, result: std::io::Result<Document>) {
        self.model.error = result.is_err();
        self.model.undo = None;
        if let Ok(doc) = result {
            self.model.doc = doc;
        } else if let Ok(doc) = Document::load() {
            self.model.doc = doc;
        }
        self.redraw();
    }

    /// Windows' values changed (here or elsewhere): show them again.
    fn reload_values(&mut self) {
        let values = read_values();
        if values != self.model.values {
            self.model.values = values;
            self.redraw();
        }
    }

    /// Stores one option of the taskbar like Windows' Settings, then tells the shell.
    fn set_option(&mut self, id: u8, value: u32) {
        let Some(item) = TASKBAR.get(id as usize) else { return };
        let result = registry::write(item.store, value);
        self.model.error = result.is_err();
        if result.is_ok() {
            registry::broadcast();
        }
        self.model.values = read_values();
        self.redraw();
    }

    fn flush_opacity(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SAVE) };
        if let Some((part, opacity)) = self.pending_opacity.take() {
            self.commit(|doc| {
                doc.set(
                    part,
                    Style {
                        opacity,
                        ..doc.get(part)
                    },
                )
            });
        }
    }

    fn opacity(&mut self, part: Part, opacity: u8) {
        let style = self.model.doc.get(part);
        if opacity == style.opacity {
            return;
        }
        self.model.doc.set(part, Style { opacity, ..style });
        self.model.undo = None;
        if self.pending_opacity.is_none()
            && unsafe { SetTimer(Some(self.hwnd), TIMER_SAVE, 60, None) } == 0
        {
            self.pending_opacity = Some((part, opacity));
            self.flush_opacity();
            return;
        }
        self.pending_opacity = Some((part, opacity));
        self.redraw();
    }
}
