use super::status::{Net, Status};
use windows::Win32::Globalization::{DATE_LONGDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows_core::PCWSTR;

/// The clock's tip in the user's locale: long date, then short day, time and zone label.
pub(super) fn clock(french: bool) -> String {
    let (mut long, mut day, mut time) = ([0; 128], [0; 32], [0; 64]);
    // SAFETY: formats the current date and time using the user's locale into our buffers.
    let (l, d, t) = unsafe {
        (
            GetDateFormatEx(PCWSTR::null(), DATE_LONGDATE, None, PCWSTR::null(), Some(&mut long), PCWSTR::null()),
            GetDateFormatEx(PCWSTR::null(), Default::default(), None, windows_core::w!("ddd"), Some(&mut day), PCWSTR::null()),
            GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, None, PCWSTR::null(), Some(&mut time)),
        )
    };
    let text = |b: &[u16], n: i32| String::from_utf16_lossy(&b[..n.saturating_sub(1).max(0) as usize]);
    crate::right::clock_tip(&text(&long, l), &text(&day, d), &text(&time, t), french)
}

pub(super) fn status(status: Status, french: bool) -> String {
    let network = match (status.net, french) {
        (Net::Wired, false) => "Ethernet connected",
        (Net::Wired, true) => "Ethernet connecté",
        (Net::Wifi, false) => "Wi-Fi connected",
        (Net::Wifi, true) => "Wi-Fi connecté",
        (Net::Limited(_), false) => "No internet access",
        (Net::Limited(_), true) => "Pas d’accès à Internet",
        (Net::Offline, false) => "Not connected",
        (Net::Offline, true) => "Non connecté",
    };
    let mut text = network.to_owned();
    if let Some((volume, muted)) = status.volume {
        let level = match (muted, french) {
            (true, false) => "Muted".into(),
            (true, true) => "Muet".into(),
            (false, _) => format!("{}%", (volume * 100.0).round() as u32),
        };
        text.push_str(&format!("\nVolume: {level}"));
    }
    if let Some((level, _)) = status.battery {
        let label = if french { "Batterie" } else { "Battery" };
        text.push_str(&format!("\n{label}: {level}%"));
    }
    text
}
