# explorust

A Windows 11 shell written in Rust that replaces explorer.exe: taskbar, Start and search, Alt+Tab, desktop, File Explorer, context menus, notification cards, an image viewer and a task manager. It aims to look and behave like Windows 11, open everything instantly and stay light, while keeping Windows one step away.

![explorust's desktop and File Explorer under Smooth's bar](docs/with-smooth.jpg)

Status: experimental. Tested on Windows 11 builds 26200 and 26300.

## Install

Download `explorust-setup.exe` from the [latest release](https://github.com/klNuno/explorust/releases/latest) and run it: explorust takes over at once, without signing out. The installer adds the project's own certificate to the trusted roots of the PC, which `explorust-keys.exe` needs to run. Updates come from the settings window: it shows what is out, installs it and brings explorust back. Nothing is downloaded before you ask.

![The settings window: a live preview of the taskbar over its options](docs/settings.jpg)

## Rollback first

Winlogon starts `explorust-guard.exe`, never explorust itself. The guard brings explorer.exe back when explorust crashes twice, does not get ready in time, hangs, or fails its self-test after a Windows update. At any time:

- Ctrl+Alt+Shift+F12 switches to explorer for the session (the welcome lets you rehearse it once);
- the explorust tray icon offers "Back to Windows" and "Uninstall";
- `explorust-guard --restore` removes the shell setting, so the next logon is plain Windows.

## Parts

| Crate | Role |
| --- | --- |
| `guard` | Winlogon shell entry, supervision, fallback, install and uninstall |
| `shell` | The explorust process: parts as supervised threads, startup apps |
| `uwp-host` | Hosts twinui's immersive shell so UWP apps and Settings run without explorer (vendored nickel-uwu, MIT OR Apache-2.0); Windows' own `ShellAppRuntime.exe` takes over when it cannot start |
| `taskbar`, `start`, `switcher`, `desktop`, `notify` | Shell surfaces |
| `panels` | Clipboard history (Win+V), emojis, symbols and kaomojis (Win+.) |
| `files`, `menu` | File Explorer and context menus on Windows' own shell APIs |
| `keys` | Signed uiAccess helper for global hotkeys over elevated windows |
| `index` | MFT and USN journal file index service for instant search |
| `render` | Direct2D, DirectWrite and DirectComposition drawing, shared styles |
| `settings` | Appearance per surface (Windows, Acrylic, Transparent, Mica, OLED black), updates and the welcome |
| `viewer`, `taskman` | Default image viewer and task manager |
| `setup` | One-file installer; the notices of the libraries it ships land beside the programs in `THIRD-PARTY-LICENSES.txt` |

## With Smooth

While [Smooth](https://github.com/fursonek/smooth) runs, explorust gives it the taskbar's place and the keys it answers, and keeps the desktop, File Explorer, context menus and notifications. Quit Smooth and explorust's own bar comes back.

## Build

Cross-built from Linux with the GNU toolchain:

```sh
cargo build --release --target x86_64-pc-windows-gnu
```

`tools/package.sh` builds the signed installer `dist/explorust-setup.exe`. It needs your own code-signing key: `explorust-keys.exe` runs with uiAccess, which Windows only allows for a signed exe in Program Files.

## License

[MIT](LICENSE). Code and data from other projects keep their own: `crates/uwp-host` is MIT OR Apache-2.0, `crates/panels/data` holds Unicode data under the Unicode License.
