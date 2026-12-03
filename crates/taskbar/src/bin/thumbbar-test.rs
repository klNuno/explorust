//! thumbbar-test.exe: a guest test app for thumbnail toolbars. Logs to `thumbbar-test.log`
//! beside the exe.
//!
//! `thumbbar-test <seconds>`: shows a window, waits for TaskbarButtonCreated, then sets an
//! image list and adds five buttons with `ITaskbarList3`: Previous (image 0), Play (an icon),
//! Next (image 1), a disabled one and a hidden one. Every `WM_COMMAND` is logged; a click on
//! Play swaps it to Pause with `ThumbBarUpdateButtons`. Closes itself after `<seconds>`.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    t::main();
}

#[cfg(target_os = "windows")]
mod t {
    use std::cell::{Cell, RefCell};
    use std::io::Write;
    use std::time::Instant;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::{HIMAGELIST, ILC_COLOR32, ILC_MASK, ImageList_Create, ImageList_ReplaceIcon};
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows_core::w;

    const TIMER_END: usize = 1;

    thread_local! {
        static START: Instant = Instant::now();
        static CREATED: Cell<u32> = const { Cell::new(0) };
        static LIST: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
        static PLAYING: Cell<bool> = const { Cell::new(false) };
    }

    fn log(s: &str) {
        let path = std::env::current_exe().map(|p| p.with_file_name("thumbbar-test.log")).unwrap_or_else(|_| "thumbbar-test.log".into());
        let ms = START.with(|t| t.elapsed().as_millis());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{ms:>7} ms {s}");
        }
    }

    fn tip(s: &str) -> [u16; 260] {
        let mut t = [0u16; 260];
        for (d, c) in t.iter_mut().zip(s.encode_utf16()) {
            *d = c;
        }
        t
    }

    fn button(id: u32, bitmap: Option<u32>, icon: Option<HICON>, text: &str, flags: THUMBBUTTONFLAGS) -> THUMBBUTTON {
        let mut mask = THB_TOOLTIP | THB_FLAGS;
        if bitmap.is_some() {
            mask |= THB_BITMAP;
        }
        if icon.is_some() {
            mask |= THB_ICON;
        }
        THUMBBUTTON { dwMask: mask, iId: id, iBitmap: bitmap.unwrap_or(0), hIcon: icon.unwrap_or_default(), szTip: tip(text), dwFlags: flags }
    }

    fn play_icon(playing: bool) -> HICON {
        // SAFETY: shared system icons.
        unsafe { LoadIconW(None, if playing { IDI_WARNING } else { IDI_INFORMATION }).unwrap_or_default() }
    }

    fn image_list() -> HIMAGELIST {
        // SAFETY: an image list of two shared system icons.
        unsafe {
            let list = ImageList_Create(16, 16, ILC_COLOR32 | ILC_MASK, 2, 0);
            for id in [IDI_ERROR, IDI_QUESTION] {
                if let Ok(icon) = LoadIconW(None, id) {
                    ImageList_ReplaceIcon(list, -1, icon);
                }
            }
            list
        }
    }

    fn setup(hwnd: HWND) {
        // SAFETY: COM calls on this STA thread with our own window.
        unsafe {
            let list: ITaskbarList3 = match CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) {
                Ok(l) => l,
                Err(e) => return log(&format!("TaskbarList: {e}")),
            };
            let _ = list.HrInit();
            let r = list.ThumbBarSetImageList(hwnd, image_list());
            log(&format!("ThumbBarSetImageList: {r:?}"));
            let buttons = [
                button(1, Some(0), None, "Previous", THBF_ENABLED),
                button(2, None, Some(play_icon(false)), "Play", THBF_ENABLED),
                button(3, Some(1), None, "Next", THBF_ENABLED),
                button(4, None, Some(play_icon(true)), "Disabled", THBF_DISABLED),
                button(5, Some(0), None, "Hidden", THBF_HIDDEN),
            ];
            let r = list.ThumbBarAddButtons(hwnd, &buttons);
            log(&format!("ThumbBarAddButtons 5: {r:?}"));
            LIST.with(|l| *l.borrow_mut() = Some(list));
        }
    }

    fn toggle(hwnd: HWND) {
        let playing = !PLAYING.with(|p| p.replace(!p.get()));
        let b = button(2, None, Some(play_icon(playing)), if playing { "Pause" } else { "Play" }, THBF_ENABLED);
        LIST.with(|l| {
            if let Some(list) = l.borrow().as_ref() {
                // SAFETY: a COM call on this thread's object.
                let r = unsafe { list.ThumbBarUpdateButtons(hwnd, &[b]) };
                log(&format!("ThumbBarUpdateButtons 2 -> {}: {r:?}", if playing { "Pause" } else { "Play" }));
            }
        });
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let created = CREATED.with(|c| c.get());
        if created != 0 && msg == created {
            log("TaskbarButtonCreated");
            setup(hwnd);
            return LRESULT(0);
        }
        match msg {
            WM_COMMAND => {
                let (id, code) = (wp.0 & 0xffff, (wp.0 >> 16) & 0xffff);
                log(&format!("WM_COMMAND id {id} code {code:#x}{}", if code == 0x1800 { " THBN_CLICKED" } else { "" }));
                if id == 2 && code == 0x1800 {
                    toggle(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_END => {
                // SAFETY: our own window.
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                log("end");
                // SAFETY: ends this thread's loop.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: default handling.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    pub fn main() {
        let secs: u32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(120).min(900);
        START.with(|_| ());
        log(&format!("start, {secs} s"));
        // SAFETY: a window, its class and its message loop on this thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarButtonCreated"))));
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("thumbbar-test"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH((5 + 1) as _), ..Default::default() };
            RegisterClassW(&wc);
            let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("thumbbar-test"), w!("thumbbar-test"), WS_OVERLAPPEDWINDOW, 200, 200, 640, 400, None, None, Some(inst.into()), None) else {
                return log("CreateWindowExW failed");
            };
            let _ = ChangeWindowMessageFilterEx(hwnd, CREATED.with(|c| c.get()), MSGFLT_ALLOW, None);
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COMMAND, MSGFLT_ALLOW, None);
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            SetTimer(Some(hwnd), TIMER_END, secs * 1000, None);
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}
