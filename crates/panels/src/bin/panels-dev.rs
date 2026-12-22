//! panels-dev.exe: runs the clipboard and emoji panels alone, beside the running shell (put `panels`
//! in parts-off.txt first). `--post clipboard|emoji|quit` sends that command to the running panels.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--post") {
        let sent = match args.get(i + 1).map(String::as_str) {
            Some("clipboard") => bus::post(bus::Command::ClipboardHistory, 0),
            Some("emoji") => bus::post(bus::Command::EmojiPanel, 0),
            Some("quit") => bus::post_to(bus::Owner::Panels, bus::Command::Shutdown, 0),
            _ => false,
        };
        std::process::exit(i32::from(!sent));
    }
    panels::run();
}

#[cfg(not(target_os = "windows"))]
fn main() {}
