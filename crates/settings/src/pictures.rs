//! What the miniature desktop shows of this PC: the wallpaper, and the icons of the apps pinned to
//! the taskbar or listed in Start. Read on a thread of its own, so the window opens at once.

use crate::win::WM_PICTURES;
use settings::blur::Picture;
use shelldata::Image;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{GENERIC_READ, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_BACKGROUND, GetSysColor};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGR, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows_core::{HSTRING, Interface, Result};

/// The apps the miniature shows: a taskbar's worth, then the pages of Start.
pub const ICONS: usize = 15;
const ICON_PX: i32 = 48;

/// The wallpaper at the size of the miniature, as Acrylic blurs it, and as Mica reduces it.
pub struct Wallpaper {
    pub sharp: Picture,
    pub blurred: Picture,
    pub hue: Picture,
}

/// Read, not shown yet. The window takes them when [`WM_PICTURES`] says so; the message itself
/// carries nothing, so one sent by another program changes nothing.
#[derive(Default)]
pub struct Ready {
    pub wallpaper: Option<Wallpaper>,
    pub icons: Option<Vec<Image>>,
}

static READY: Mutex<Ready> = Mutex::new(Ready { wallpaper: None, icons: None });

pub fn take() -> Ready {
    READY.lock().map(|mut ready| std::mem::take(&mut *ready)).unwrap_or_default()
}

/// Reads the wallpaper (`width` pixels wide at most) and tells `hwnd`, then the apps' icons when
/// `icons` asks for them.
pub fn spawn(hwnd: HWND, width: u32, icons: bool) {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    let turn = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
    let target = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("settings-pictures".into()).spawn(move || {
        // SAFETY: COM for this thread only, balanced below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let tell = |put: &dyn Fn(&mut Ready)| {
            if let Ok(mut ready) = READY.lock() {
                put(&mut ready);
            }
            // SAFETY: a message without a payload to a window handle.
            let _ = unsafe { PostMessageW(Some(HWND(target as _)), WM_PICTURES, WPARAM(0), LPARAM(0)) };
        };
        let read = std::cell::Cell::new(Some(wallpaper(width)));
        // A slower read, asked for before another one, comes too late.
        if ASKED.load(Ordering::Relaxed) == turn {
            tell(&|ready| ready.wallpaper = read.take());
        }
        if icons {
            let read = std::cell::Cell::new(Some(app_icons()));
            tell(&|ready| ready.icons = read.take());
        }
        if com {
            // SAFETY: balances the successful CoInitializeEx of this thread.
            unsafe { CoUninitialize() };
        }
    });
}

fn wallpaper(width: u32) -> Wallpaper {
    let live = || crate::live::desktop().and_then(|now| reduced(Source::Now(&now), width).ok());
    let file = || wallpaper_path().and_then(|path| reduced(Source::File(&path), width).ok());
    match live().or_else(file) {
        Some(w) => w,
        None => {
            // SAFETY: a plain query.
            let plain = Picture::plain(unsafe { GetSysColor(COLOR_BACKGROUND) });
            Wallpaper { sharp: plain.clone(), blurred: plain.clone(), hue: plain }
        }
    }
}

fn wallpaper_path() -> Option<PathBuf> {
    let mut buf = [0u16; 520];
    // SAFETY: the buffer and its length in characters.
    unsafe {
        SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    }
    .ok()?;
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if n == 0 {
        return None;
    }
    let set = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    let copy = || Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"));
    if set.exists() { Some(set) } else { copy().filter(|p| p.exists()) }
}

enum Source<'a> {
    File(&'a Path),
    /// Copied from the desktop.
    Now(&'a Picture),
}

fn reduced(from: Source, width: u32) -> Result<Wallpaper> {
    // SAFETY: WIC calls on objects this function owns; every buffer is sized for its copy.
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let held = |p: &Picture| -> Result<IWICBitmapSource> {
            wic.CreateBitmapFromMemory(p.width, p.height, &GUID_WICPixelFormat32bppBGR, p.width * 4, &p.bgra)?.cast()
        };
        let source: IWICBitmapSource = match from {
            Source::File(path) => wic
                .CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?
                .GetFrame(0)?
                .cast()?,
            Source::Now(picture) => held(picture)?,
        };
        let (mut w, mut h) = (0u32, 0u32);
        source.GetSize(&mut w, &mut h)?;
        let copy = |source: &IWICBitmapSource, from: (u32, u32), width: u32| -> Result<Picture> {
            let width = width.min(from.0).max(1);
            let height = (u64::from(from.1) * u64::from(width) / u64::from(from.0.max(1))).max(1) as u32;
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(source, width, height, WICBitmapInterpolationModeFant)?;
            let pixels = wic.CreateFormatConverter()?;
            pixels.Initialize(&scaler, &GUID_WICPixelFormat32bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut bgra = vec![0u8; width as usize * height as usize * 4];
            pixels.CopyPixels(std::ptr::null(), width * 4, &mut bgra)?;
            bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|px| px[3] = 255);
            Ok(Picture { width, height, bgra })
        };
        let sharp = copy(&source, (w, h), width)?;
        // The small copies come from the sharp one: the file is decoded once.
        let again = held(&sharp)?;
        let size = (sharp.width, sharp.height);
        let blurred = copy(&again, size, 96)?.smoothed(2);
        let hue = copy(&again, size, 24)?.smoothed(2);
        Ok(Wallpaper { sharp, blurred, hue })
    }
}

/// The apps pinned to the taskbar, then Start's shortcuts, one icon for each name.
fn app_icons() -> Vec<Image> {
    let folder = |var: &str, rest: &str| std::env::var_os(var).map(|v| PathBuf::from(v).join(rest));
    let folders = [
        folder("APPDATA", r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
        folder("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
        folder("ProgramData", r"Microsoft\Windows\Start Menu\Programs"),
        folder("ProgramData", r"Microsoft\Windows\Start Menu\Programs\Accessories"),
        folder("APPDATA", r"Microsoft\Windows\Start Menu\Programs\Accessories"),
    ];
    let mut names = std::collections::HashSet::new();
    let mut icons = Vec::new();
    for folder in folders.into_iter().flatten() {
        let mut links: Vec<PathBuf> = std::fs::read_dir(folder)
            .map(|dir| dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))).collect())
            .unwrap_or_default();
        links.sort();
        for link in links {
            let name = link.file_name().unwrap_or_default().to_ascii_lowercase();
            if icons.len() < ICONS && names.insert(name) {
                icons.extend(shelldata::icons::icon_for_path(&link.to_string_lossy(), ICON_PX));
            }
        }
    }
    icons
}
