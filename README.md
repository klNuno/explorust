# explorust

The Windows 11 shell, rewritten in Rust. explorust replaces explorer.exe: taskbar, Start and search, desktop, File Explorer, context menus, Alt+Tab, notifications, an image viewer and a task manager. It looks and works like Windows 11, opens faster, takes half the memory, and gives you Windows back with one shortcut.

![The desktop under explorust: taskbar, desktop icons and a File Explorer window beside Notepad and Calculator](docs/desktop.jpg)

Experimental, for Windows 11 (tested on builds 26200 and 26300). It also runs on 23H2, without quick settings and the notification center. [Download the installer](https://github.com/klNuno/explorust/releases/latest), 2.7 MB.

## Faster than Explorer

From the key press to a finished window:

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/speed-dark.svg">
  <img src="docs/speed-light.svg" width="840" alt="Opening Start takes 202 ms with explorust and 305 ms with Explorer. Search answers 21 ms after the last letter, Explorer 226 ms. A folder window takes 365 ms and 648 ms, the first one after sign-in 412 ms and 1058 ms.">
</picture>
</p>

Memory in use after that, one square for each MB:

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/memory-dark.svg">
  <img src="docs/memory-light.svg" width="840" alt="explorust uses 110 MB in all. Explorer uses 219 MB: 112 for explorer.exe, 66 for Start and 41 for search.">
</picture>
</p>

Both ran in the same virtual machine with the same files. Start and the folder window were opened eight times each and six words were searched: the bars are medians. Memory is what each program keeps for itself.

## What you get

<table>
  <tr>
    <td width="50%"><img src="docs/start.jpg" alt="Start open on its pinned apps"><br>Start, with search across apps, settings and the files of your drives</td>
    <td width="50%"><img src="docs/search.jpg" alt="Search results for the letters &quot;not&quot;, Notepad first"><br>Results change with each letter</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/context-menu.jpg" alt="The context menu of a picture, with its compress submenu open"><br>Context menus with your apps' own entries</td>
    <td width="50%"><img src="docs/alt-tab.jpg" alt="Alt+Tab over three windows"><br>Alt+Tab with live previews</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/viewer.jpg" alt="The image viewer on a landscape"><br>An image viewer and a task manager of its own</td>
    <td width="50%"><img src="docs/settings.jpg" alt="The settings window: a live preview over its options"><br>Glass, Mica, transparent or black, for each part</td>
  </tr>
</table>

Your apps, tray icons, pins and shortcuts stay where they are. explorust also works with [Smooth](https://github.com/fursonek/smooth).

## Install

Run `explorust-setup.exe` from the [latest release](https://github.com/klNuno/explorust/releases/latest). explorust takes over at once, without signing out. The installer adds the project's own certificate to the trusted roots of the PC, which `explorust-keys.exe` needs to run.

Updates come from the settings window: it shows what is out and installs it when you ask.

## Going back to Windows

Press Ctrl+Alt+Shift+F12 at any time and Explorer is back for the session. The tray icon also has "Return to Windows Explorer" and "Uninstall".

It also comes back by itself. Windows starts `explorust-guard.exe`, never explorust itself, and the guard brings Explorer back when explorust crashes twice, hangs, is not ready in time, or fails its self-test after a Windows update. `explorust-guard --restore` removes the shell setting by hand, and the next sign-in is plain Windows.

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

## Build

Cross-built from Linux with the GNU toolchain:

```sh
cargo build --release --target x86_64-pc-windows-gnu
```

`tools/package.sh` builds the signed installer `dist/explorust-setup.exe`. It needs your own code-signing key: `explorust-keys.exe` runs with uiAccess, which Windows only allows for a signed exe in Program Files.

## License

[MIT](LICENSE). Code and data from other projects keep their own: `crates/uwp-host` is MIT OR Apache-2.0, `crates/panels/data` holds Unicode data under the Unicode License.
