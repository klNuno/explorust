use super::status::{Net, Status};
use windows::Win32::Globalization::{DATE_LONGDATE, GetDateFormatEx};
use windows_core::PCWSTR;

pub(super) fn date() -> String {
    let mut text = [0; 128];
    // SAFETY: formats the current date using the user's locale into our buffer.
    let len = unsafe {
        GetDateFormatEx(PCWSTR::null(), DATE_LONGDATE, None, PCWSTR::null(), Some(&mut text), PCWSTR::null())
    };
    String::from_utf16_lossy(&text[..len.saturating_sub(1).max(0) as usize])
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
