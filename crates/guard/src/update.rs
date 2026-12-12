//! An explicit Start shortcut. Checking for releases never runs during sign-in.
use crate::ui::{self, Icon, tr};
use std::os::windows::process::CommandExt;
use std::process::Command;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn request(approved: Option<&str>) -> Result<String, String> {
    let signer: String = crate::install::CERT.iter().map(|b| format!("{b:02X}")).collect();
    let script = concat!(
        include_str!("update.ps1"),
        "\nInvoke-ExplorustUpdate $env:EXR_INSTALLED $env:EXR_APPROVED $env:EXR_SIGNER"
    );
    let output = Command::new(crate::install::system32().join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
        .env("EXR_INSTALLED", VERSION)
        .env("EXR_APPROVED", approved.unwrap_or_default())
        .env("EXR_SIGNER", signer)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).chars().take(500).collect());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn check() -> Result<(), String> {
    let title = tr("Mise à jour d'explorust", "Update explorust");
    let latest = ui::working(
        title,
        tr("Recherche sur GitHub.", "Checking GitHub for updates."),
        || request(None),
    )?;
    if latest == "current" {
        ui::tell(Icon::Info, tr("explorust est à jour", "explorust is up to date"), VERSION, None);
        return Ok(());
    }
    if !latest.starts_with('v') {
        return Err("Missing release tag".into());
    }
    let choice = ui::choose(
        Icon::Info,
        title,
        &format!("v{VERSION} → {latest}"),
        &[(1, tr("Télécharger et ouvrir l'installateur", "Download and open the installer"))],
        true,
        None,
    );
    if choice == 1 {
        let result = ui::working(
            title,
            tr("Téléchargement et vérification de la signature.", "Downloading and verifying the signature."),
            || request(Some(&latest)),
        )?;
        if result != "started" && result != "cancelled" {
            return Err("The selected release changed. Check again.".into());
        }
    }
    Ok(())
}

pub fn run() -> u32 {
    if let Err(error) = check() {
        crate::log::line(&format!("update: {error}"));
        ui::tell(
            Icon::Warning,
            tr("Mise à jour impossible", "Could not update explorust"),
            tr("Vérifiez votre connexion et réessayez.", "Check your connection and try again."),
            Some(&error),
        );
        return 1;
    }
    0
}
