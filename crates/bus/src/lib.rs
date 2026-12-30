//! The command bus between explorust's parts: the hotkey hook (and anything else) posts a
//! `Command` to the window class of the component that owns it. It works the same inside the
//! explorust process and across processes, so a component's dev exe in the guest gets the real
//! hotkeys of the running shell.
//!
//! Keys commands use a named pipe checked against the shell and helper processes. Other
//! components create a message window with `class_of(owner)` as class name and call
//! `listen(hwnd)` once; its window procedure turns `MSG_COMMAND` (wParam = `Command as u32`,
//! lParam = an optional argument) into the action.

/// The message every component window accepts: `WM_APP + 0x100`.
pub const MSG_COMMAND: u32 = 0x8000 + 0x100;
/// Windows updated the persistent Taskband pins.
pub const MSG_TASKBAR_PINS_CHANGED: u32 = 0x8000 + 0x101;
/// To the window that has the keys (`Command::LendKeys`): one of them went down, see `LentKey`.
pub const MSG_LENT_KEY: u32 = 0x8000 + 0x103;
/// To the same window, behind its last key: it has them no more. Those typed since are held back
/// until it answers with `Command::HoldKeys` 0.
pub const MSG_LENT_END: u32 = 0x8000 + 0x104;
#[cfg(windows)]
pub mod taskbar_pin;
pub mod yielded;

pub const SWITCHER_BACK: isize = 1;
pub const SWITCHER_PERSISTENT: isize = 2;

#[cfg(any(target_os = "windows", test))]
pub mod keys_pipe;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Command {
    /// Win tapped alone, or a click on the Start button.
    StartToggle = 1,
    /// Win+S: Start opened on its search box.
    Search = 2,
    /// Win+Tab.
    TaskView = 3,
    /// Win+N.
    NotificationCenter = 4,
    /// Win+A (only when explorust owns quick settings; the UWP host answers it otherwise).
    QuickSettings = 5,
    /// Win+X.
    WinX = 6,
    /// Alt+Tab pressed (lParam holds the direction and persistence flags).
    SwitcherNext = 7,
    /// Enter: switch to the selected window.
    SwitcherCommit = 8,
    /// Esc while the switcher is open.
    SwitcherCancel = 9,
    /// Win+1..9 (lParam = 1..9): start or switch to the nth taskbar button.
    TaskbarNth = 10,
    /// Win+T: focus the taskbar buttons.
    TaskbarFocus = 11,
    /// Win+B: focus the tray.
    TrayFocus = 12,
    /// Win+E: a new File Explorer window (lParam 0) or a folder handed over by the shell.
    FilesOpen = 13,
    /// Win+D: show the desktop, or restore what it hid.
    ShowDesktop = 14,
    /// Ask a component to close its windows and end its thread (reload, quit).
    Shutdown = 15,
    /// Ctrl+Win+D.
    DesktopNew = 16,
    /// Ctrl+Win+Left (lParam -1) and Ctrl+Win+Right (lParam 1).
    DesktopSwitch = 17,
    /// Ctrl+Win+F4.
    DesktopClose = 18,
    /// Win+Z: snap layouts for the foreground window.
    SnapLayouts = 19,
    /// Win+V.
    ClipboardHistory = 20,
    /// Win+. and Win+;.
    EmojiPanel = 21,
    /// An arrow key while the switcher is open: lParam 0 left, 1 right, 2 up, 3 down.
    SwitcherMove = 22,
    /// Delete while the switcher is open: close the selected window.
    SwitcherClose = 23,
    /// Win+R, Win+I and the other one-line shell actions (lParam = `ShellAction as isize`). They run
    /// in explorust itself, so what they start gets its plain token, never the hook exe's UI access.
    ShellAction = 24,
    /// Bring a window to the foreground (lParam = its HWND). Answered by explorust-keys.exe, whose UI
    /// access lets it activate any window, a UWP frame included, over an elevated foreground window.
    Activate = 25,
    /// Minimize a window without activating it (lParam = its HWND), for Win+D over a window
    /// of a process above explorust's integrity. Answered by explorust-keys.exe (UI access).
    Minimize = 26,
    /// Restore a window without activating it and raise it to the top (lParam = its HWND), the
    /// second Win+D press for the same windows.
    Restore = 27,
    /// Win+M: minimize the open windows.
    DesktopMinimize = 28,
    /// Win+Shift+M: restore windows minimized by Win+M.
    DesktopRestore = 29,
    /// Win+Shift+number: launch another instance of the app in the slot.
    TaskbarNthNew = 30,
    /// Win+Ctrl+number: activate the slot's most recently active window.
    TaskbarNthRecent = 31,
    /// Alt released: commit a transient switcher.
    SwitcherAltUp = 32,
    /// Send Win+A as input (lParam 0), for quick settings when notify does not open it. Answered
    /// by explorust-keys.exe, whose UI access gets the keys past UIPI over an elevated foreground
    /// window, where the shell's own SendInput is dropped.
    WinA = 33,
    /// Hold the keys the user types back (lParam 1), then send them on (0), while the foreground
    /// goes from one window to another. Answered by the hook, which ends it by itself after a
    /// second.
    HoldKeys = 34,
    /// Give the keys the user types to a window that does not have the foreground (lParam = its
    /// HWND), or stop (0): the emoji panel is driven from the keyboard while the app it types in
    /// stays in front. Answered by the hook with `MSG_LENT_KEY`.
    LendKeys = 35,
    /// Win+Alt+number: open the slot's jump list.
    TaskbarNthMenu = 36,
    /// Win+comma: see the desktop through the windows (lParam 1) until Win goes up (0).
    DesktopPeek = 37,
    /// Win+Ctrl+Shift+number: launch the slot's app as administrator.
    TaskbarNthAdmin = 38,
}

impl Command {
    pub fn from_u32(v: u32) -> Option<Command> {
        use Command::*;
        Some(match v {
            1 => StartToggle,
            2 => Search,
            3 => TaskView,
            4 => NotificationCenter,
            5 => QuickSettings,
            6 => WinX,
            7 => SwitcherNext,
            8 => SwitcherCommit,
            9 => SwitcherCancel,
            10 => TaskbarNth,
            11 => TaskbarFocus,
            12 => TrayFocus,
            13 => FilesOpen,
            14 => ShowDesktop,
            15 => Shutdown,
            16 => DesktopNew,
            17 => DesktopSwitch,
            18 => DesktopClose,
            19 => SnapLayouts,
            20 => ClipboardHistory,
            21 => EmojiPanel,
            22 => SwitcherMove,
            23 => SwitcherClose,
            24 => ShellAction,
            25 => Activate,
            26 => Minimize,
            27 => Restore,
            28 => DesktopMinimize,
            29 => DesktopRestore,
            30 => TaskbarNthNew,
            31 => TaskbarNthRecent,
            32 => SwitcherAltUp,
            33 => WinA,
            34 => HoldKeys,
            35 => LendKeys,
            36 => TaskbarNthMenu,
            37 => DesktopPeek,
            38 => TaskbarNthAdmin,
            _ => return None,
        })
    }

    /// The component that answers this command.
    pub fn owner(self) -> Owner {
        use Command::*;
        match self {
            StartToggle | Search => Owner::Start,
            TaskView | SwitcherNext | SwitcherCommit | SwitcherCancel | SwitcherMove | SwitcherClose | SwitcherAltUp
            | DesktopNew | DesktopSwitch | DesktopClose | SnapLayouts => Owner::Switcher,
            NotificationCenter | QuickSettings => Owner::Notify,
            ClipboardHistory | EmojiPanel => Owner::Panels,
            WinX | TaskbarNth | TaskbarNthNew | TaskbarNthRecent | TaskbarNthMenu | TaskbarNthAdmin | TaskbarFocus | TrayFocus | DesktopPeek => {
                Owner::Taskbar
            }
            FilesOpen => Owner::Files,
            ShowDesktop | DesktopMinimize | DesktopRestore => Owner::Desktop,
            ShellAction => Owner::Shell,
            Activate | Minimize | Restore | WinA | HoldKeys | LendKeys => Owner::Keys,
            // Sent to each owner with `post_to`.
            Shutdown => Owner::Taskbar,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Taskbar,
    Desktop,
    Start,
    Switcher,
    Notify,
    Files,
    /// The clipboard history and the emoji panel.
    Panels,
    /// explorust's own command window, which runs the shell actions.
    Shell,
    /// The keyboard hook host (explorust-keys.exe, or explorust when the hook runs in-process).
    Keys,
}

impl Owner {
    /// The parts (the shell's own window is not one).
    pub const ALL: [Owner; 7] =
        [Owner::Taskbar, Owner::Desktop, Owner::Start, Owner::Switcher, Owner::Notify, Owner::Files, Owner::Panels];

    pub fn name(self) -> &'static str {
        match self {
            Owner::Taskbar => "taskbar",
            Owner::Desktop => "desktop",
            Owner::Start => "start",
            Owner::Switcher => "switcher",
            Owner::Notify => "notify",
            Owner::Files => "files",
            Owner::Panels => "panels",
            Owner::Shell => "shell",
            Owner::Keys => "keys",
        }
    }
}

/// A key that went down, as `MSG_LENT_KEY` carries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LentKey {
    pub vk: u16,
    /// Its scan code; the UTF-16 unit of a character a program typed (`VK_PACKET`).
    pub scan: u16,
    /// An arrow key rather than its double on the keypad, the right one of two.
    pub extended: bool,
    /// It was down already.
    pub repeat: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl LentKey {
    /// The message's wParam and lParam.
    pub fn pack(self) -> (usize, isize) {
        let flags = [self.extended, self.repeat, self.shift, self.ctrl, self.alt];
        let bits = flags.iter().enumerate().fold(0, |bits, (i, on)| bits | isize::from(*on) << (16 + i));
        (self.vk.into(), self.scan as isize | bits)
    }

    pub fn unpack(wparam: usize, lparam: isize) -> Self {
        let flag = |i: u32| lparam >> (16 + i) & 1 == 1;
        Self { vk: wparam as u16, scan: lparam as u16, extended: flag(0), repeat: flag(1), shift: flag(2), ctrl: flag(3), alt: flag(4) }
    }
}

/// The argument of `Command::ShellAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(isize)]
pub enum ShellAction {
    /// Win+R: Windows' own Run dialog.
    RunDialog = 0,
    /// Win+I.
    Settings = 1,
    /// Win+U.
    EaseOfAccess = 2,
    /// Win+P.
    Projection = 3,
    /// Win+K.
    Connect = 4,
    /// Win+Pause.
    About = 5,
    /// Win+Shift+S.
    ScreenClip = 6,
}

impl ShellAction {
    pub fn from_isize(v: isize) -> Option<ShellAction> {
        use ShellAction::*;
        Some(match v {
            0 => RunDialog,
            1 => Settings,
            2 => EaseOfAccess,
            3 => Projection,
            4 => Connect,
            5 => About,
            6 => ScreenClip,
            _ => return None,
        })
    }

    /// The URI handed to ShellExecute; None for the Run dialog.
    pub fn uri(self) -> Option<&'static str> {
        use ShellAction::*;
        Some(match self {
            RunDialog => return None,
            Settings => "ms-settings:",
            EaseOfAccess => "ms-settings:easeofaccess",
            Projection => "ms-settings-displays-topology:projection",
            Connect => "ms-settings-connectabledevices:devicediscovery",
            About => "ms-settings:about",
            ScreenClip => "ms-screenclip:",
        })
    }
}

/// Window property a part sets on its visible window (`Shell_TrayWnd`) once its first frame is
/// drawn. An auto-hidden taskbar starts off screen and hidden, so visibility cannot tell the shell
/// that the bar is up.
pub const PAINTED_PROP: &str = "explorust.painted";

/// The class name of an owner's command window: `explorust.<name>`, a message-only or hidden window.
/// The taskbar also owns `Shell_TrayWnd`; that one stays Windows' name for tray icons and AppBars.
pub fn class_of(owner: Owner) -> String {
    format!("explorust.{}", owner.name())
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        ChangeWindowMessageFilterEx, FindWindowExW, GetForegroundWindow, GetPropW, GetWindowThreadProcessId, HWND_MESSAGE, IsIconic,
        IsWindowVisible, MSGFLT_ALLOW, PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, SetPropW,
    };
    use windows::core::{PCWSTR, w};

    const fn class_wide(owner: Owner) -> PCWSTR {
        match owner {
            Owner::Taskbar => w!("explorust.taskbar"),
            Owner::Desktop => w!("explorust.desktop"),
            Owner::Start => w!("explorust.start"),
            Owner::Switcher => w!("explorust.switcher"),
            Owner::Notify => w!("explorust.notify"),
            Owner::Files => w!("explorust.files"),
            Owner::Panels => w!("explorust.panels"),
            Owner::Shell => w!("explorust.shell"),
            Owner::Keys => w!("explorust.keys"),
        }
    }

    /// The command window of `owner`, top-level or message-only, in any process of the session.
    pub fn target(owner: Owner) -> Option<HWND> {
        let class = class_wide(owner);
        // SAFETY: plain window lookups by static NUL-terminated class name.
        unsafe {
            FindWindowExW(Some(HWND_MESSAGE), None, class, None)
                .or_else(|_| FindWindowExW(None, None, class, None))
                .ok()
                .filter(|h| !h.is_invalid())
        }
    }

    /// Posts `cmd` to its owner. False when no component answers it (the key then passes through).
    pub fn post(cmd: Command, arg: isize) -> bool {
        post_to(cmd.owner(), cmd, arg)
    }

    /// Posts `cmd` to one owner, whoever answers it by default (used for `Shutdown`).
    pub fn post_to(owner: Owner, cmd: Command, arg: isize) -> bool {
        if owner == Owner::Keys {
            return keys_pipe::encode(cmd, arg).is_some_and(|record| keys_pipe::post(&record));
        }
        if cmd.owner() == Owner::Keys {
            return false;
        }
        let Some(h) = target(owner) else { return false };
        // SAFETY: posting to a window found above; a stale handle only makes the call fail.
        unsafe { PostMessageW(Some(h), MSG_COMMAND, WPARAM(cmd as usize), LPARAM(arg)) }.is_ok()
    }

    /// Sends `cmd` to its owner and waits at most `timeout_ms` for its reply: `None` when no
    /// component has a command window, it hangs or the send fails. Never from a UI thread whose
    /// stall would show: the owner's window may sit on a busy thread.
    pub fn send(cmd: Command, arg: isize, timeout_ms: u32) -> Option<isize> {
        let owner = cmd.owner();
        if owner == Owner::Keys {
            return None;
        }
        let h = target(owner)?;
        let mut result = 0usize;
        // SAFETY: a bounded send to a window found above; a stale handle only makes it fail.
        let ok = unsafe {
            SendMessageTimeoutW(h, MSG_COMMAND, WPARAM(cmd as usize), LPARAM(arg), SMTO_ABORTIFHUNG | SMTO_BLOCK, timeout_ms, Some(&mut result))
        };
        (ok.0 != 0).then_some(result as isize)
    }

    /// Lets a lower-integrity process (the shell, when a dev exe runs elevated) post commands here.
    pub fn listen(hwnd: HWND) {
        // SAFETY: changes the message filter of a window this thread owns.
        let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, MSG_COMMAND, MSGFLT_ALLOW, None) };
    }

    /// The mandatory integrity level of a process token (its label's last sub-authority).
    fn integrity(process: HANDLE) -> Option<u32> {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
        };
        use windows::Win32::System::Threading::OpenProcessToken;
        // SAFETY: queries a token into a local buffer and closes it; the label's SID points into it.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let mut buf = [0u64; 16];
            let mut len = 0u32;
            let ok = GetTokenInformation(token, TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), 128, &mut len).is_ok();
            let _ = CloseHandle(token);
            if !ok {
                return None;
            }
            let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
            let sid = label.Label.Sid;
            let n = *GetSidSubAuthorityCount(sid);
            Some(*GetSidSubAuthority(sid, n.saturating_sub(1) as u32))
        }
    }

    /// True when `h` belongs to a process above this one's integrity level, or one whose level
    /// cannot be read: Windows (UIPI) drops what this process sends it, so only the keys host,
    /// which has UI access, can move it.
    pub fn above_me(h: HWND) -> bool {
        use std::sync::OnceLock;
        static OWN: OnceLock<Option<u32>> = OnceLock::new();
        let me = std::process::id();
        let my_level = *OWN.get_or_init(|| level_of(me));
        above_level(h, me, my_level)
    }

    /// [`above_me`] seen from a process `than` whose integrity level is already known.
    pub(crate) fn above_level(h: HWND, than: u32, than_level: Option<u32>) -> bool {
        let pid = process_of(h);
        if pid == 0 || pid == than {
            return false;
        }
        match (level_of(pid), than_level) {
            (Some(theirs), Some(level)) => theirs > level,
            _ => true,
        }
    }

    /// The process of window `h`, 0 when it is gone.
    pub(crate) fn process_of(h: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: a plain query.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    }

    pub(crate) fn level_of(pid: u32) -> Option<u32> {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: a plain query on a process handle that is closed.
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let level = integrity(p);
            let _ = CloseHandle(p);
            level
        }
    }

    /// The window in front now, to give the foreground back to when `popup` closes. When another
    /// popup of the shell is in front, the window that one came over: once closed it stays, cloaked,
    /// and would take the keys.
    pub fn behind(popup: HWND) -> HWND {
        const BEHIND: windows::core::PCWSTR = windows::core::w!("explorust.behind");
        // SAFETY: queries, and a property of the caller's own window that holds a number.
        unsafe {
            let front = GetForegroundWindow();
            let inherited = HWND(GetPropW(front, BEHIND).0);
            let window = if inherited.is_invalid() { front } else { inherited };
            let _ = SetPropW(popup, BEHIND, Some(HANDLE(window.0)));
            window
        }
    }

    /// `window` when the user can see it, else the desktop: what takes the foreground after a popup.
    pub fn or_desktop(window: HWND) -> HWND {
        let mut cloaked = 0u32;
        // SAFETY: queries on a window that may be gone (then they fail), into a sized local.
        let seen = unsafe {
            let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() && cloaked == 0
        };
        if seen { window } else { desktop() }
    }

    /// The desktop's window, where the foreground goes when no other window can take it. Not
    /// `GetShellWindow`: that is a hidden window of the UWP host while explorust is the shell, or
    /// the black desktop of `ShellAppRuntime.exe`, of the same class, when Windows hosts the apps.
    pub fn desktop() -> HWND {
        let mut any = HWND::default();
        let mut after = None;
        // SAFETY: lookups by class name and a query of the owner; a window that goes ends the walk.
        unsafe {
            while let Ok(h) = FindWindowExW(None, after, windows::core::w!("Progman"), None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == std::process::id() {
                    return h;
                }
                if any.is_invalid() {
                    any = h;
                }
                after = Some(h);
            }
        }
        any
    }

    /// Decodes a `MSG_COMMAND` message: `(command, argument)`.
    pub fn decode(wparam: WPARAM, lparam: LPARAM) -> Option<(Command, isize)> {
        Command::from_u32(wparam.0 as u32).map(|c| (c, lparam.0))
    }
}

/// twinui's shell hook window inside explorust (published by uwp-host once it registered it, 0 when
/// none). Under explorer, Windows sends the taskman window (the taskbar) codes it sends no other
/// shell hook window (0x24 and 0x26 presentation readiness among them) and explorer hands them on
/// to twinui; explorust's taskbar does the same through this slot.
pub mod shell_hook_sink {
    use std::sync::atomic::{AtomicIsize, Ordering};
    static SINK: AtomicIsize = AtomicIsize::new(0);
    pub fn set(hwnd: isize) {
        SINK.store(hwnd, Ordering::Release);
    }
    pub fn get() -> Option<isize> {
        Some(SINK.load(Ordering::Acquire)).filter(|h| *h != 0)
    }
    /// Codes Windows already broadcasts to every shell hook window (seen on twinui's window under
    /// explorust, 2026-11-20): they must not reach twinui twice. GETMINRECT (5) is a sent message
    /// with a pointer, never posted on. Handing on only 0x24 and 0x26 is not enough: the center
    /// then never shows (g1, 2026-11-20). APPCOMMAND (0xc) reaches every shell hook window too,
    /// and the taskbar answers media and volume keys itself (`taskbar::appcommand`).
    pub fn taskman_only(code: usize) -> bool {
        !matches!(code, 0x1 | 0x2 | 0x3 | 0x4 | 0x5 | 0x6 | 0xc | 0x10 | 0x35 | 0x8004 | 0x8006)
    }
}

#[cfg(target_os = "windows")]
pub use win::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_round_trips() {
        for v in 1..=38 {
            let c = Command::from_u32(v).unwrap();
            assert_eq!(c as u32, v);
        }
        assert!(Command::from_u32(0).is_none());
        assert!(Command::from_u32(39).is_none());
        assert_eq!(Command::DesktopMinimize.owner(), Owner::Desktop);
        assert_eq!(Command::DesktopRestore.owner(), Owner::Desktop);
        assert_eq!(Command::TaskbarNthNew.owner(), Owner::Taskbar);
        assert_eq!(Command::TaskbarNthRecent.owner(), Owner::Taskbar);
        assert_eq!(Command::SwitcherAltUp.owner(), Owner::Switcher);
        assert_eq!(Command::Activate.owner(), Owner::Keys);
        assert_eq!(Command::Minimize.owner(), Owner::Keys);
        assert_eq!(Command::Restore.owner(), Owner::Keys);
        assert_eq!(Command::WinA.owner(), Owner::Keys);
        assert_eq!(Command::HoldKeys.owner(), Owner::Keys);
        assert_eq!(Command::LendKeys.owner(), Owner::Keys);
        assert_eq!(class_of(Owner::Keys), "explorust.keys");
        assert_eq!(Command::ClipboardHistory.owner(), Owner::Panels);
        assert_eq!(Command::EmojiPanel.owner(), Owner::Panels);
        assert_eq!(Command::NotificationCenter.owner(), Owner::Notify);
    }

    #[test]
    fn a_lent_key_arrives_as_it_was_pressed() {
        let plain = LentKey { vk: 0x27, scan: 0x4D, ..Default::default() };
        let unit = LentKey { vk: 0xE7, scan: 0xDE00, ..Default::default() };
        let all = LentKey { extended: true, repeat: true, shift: true, ctrl: true, alt: true, ..plain };
        for key in [plain, unit, all, LentKey { repeat: true, ..plain }, LentKey { alt: true, ..plain }] {
            let (wparam, lparam) = key.pack();
            assert_eq!(LentKey::unpack(wparam, lparam), key);
        }
    }

    #[test]
    fn app_commands_are_not_handed_on_to_twinui() {
        // HSHELL_APPCOMMAND reaches every shell hook window and the taskbar answers it itself.
        assert!(!shell_hook_sink::taskman_only(0xc));
        assert!(shell_hook_sink::taskman_only(0x24));
    }

    #[test]
    fn shell_actions_round_trip() {
        for v in 0..=6 {
            assert_eq!(ShellAction::from_isize(v).unwrap() as isize, v);
        }
        assert!(ShellAction::from_isize(7).is_none());
        assert_eq!(ShellAction::RunDialog.uri(), None);
        assert_eq!(Command::ShellAction.owner(), Owner::Shell);
        assert_eq!(class_of(Owner::Shell), "explorust.shell");
    }
}
