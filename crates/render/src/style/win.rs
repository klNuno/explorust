use super::material::{self, Contrast, Env, Plan, Route, Tint};
use super::publish::Gate;
use super::roles::Roles;
use super::settled::{self, Windows};
use super::{Document, Part, Style, path};
use crate::{backdrop, rgba};
use std::sync::{Mutex, Once, OnceLock};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, InvalidateRect, SYS_COLOR_INDEX,
};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    GetPropW, PostMessageW, RegisterWindowMessageW, RemovePropW, SYSTEM_PARAMETERS_INFO_ACTION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetPropW, SystemParametersInfoW,
    WM_DWMCOMPOSITIONCHANGED, WM_NCACTIVATE, WM_NCDESTROY, WM_POWERBROADCAST, WM_SETTINGCHANGE,
    WM_SYSCOLORCHANGE, WM_THEMECHANGED,
};
use windows_core::{HSTRING, PCWSTR, w};

const PROPERTY: PCWSTR = w!("explorust.StyleBinding");

#[derive(Clone, Copy)]
pub enum Native {
    Acrylic(u32),
    Mica,
    /// The surface paints its own default background. The color supplies the optional tint.
    Solid(u32),
    /// Acrylic with one tint per recipe (the taskbar, toast cards): Transparent's gradient takes
    /// the one of the plan that also picks the surface's ink ([`Tint::for_plan`]).
    Themed { dark: u32, light: u32 },
}

#[derive(Clone, Copy)]
pub struct WindowStyle {
    pub native: Native,
    /// BGR color or DWMWA_COLOR_NONE. Mica frames may keep the system border.
    pub border: u32,
    pub corner: DWM_WINDOW_CORNER_PREFERENCE,
    /// Full-client DWM glass for popups. A framed window sets its own margins.
    pub popup: bool,
}

impl WindowStyle {
    pub const fn popup(tint: u32, border: u32) -> Self {
        Self {
            native: Native::Acrylic(tint),
            border,
            corner: DWMWCP_ROUND,
            popup: true,
        }
    }
}

struct Binding {
    part: Part,
    window: WindowStyle,
    applied: (Style, Env),
    repaint: Option<fn(HWND)>,
}

struct State {
    styles: [Style; Part::ALL.len()],
    windows: Vec<(isize, Part)>,
    env: Env,
    /// What DWM took for each bound window: each paints from its own ([`settled`]).
    settled: Windows,
}

impl State {
    fn read(doc: &Document) -> [Style; Part::ALL.len()] {
        Part::ALL.map(|p| doc.get(p))
    }
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(State {
            styles: Part::ALL.map(Part::defaults),
            windows: Vec::new(),
            env: read_env(),
            settled: Windows::default(),
        })
    })
}

pub fn current(part: Part) -> Style {
    start_watch();
    state().lock().unwrap().styles[part as usize]
}

/// A framed window's own `DwmExtendFrameIntoClientArea` result (Files, at each extension): a
/// refused one paints that window's solid colour until a later extension succeeds. True when
/// what the window paints changed, so the caller draws again.
pub fn report_margins(hwnd: HWND, ok: bool) -> bool {
    state().lock().unwrap().settled.margins(hwnd.0 as isize, ok)
}

fn current_with_env(part: Part) -> (Style, Env) {
    start_watch();
    let state = state().lock().unwrap();
    (state.styles[part as usize], state.env)
}

fn reg_dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut len) = (0u32, 4u32);
    // SAFETY: reads a DWORD into a local.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut len)) }
        .ok()
        .ok()
        .map(|_| v)
}

/// The accent colour stored by Settings (`0xAABBGGRR`).
pub(crate) fn accent_setting() -> Option<u32> {
    reg_dword(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor"))
}

/// Theme, transparency effects and energy saver as Windows reports them now. `dark` is the
/// system (shell) theme; [`material::surface_dark`] refines it per surface.
fn read_env() -> Env {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let light = reg_dword(key, w!("SystemUsesLightTheme")).unwrap_or(0) != 0;
    let transparency = reg_dword(key, w!("EnableTransparency")).unwrap_or(1) != 0;
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: fills a local struct.
    let battery_saver = unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag & 1 != 0;
    Env { dark: !light, transparency, battery_saver, high_contrast: high_contrast() }
}

/// `HIGHCONTRASTW`, declared here so the crate needs no accessibility feature.
#[repr(C)]
struct HighContrast {
    size: u32,
    flags: u32,
    scheme: *mut u16,
}

/// The system colours while High Contrast is on.
fn high_contrast() -> Option<Contrast> {
    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const HCF_HIGHCONTRASTON: u32 = 1;
    let mut hc = HighContrast { size: size_of::<HighContrast>() as u32, flags: 0, scheme: std::ptr::null_mut() };
    // SAFETY: fills a local struct of the size it states.
    let read = unsafe {
        SystemParametersInfoW(
            SYSTEM_PARAMETERS_INFO_ACTION(SPI_GETHIGHCONTRAST),
            hc.size,
            Some((&raw mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if read.is_err() || hc.flags & HCF_HIGHCONTRASTON == 0 {
        return None;
    }
    let color = |index: SYS_COLOR_INDEX| {
        // SAFETY: a plain colour query; COLORREF is 0x00BBGGRR.
        let c = unsafe { GetSysColor(index) };
        ((c & 0xFF) as u8, (c >> 8 & 0xFF) as u8, (c >> 16 & 0xFF) as u8)
    };
    Some(Contrast {
        window: color(COLOR_WINDOW),
        text: color(COLOR_WINDOWTEXT),
        highlight: color(COLOR_HIGHLIGHT),
        highlight_text: color(COLOR_HIGHLIGHTTEXT),
    })
}

/// Sampling and publication of the environment, one refresh at a time ([`Gate`]).
static SAMPLING: Gate = Gate::new();

/// Re-reads the environment; on a change every bound window applies its material again.
fn refresh_env() {
    refresh_env_then(|_, _| ());
}

/// [`refresh_env`], then `then` with the state and the snapshot just published, before any other
/// refresh: a bind registers its window there, so a later change always reaches it.
fn refresh_env_then<R>(then: impl FnOnce(&mut State, Env) -> R) -> R {
    SAMPLING.refresh(read_env, publish_env, |env| then(&mut state().lock().unwrap(), env))
}

fn publish_env(env: Env) {
    let mut state = state().lock().unwrap();
    if env != state.env {
        state.env = env;
        for &(hwnd, _) in &state.windows {
            let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), message(), WPARAM(0), LPARAM(0)) };
        }
    }
}

/// The style and plan `hwnd` paints with: the plan last applied to it, as DWM took it. A
/// window not bound (yet) gets its part's current plan.
pub fn settled(hwnd: HWND, part: Part) -> (Style, Plan) {
    let (style, env) = current_with_env(part);
    let state = state().lock().unwrap();
    match state.settled.get(hwnd.0 as isize) {
        Some(entry) => (entry.style, entry.settled()),
        None => (style, plan_for(part, style, env)),
    }
}

/// Applies the plan; when DWM refuses it, applies the solid colour instead. Records the answer
/// for this window alone.
fn apply_settled(hwnd: HWND, part: Part, window: WindowStyle, (style, env): (Style, Env)) {
    let plan = material::with_native_rgb(plan_for(part, style, env), native_rgb(window.native));
    let applied = apply_plan(hwnd, window, plan);
    if !applied {
        let _ = apply_plan(hwnd, window, material::settle(plan, false));
    }
    state().lock().unwrap().settled.applied(hwnd.0 as isize, style, plan, applied);
}

fn plan_for(part: Part, style: Style, env: Env) -> Plan {
    material::resolve(part, style, env)
}

/// The RGB a surface always gave its accent policy (COLORREF order).
fn native_rgb(native: Native) -> Tint {
    match native {
        Native::Acrylic(tint) | Native::Solid(tint) => Tint::Fixed(tint & 0x00FF_FFFF),
        Native::Themed { dark, light } => Tint::Themed { dark: dark & 0x00FF_FFFF, light: light & 0x00FF_FFFF },
        Native::Mica => Tint::Fixed(0x0020_2020),
    }
}

fn start_watch() {
    static WATCH: Once = Once::new();
    WATCH.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("appearance".into())
            .stack_size(256 * 1024)
            .spawn(watch);
    });
}

fn message() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("explorust.StyleChanged")) })
}

fn refresh() {
    let Ok(doc) = Document::load() else { return };
    let mut state = state().lock().unwrap();
    let styles = State::read(&doc);
    for &(hwnd, part) in &state.windows {
        if styles[part as usize] != state.styles[part as usize] {
            // The subscription and WM_NCDESTROY use this mutex. The HWND is still live.
            let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), message(), WPARAM(0), LPARAM(0)) };
        }
    }
    state.styles = styles;
}

fn open_directory() -> Option<HANDLE> {
    let path = path().ok()?;
    let dir = path.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    unsafe {
        CreateFileW(
            &HSTRING::from(dir.as_os_str()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        ).ok()
    }
}

fn watch() {
    let Some(directory) = open_directory() else {
        refresh();
        return;
    };
    // Watch changes by name. The shell frequently writes logs in the same directory.
    unsafe {
        let mut buffer = [0u32; 512];
        let mut needs_refresh = true;
        loop {
            let mut request = OVERLAPPED::default();
            let subscribed = ReadDirectoryChangesW(
                directory,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                None,
                Some(&mut request),
                None,
            );
            if needs_refresh {
                refresh();
            }
            if subscribed.is_err() {
                break;
            }
            let mut size = 0;
            if GetOverlappedResult(directory, &request, &mut size, true).is_err() {
                break;
            }
            let bytes = std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size as usize);
            needs_refresh = style_changed(bytes);
        }
        let _ = CloseHandle(directory);
    }
}

fn style_changed(mut bytes: &[u8]) -> bool {
    const NAME: &[u8] = b"style.json";
    if bytes.is_empty() {
        return true;
    } // The kernel's change buffer overflowed.
    while bytes.len() >= 12 {
        let next = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        if size == NAME.len() * 2
            && bytes.get(12..12 + size).is_some_and(|name| {
                name.as_chunks::<2>()
                    .0
                    .iter()
                    .zip(NAME)
                    .all(|(wide, &ascii)| wide[1] == 0 && wide[0].eq_ignore_ascii_case(&ascii))
            })
        {
            return true;
        }
        if next < 12 || next > bytes.len() {
            break;
        }
        bytes = &bytes[next..];
    }
    false
}

/// Applies styles and invalidates this window on changes. Call only on its owning thread.
pub fn bind(hwnd: HWND, part: Part, window: WindowStyle) {
    bind_with_repaint(hwnd, part, window, None);
}

pub fn bind_with_repaint(hwnd: HWND, part: Part, window: WindowStyle, repaint: Option<fn(HWND)>) {
    const ID: usize = 0x7374_796C;
    start_watch();
    // Subclass data belongs to the UI thread, and is released on WM_NCDESTROY.
    unsafe {
        let existing = GetPropW(hwnd, PROPERTY).0.cast::<Binding>();
        if !existing.is_null() {
            // A window that hears no broadcast (a message-only owner) may have kept an old
            // state: it applies the snapshot its own refresh published.
            let applied = refresh_env_then(|state, env| (state.styles[part as usize], env));
            (*existing).window = window;
            (*existing).applied = applied;
            (*existing).repaint = repaint;
            apply_settled(hwnd, part, window, applied);
            return;
        }
        let mut binding = Box::new(Binding {
            part,
            window,
            applied: (part.defaults(), state().lock().unwrap().env),
            repaint,
        });
        let raw = &mut *binding as *mut Binding;
        if SetPropW(hwnd, PROPERTY, Some(HANDLE(raw.cast()))).is_err() {
            return;
        }
        if !SetWindowSubclass(hwnd, Some(subclass), ID, raw as usize).as_bool() {
            let _ = RemovePropW(hwnd, PROPERTY);
            return;
        }
        // Registered under the same gate as the refresh: a later change posts to this window.
        binding.applied = refresh_env_then(|state, env| {
            state.windows.push((hwnd.0 as isize, part));
            (state.styles[part as usize], env)
        });
        let applied = binding.applied;
        let _ = Box::into_raw(binding);
        apply_settled(hwnd, part, window, applied);
    }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    raw: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let mut state = state().lock().unwrap();
            state.windows.retain(|(h, _)| *h != hwnd.0 as isize);
            state.settled.remove(hwnd.0 as isize);
            drop(state);
            let _ = RemovePropW(hwnd, PROPERTY);
            let _ = RemoveWindowSubclass(hwnd, Some(subclass), id);
            drop(Box::from_raw(raw as *mut Binding));
        } else if msg == WM_NCACTIVATE {
            // A shell popup keeps Windows' flyout material while another window is active.
            let binding = &*(raw as *const Binding);
            if plan_for(binding.part, binding.applied.0, binding.applied.1).keep_active {
                return DefSubclassProc(hwnd, msg, WPARAM(1), lp);
            }
        } else if matches!(msg, WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_POWERBROADCAST) {
            refresh_env();
        } else if msg == WM_DWMCOMPOSITIONCHANGED {
            // DWM may take now what it refused, with the same environment: this window retries.
            refresh_env();
            let _ = PostMessageW(Some(hwnd), message(), WPARAM(1), LPARAM(0));
        } else if msg == message() && msg != 0 {
            let binding = &mut *(raw as *mut Binding);
            let new = current_with_env(binding.part);
            if settled::reapply(binding.applied, new, wp.0 == 1) {
                binding.applied = new;
                let (window, repaint) = (binding.window, binding.repaint);
                apply_settled(hwnd, binding.part, window, new);
                if let Some(repaint) = repaint {
                    repaint(hwnd);
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Applies `style` to a window that is not bound to a surface (Settings' own window), with
/// Files' rules for a framed window and the shell popups' rules otherwise, in Windows' state
/// now. Returns the plan the window paints with: the solid one when DWM refused the material.
pub fn apply(hwnd: HWND, frame: WindowStyle, style: Style) -> Plan {
    let part = if frame.popup { Part::Start } else { Part::Files };
    let plan = material::with_native_rgb(plan_for(part, style, read_env()), native_rgb(frame.native));
    let applied = apply_plan(hwnd, frame, plan);
    if !applied {
        let _ = apply_plan(hwnd, frame, material::settle(plan, false));
    }
    material::settle(plan, applied)
}

/// Accent policies and system backdrops are mutually exclusive: the unused one is cleared on
/// each change so a live switch never leaves both on. False when DWM refused the material (the
/// backdrop attribute, the popup's frame extension or the accent policy).
fn apply_plan(hwnd: HWND, frame: WindowStyle, plan: Plan) -> bool {
    let (backdrop, accent, gradient) = match plan.route {
        Route::SystemAcrylic => (DWMSBT_TRANSIENTWINDOW, 0, 0),
        Route::AccentAcrylic(tint) => (DWMSBT_NONE, 4, tint),
        Route::SystemMica => (DWMSBT_MAINWINDOW, 0, 0),
        Route::AccentClear => {
            let (r, g, b) = plan.base;
            let alpha = plan.accent;
            (DWMSBT_NONE, 2, u32::from(alpha) << 24 | u32::from(b) << 16 | u32::from(g) << 8 | u32::from(r))
        }
        Route::Solid => (DWMSBT_NONE, 0, 0),
    };
    let mut applied = true;
    let system = matches!(plan.route, Route::SystemAcrylic | Route::SystemMica);
    // SAFETY: DWM attributes on our own window.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const frame.corner).cast(), 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&raw const frame.border).cast(), 4);
        let dark = i32::from(plan.dwm_dark());
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
        if frame.popup {
            // A system backdrop draws under the whole client only where the frame extends.
            let margin = if system { -1 } else { 0 };
            let m = MARGINS { cxLeftWidth: margin, cxRightWidth: margin, cyTopHeight: margin, cyBottomHeight: margin };
            applied &= DwmExtendFrameIntoClientArea(hwnd, &m).is_ok() || !system;
        }
        if accent == 0 {
            let _ = backdrop::accent(hwnd, 0, 0);
        }
        let set = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, (&raw const backdrop).cast(), 4);
        applied &= set.is_ok() || !system;
        if accent != 0 {
            applied &= backdrop::accent(hwnd, accent, gradient);
        }
        if plan.keep_active {
            // Never-activated popups (the taskbar) would otherwise show the inactive colour.
            SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0)));
        }
    }
    applied
}

/// The layer `hwnd` paints first over its backdrop, from its own settled plan: the tint at the
/// opacity for Acrylic and Mica, the solid colour when transparency is off or DWM refused the
/// material, OLED black, High Contrast's window colour. Fully clear otherwise.
pub fn paint_base(ctx: &ID2D1DeviceContext, hwnd: HWND, part: Part) {
    if let Some(color) = base_color(hwnd, part) {
        unsafe { ctx.Clear(Some(&color)) };
    }
}

/// The base layer's colour, for surfaces that fill a shape instead of the whole target.
pub fn base_color(hwnd: HWND, part: Part) -> Option<crate::Color> {
    plan_base(&settled(hwnd, part).1)
}

/// The colour roles `hwnd` draws with, resolved from its own settled plan ([`Roles::of`]). A
/// window not bound (yet) has its recipe's dark roles.
pub fn roles(hwnd: HWND) -> Roles {
    let plan = state().lock().unwrap().settled.get(hwnd.0 as isize).map(|e| e.settled());
    plan.as_ref().map_or(Roles::recipe(true), Roles::of)
}

/// A colour `hwnd` draws in its own recipe, in its role's High Contrast colour while it is on
/// ([`Roles::ink`]); unchanged otherwise.
pub fn ink(hwnd: HWND, c: crate::Color) -> crate::Color {
    roles_ink(&roles(hwnd), c)
}

/// [`ink`] with roles the caller already resolved.
pub fn roles_ink(roles: &Roles, c: crate::Color) -> crate::Color {
    color(roles.ink([c.r, c.g, c.b, c.a]))
}

/// A resolved role colour as a brush colour.
pub fn color([r, g, b, a]: [f32; 4]) -> crate::Color {
    crate::Color { r, g, b, a }
}

/// The base layer of a plan the caller already resolved, so a surface paints its backdrop and
/// its foreground from one appearance ([`Plan::dark`]).
pub fn plan_base(plan: &Plan) -> Option<crate::Color> {
    let (r, g, b) = plan.base;
    (plan.alpha > 0.0).then(|| rgba(r, g, b, plan.alpha))
}
