//! Per-user materials shared by Settings and the shell's composition surfaces.

use serde_json::{Map, Value, json};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub mod material;
pub mod publish;
pub mod roles;
pub mod settled;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

const MAX_DOCUMENT: u64 = 1024 * 1024;
/// Version 2: the opacity of Acrylic and Mica is the extra tint over Windows' own material
/// (0 = the material untouched). Version 1 meant a grey layer over a legacy blur.
const VERSION: u64 = 2;
/// Where a version 1 Acrylic or Mica opacity is kept after the migration.
const LEGACY_OPACITY: &str = "opacity_v1";
static SEQUENCE: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Taskbar,
    Start,
    Notifications,
    QuickSettings,
    Files,
    Menus,
    Switcher,
}

impl Part {
    pub const ALL: [Self; 7] = [
        Self::Taskbar,
        Self::Start,
        Self::Notifications,
        Self::QuickSettings,
        Self::Files,
        Self::Menus,
        Self::Switcher,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Taskbar => "taskbar",
            Self::Start => "start",
            Self::Notifications => "notifications",
            Self::QuickSettings => "quick_settings",
            Self::Files => "files",
            Self::Menus => "menus",
            Self::Switcher => "alt_tab",
        }
    }

    pub const fn defaults(self) -> Style {
        let (material, opacity) = match self {
            Self::Taskbar => (Material::Transparent, 12),
            Self::Start | Self::Notifications | Self::QuickSettings => (Material::Acrylic, 0),
            Self::Files => (Material::Mica, 0),
            Self::Menus | Self::Switcher => (Material::Windows, 72),
        };
        Style { material, opacity }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Windows,
    Acrylic,
    Transparent,
    Mica,
    Oled,
}

impl Material {
    pub const ALL: [Self; 5] = [
        Self::Windows,
        Self::Acrylic,
        Self::Transparent,
        Self::Mica,
        Self::Oled,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Acrylic => "acrylic",
            Self::Transparent => "transparent",
            Self::Mica => "mica",
            Self::Oled => "oled",
        }
    }

    /// Whether the opacity slider applies: the extra tint over Acrylic and Mica, the tint over
    /// what is behind for Transparent.
    pub fn can_tint(self) -> bool {
        matches!(self, Self::Acrylic | Self::Mica | Self::Transparent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub material: Material,
    pub opacity: u8,
}

#[derive(Clone, Debug)]
pub struct Document(Map<String, Value>);

impl Default for Document {
    fn default() -> Self {
        Self(json!({ "version": VERSION }).as_object().unwrap().clone())
    }
}

impl Document {
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let mut doc: Self = serde_json::from_slice(bytes)
            .map(Self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        doc.migrate();
        Ok(doc)
    }

    /// A version 1 file (or one with no version, which only version 1 wrote) stored the old
    /// grey layer's opacity for Acrylic and Mica. Its meaning changed, so those opacities are
    /// reset to 0, Windows' own material with no extra tint; the saved value moves to
    /// `opacity_v1` in the same entry, where it stays through later saves and can be restored
    /// ([`Document::legacy_opacity`]). A part with no saved opacity gets no `opacity_v1`. Other
    /// materials keep their opacity. Newer versions are left alone.
    fn migrate(&mut self) {
        let version = self.0.get("version").map(|v| v.as_u64());
        if !matches!(version, None | Some(Some(1))) {
            return;
        }
        for part in Part::ALL {
            let style = self.get(part);
            let tinted = matches!(style.material, Material::Acrylic | Material::Mica);
            if let Some(entry) = self.0.get_mut(part.key()).and_then(Value::as_object_mut)
                && tinted
                && entry.contains_key("opacity")
            {
                let old = entry.insert("opacity".into(), json!(0));
                if let Some(old) = old {
                    entry.insert(LEGACY_OPACITY.into(), old);
                }
            }
        }
        self.0.insert("version".into(), json!(VERSION));
    }

    pub fn load() -> io::Result<Self> {
        Self::load_from(&path()?)
    }

    fn load_from(path: &Path) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take(MAX_DOCUMENT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_DOCUMENT {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "appearance file exceeds 1 MiB"));
        }
        Self::parse(&bytes)
    }

    /// The opacity a version 1 file stored for this part's Acrylic or Mica before the migration
    /// reset it to 0 (see [`Document::migrate`]).
    pub fn legacy_opacity(&self, part: Part) -> Option<u8> {
        self.0.get(part.key())?.get(LEGACY_OPACITY)?.as_u64().map(|n| n.min(100) as u8)
    }

    pub fn get(&self, part: Part) -> Style {
        let defaults = part.defaults();
        let Some(value) = self.0.get(part.key()) else {
            return defaults;
        };
        let material = value
            .get("material")
            .and_then(Value::as_str)
            .and_then(|key| Material::ALL.into_iter().find(|m| m.key() == key))
            .unwrap_or(defaults.material);
        let opacity = value
            .get("opacity")
            .and_then(Value::as_u64)
            .map(|n| n.min(100) as u8)
            .unwrap_or(defaults.opacity);
        Style { material, opacity }
    }

    pub fn set(&mut self, part: Part, style: Style) {
        let entry = self.0.entry(part.key()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        entry["material"] = json!(style.material.key());
        entry["opacity"] = json!(style.opacity.min(100));
    }

    pub fn reset(&mut self, part: Part) {
        if let Some(value) = self.0.get_mut(part.key()).and_then(Value::as_object_mut) {
            value.remove("material");
            value.remove("opacity");
        }
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.save_to(&path()?)
    }

    /// Restores known settings, retaining extensions in a readable document and backing up
    /// invalid bytes before replacing it. Ordinary edits still require a readable document.
    pub fn restore_defaults() -> io::Result<Self> {
        Self::restore_at(&path()?)
    }

    fn restore_at(path: &Path) -> io::Result<Self> {
        let mut doc = match Self::load_from(path) {
            Ok(doc) => doc,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                // Keep the old file in place until its atomic replacement. A hard link also
                // archives oversized files without reading or copying the rest of their data.
                loop {
                    match fs::hard_link(path, side_path(path, "invalid.json")) {
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                        outcome => outcome?,
                    }
                    break;
                }
                Self::default()
            }
            Err(error) => return Err(error),
        };
        for part in Part::ALL {
            doc.reset(part);
        }
        doc.save_to(path)?;
        Ok(doc)
    }

    fn save_to(&mut self, path: &Path) -> io::Result<()> {
        self.0.entry("version").or_insert_with(|| json!(VERSION));
        fs::create_dir_all(path.parent().unwrap())?;
        // Publish only a whole document. Distinct temp paths also let old readers finish.
        let tmp = side_path(path, "tmp");
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let result = (|| {
            let mut bytes = serde_json::to_vec_pretty(&self.0).map_err(io::Error::other)?;
            if bytes.len() as u64 >= MAX_DOCUMENT {
                // Keep readable formatting where it fits without discarding extension fields.
                bytes = serde_json::to_vec(&self.0).map_err(io::Error::other)?;
            }
            if bytes.len() as u64 >= MAX_DOCUMENT {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "appearance file exceeds 1 MiB"));
            }
            file.write_all(&bytes)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

fn side_path(path: &Path, suffix: &str) -> PathBuf {
    path.with_extension(format!(
        "{}.{}.{suffix}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

fn path() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("explorust").join("style.json"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Local AppData is unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_an_oversized_document_even_when_its_json_is_valid() {
        let dir = std::env::temp_dir().join(format!("explorust-style-size-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("style.json");
        let mut bytes = b"{}".to_vec();
        bytes.resize(1024 * 1024 + 1, b' ');
        fs::write(&path, bytes).unwrap();
        let result = Document::load_from(&path);
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn restore_archives_bad_bytes_and_preserves_readable_extensions() {
        let dir = std::env::temp_dir().join(format!("explorust-style-reset-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("style.json");
        for invalid in [b"{malformed".to_vec(), vec![b' '; MAX_DOCUMENT as usize + 1]] {
            fs::write(&path, &invalid).unwrap();
            assert_eq!(Document::restore_at(&path).unwrap().get(Part::Files), Part::Files.defaults());
            assert!(Document::load_from(&path).is_ok());
            assert!(fs::read_dir(&dir).unwrap().any(|entry| {
                fs::read(entry.unwrap().path()).is_ok_and(|bytes| bytes == invalid)
            }));
        }
        fs::write(&path, br#"{"version":3,"extra":true,"files":{"future":6,"material":"oled"}}"#).unwrap();
        let doc = Document::restore_at(&path).unwrap();
        assert_eq!(Value::Object(doc.0), json!({"version":3,"extra":true,"files":{"future":6}}));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn changing_a_material_preserves_extensions_and_the_loaded_version() {
        let mut doc = Document::parse(
            br#"{"version":3,"extra":true,"files":{"future":6,"material":"oled","opacity":120}}"#,
        )
        .unwrap();
        assert_eq!(
            doc.get(Part::Files),
            Style {
                material: Material::Oled,
                opacity: 100
            }
        );
        doc.set(
            Part::Files,
            Style {
                material: Material::Mica,
                opacity: 61,
            },
        );
        assert_eq!(doc.0["version"], 3);
        assert_eq!(doc.0["extra"], true);
        assert_eq!(doc.0["files"]["future"], 6);
        doc.reset(Part::Files);
        assert_eq!(doc.0["files"], json!({"future": 6}));
        assert_eq!(doc.get(Part::Files), Part::Files.defaults());
    }

    #[test]
    fn a_version_1_file_drops_the_old_grey_layer_of_acrylic_and_mica() {
        // The owner's saved file: opacity meant the old grey layer over the blur.
        let doc = Document::parse(
            br#"{"version":1,"taskbar":{"material":"acrylic","opacity":100},
                "start":{"material":"acrylic","opacity":58},
                "notifications":{"material":"acrylic","opacity":58},
                "menus":{"material":"acrylic","opacity":72},
                "files":{"material":"mica","opacity":72},
                "alt_tab":{"material":"transparent","opacity":40},
                "quick_settings":{"material":"oled","opacity":30}}"#,
        )
        .unwrap();
        assert_eq!(doc.0["version"], 2);
        for part in [Part::Taskbar, Part::Start, Part::Notifications, Part::Menus] {
            assert_eq!(doc.get(part), Style { material: Material::Acrylic, opacity: 0 });
        }
        assert_eq!(doc.get(Part::Files), Style { material: Material::Mica, opacity: 0 });
        assert_eq!(doc.get(Part::Switcher), Style { material: Material::Transparent, opacity: 40 });
        assert_eq!(doc.get(Part::QuickSettings), Style { material: Material::Oled, opacity: 30 });
    }

    #[test]
    fn a_file_without_a_version_is_version_1_and_a_surface_default_material_counts() {
        // No material key: the surface default (Acrylic for Start) carries the old opacity.
        let doc = Document::parse(br#"{"start":{"opacity":58},"menus":{"material":"windows","opacity":72}}"#)
            .unwrap();
        assert_eq!(doc.get(Part::Start), Style { material: Material::Acrylic, opacity: 0 });
        assert_eq!(doc.get(Part::Menus), Style { material: Material::Windows, opacity: 72 });
        assert_eq!(doc.0["version"], 2);
    }

    #[test]
    fn a_customised_v1_opacity_stays_recoverable_and_an_absent_one_adds_nothing() {
        let doc = Document::parse(
            br#"{"version":1,"start":{"material":"acrylic","opacity":58},
                "files":{"material":"mica"},
                "menus":{"material":"transparent","opacity":40}}"#,
        )
        .unwrap();
        assert_eq!(doc.get(Part::Start).opacity, 0);
        assert_eq!(doc.legacy_opacity(Part::Start), Some(58));
        // No opacity saved: the default applied, nothing to recover.
        assert_eq!(doc.get(Part::Files), Style { material: Material::Mica, opacity: 0 });
        assert_eq!(doc.legacy_opacity(Part::Files), None);
        // Transparent kept its meaning and its value.
        assert_eq!(doc.legacy_opacity(Part::Menus), None);
        assert_eq!(doc.get(Part::Menus).opacity, 40);
    }

    #[test]
    fn an_unrelated_save_keeps_the_v1_opacity_and_does_not_migrate_twice() {
        let dir = std::env::temp_dir().join(format!("explorust-style-legacy-{}", std::process::id()));
        let path = dir.join("style.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, br#"{"version":1,"start":{"material":"acrylic","opacity":58}}"#).unwrap();
        let mut doc = Document::load_from(&path).unwrap();
        doc.set(Part::Taskbar, Style { material: Material::Oled, opacity: 0 });
        doc.save_to(&path).unwrap();
        let mut saved = Document::load_from(&path).unwrap();
        assert_eq!(saved.get(Part::Start), Style { material: Material::Acrylic, opacity: 0 });
        assert_eq!(saved.legacy_opacity(Part::Start), Some(58));
        // A tint chosen under version 2 stays, and the old value stays recoverable.
        saved.set(Part::Start, Style { material: Material::Acrylic, opacity: 20 });
        saved.save_to(&path).unwrap();
        let again = Document::load_from(&path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(again.get(Part::Start).opacity, 20);
        assert_eq!(again.legacy_opacity(Part::Start), Some(58));
    }

    #[test]
    fn a_version_2_file_keeps_its_acrylic_and_mica_tint() {
        let doc = Document::parse(
            br#"{"version":2,"start":{"material":"acrylic","opacity":20},"files":{"material":"mica","opacity":15}}"#,
        )
        .unwrap();
        assert_eq!(doc.get(Part::Start), Style { material: Material::Acrylic, opacity: 20 });
        assert_eq!(doc.get(Part::Files), Style { material: Material::Mica, opacity: 15 });
    }

    #[test]
    fn acrylic_and_mica_default_to_windows_material_untouched() {
        for part in Part::ALL {
            let style = part.defaults();
            if matches!(style.material, Material::Acrylic | Material::Mica) {
                assert_eq!(style.opacity, 0, "{part:?}");
            }
        }
        assert_eq!(Document::default().0["version"], 2);
        let mut doc = Document::default();
        let dir = std::env::temp_dir().join(format!("explorust-style-v2-{}", std::process::id()));
        let path = dir.join("style.json");
        doc.save_to(&path).unwrap();
        let saved = Document::load_from(&path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(saved.0["version"], 2);
    }

    #[test]
    fn mica_takes_the_tint_slider_too() {
        assert!(Material::Acrylic.can_tint());
        assert!(Material::Mica.can_tint());
        assert!(Material::Transparent.can_tint());
        assert!(!Material::Windows.can_tint());
        assert!(!Material::Oled.can_tint());
    }

    #[test]
    fn missing_or_unknown_material_uses_the_surface_default() {
        let doc = Document::parse(br#"{"start":{"material":"future"},"taskbar":{"opacity":-1}}"#)
            .unwrap();
        for part in Part::ALL {
            assert_eq!(doc.get(part), part.defaults());
        }
    }
}
