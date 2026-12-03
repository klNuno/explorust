//! Pure material decisions: which DWM route draws a surface's backdrop, the tint layer the
//! surface paints over it, and the solid fallback when Windows turns transparency off.
//!
//! One meaning for the opacity slider everywhere: the alpha of the theme tint the surface paints
//! in its premultiplied swap chain over the blurred (Acrylic) or wallpaper (Mica) backdrop.
//! 0 shows Windows' own material untouched, 100 is the solid tint.

use super::{Material, Part, Style};

/// How DWM draws the backdrop under the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// `DWMSBT_TRANSIENTWINDOW`: Windows' acrylic (blur, luminosity, tint, noise), its own
    /// solid fallback when transparency effects are off.
    SystemAcrylic,
    /// `DWMSBT_MAINWINDOW`: Mica, the wallpaper only, never what is behind.
    SystemMica,
    /// `ACCENT_ENABLE_TRANSPARENTGRADIENT`: the tint alone over what is behind, no blur. No
    /// system backdrop draws an unblurred see-through layer.
    AccentClear,
    /// No backdrop: the surface paints an opaque base.
    Solid,
}

/// The window kind a surface uses, as the route needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A shell popup (Start, Alt+Tab, menus, toast cards, the taskbar). Windows keeps its
    /// flyout material on while it is up, active or not: the binding keeps the frame active.
    Popup,
    /// A main window with a caption (Files). Mica turns into its solid colour while inactive,
    /// as File Explorer does.
    Framed,
}

/// What Windows says about transparency right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Env {
    pub dark: bool,
    /// Settings > Personalization > Colors > Transparency effects.
    pub transparency: bool,
    /// Energy saver on: Windows drops its materials for the solid colour.
    pub battery_saver: bool,
    /// High Contrast on (`SPI_GETHIGHCONTRAST`): the system window colour (`COLOR_WINDOW`),
    /// which every surface uses as an opaque fill, as Windows does.
    pub high_contrast: Option<(u8, u8, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub route: Route,
    /// Straight RGB of the layer the surface paints over the backdrop, and its alpha (0..1).
    pub base: (u8, u8, u8),
    pub alpha: f32,
    /// Keep the frame drawn active so DWM does not swap the material for its inactive colour.
    pub keep_active: bool,
    /// DWM dark mode for the backdrop (Mica's and acrylic's dark recipe).
    pub dark: bool,
    /// The accent policy's gradient alpha byte (Transparent), 0 for the other routes.
    pub accent: u8,
}

/// Windows 11's tint and solid colours for the shell's flyouts and Mica (WinUI's
/// `SolidBackgroundFillColorBase` and the acrylic base tint): #202020 dark, #F3F3F3 light.
pub const fn theme_base(dark: bool) -> (u8, u8, u8) {
    if dark { (0x20, 0x20, 0x20) } else { (0xF3, 0xF3, 0xF3) }
}

/// The opacity slider (0..100) as the alpha of the tint layer.
pub fn tint_alpha(opacity: u8) -> f32 {
    f32::from(opacity.min(100)) / 100.0
}

/// The opacity slider as the accent policy's gradient alpha byte (Transparent). Never 0: the
/// lowest byte is 1, the value explorust always sent before (a zero gradient is unchecked).
pub fn accent_alpha(opacity: u8) -> u8 {
    ((u32::from(opacity.min(100)) * 255 / 100) as u8).max(1)
}

/// The window kind of each surface.
pub const fn kind(part: Part) -> Kind {
    match part {
        Part::Files => Kind::Framed,
        _ => Kind::Popup,
    }
}

/// Whether a surface draws its dark recipe. The taskbar and toast cards follow the Windows
/// (system) theme and draw light text in the light theme; the other surfaces only have dark
/// text colours. Mica and OLED always use the dark recipe, which those surfaces' text follows.
pub const fn surface_dark(part: Part, material: Material, system_light: bool) -> bool {
    match (part, material) {
        (_, Material::Mica | Material::Oled) => true,
        (Part::Taskbar | Part::Notifications, _) => !system_light,
        _ => true,
    }
}

/// The plan once DWM answered for this window: a backdrop or accent call that failed turns
/// into the solid theme colour, so the surface never paints as if the material were there.
pub fn settle(plan: Plan, applied: bool) -> Plan {
    if applied || plan.route == Route::Solid {
        return plan;
    }
    Plan { route: Route::Solid, base: theme_base(plan.dark), alpha: 1.0, keep_active: false, accent: 0, ..plan }
}

/// The plan of a surface: its style in Windows' state, with the surface's own dark or light
/// recipe. One plan gives both the backdrop and the foreground's colours ([`Plan::dark`]).
pub fn resolve(part: Part, style: Style, env: Env) -> Plan {
    let env = Env { dark: surface_dark(part, style.material, !env.dark), ..env };
    plan(style.material, style.opacity, kind(part), env)
}

pub fn plan(material: Material, opacity: u8, kind: Kind, env: Env) -> Plan {
    let see_through = env.transparency && !env.battery_saver;
    let base = theme_base(env.dark);
    let keep_active = kind == Kind::Popup;
    let solid = |base| Plan { route: Route::Solid, base, alpha: 1.0, keep_active: false, dark: env.dark, accent: 0 };
    match material {
        _ if env.high_contrast.is_some() => solid(env.high_contrast.unwrap_or(base)),
        Material::Oled => solid((0, 0, 0)),
        _ if !see_through => solid(base),
        // Windows' own material for that surface, with nothing painted over it.
        Material::Windows => Plan {
            route: if kind == Kind::Framed { Route::SystemMica } else { Route::SystemAcrylic },
            base,
            alpha: 0.0,
            keep_active,
            dark: env.dark,
            accent: 0,
        },
        Material::Acrylic => Plan { route: Route::SystemAcrylic, base, alpha: tint_alpha(opacity), keep_active, dark: env.dark, accent: 0 },
        Material::Mica => Plan { route: Route::SystemMica, base, alpha: tint_alpha(opacity), keep_active, dark: env.dark, accent: 0 },
        // The accent policy paints the tint itself, the surface paints nothing.
        Material::Transparent => Plan {
            route: Route::AccentClear,
            base,
            alpha: 0.0,
            keep_active: false,
            dark: env.dark,
            accent: accent_alpha(opacity),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: Env = Env { dark: true, transparency: true, battery_saver: false, high_contrast: None };

    #[test]
    fn opacity_is_the_tint_alpha_over_the_backdrop() {
        assert_eq!(tint_alpha(0), 0.0);
        assert!((tint_alpha(58) - 0.58).abs() < 1e-6);
        assert_eq!(tint_alpha(100), 1.0);
        assert_eq!(tint_alpha(250), 1.0);
        assert_eq!(accent_alpha(0), 1);
        assert_eq!(accent_alpha(100), 255);
        for (m, route) in [(Material::Acrylic, Route::SystemAcrylic), (Material::Mica, Route::SystemMica)] {
            for o in [0u8, 58, 100] {
                let p = plan(m, o, Kind::Popup, DARK);
                assert_eq!((p.route, p.alpha, p.base), (route, tint_alpha(o), (0x20, 0x20, 0x20)));
            }
        }
    }

    #[test]
    fn acrylic_and_mica_use_dwm_system_backdrops_on_every_kind() {
        for kind in [Kind::Popup, Kind::Framed] {
            assert_eq!(plan(Material::Acrylic, 72, kind, DARK).route, Route::SystemAcrylic);
            assert_eq!(plan(Material::Mica, 72, kind, DARK).route, Route::SystemMica);
        }
        assert_eq!(plan(Material::Windows, 72, Kind::Popup, DARK).route, Route::SystemAcrylic);
        assert_eq!(plan(Material::Windows, 72, Kind::Framed, DARK).route, Route::SystemMica);
        assert_eq!(plan(Material::Windows, 72, Kind::Popup, DARK).alpha, 0.0);
        assert_eq!(plan(Material::Transparent, 72, Kind::Popup, DARK).route, Route::AccentClear);
    }

    #[test]
    fn popups_keep_their_material_while_inactive_and_main_windows_do_not() {
        assert!(plan(Material::Acrylic, 58, Kind::Popup, DARK).keep_active);
        assert!(plan(Material::Mica, 58, Kind::Popup, DARK).keep_active);
        assert!(!plan(Material::Mica, 58, Kind::Framed, DARK).keep_active);
    }

    #[test]
    fn transparency_off_or_energy_saver_gives_the_solid_theme_colour() {
        for env in [
            Env { transparency: false, ..DARK },
            Env { battery_saver: true, ..DARK },
        ] {
            for m in [Material::Windows, Material::Acrylic, Material::Mica, Material::Transparent] {
                let p = plan(m, 20, Kind::Popup, env);
                assert_eq!((p.route, p.base, p.alpha), (Route::Solid, (0x20, 0x20, 0x20), 1.0));
            }
        }
        let light = Env { dark: false, transparency: false, battery_saver: false, high_contrast: None };
        assert_eq!(plan(Material::Acrylic, 0, Kind::Framed, light).base, (0xF3, 0xF3, 0xF3));
        assert_eq!(plan(Material::Oled, 0, Kind::Popup, DARK).base, (0, 0, 0));
        assert_eq!(plan(Material::Oled, 0, Kind::Popup, DARK).alpha, 1.0);
    }

    #[test]
    fn only_the_taskbar_and_toasts_follow_a_light_system_theme() {
        assert!(!surface_dark(Part::Taskbar, Material::Acrylic, true));
        assert!(!surface_dark(Part::Notifications, Material::Windows, true));
        assert!(surface_dark(Part::Taskbar, Material::Mica, true));
        assert!(surface_dark(Part::Start, Material::Acrylic, true));
        assert!(surface_dark(Part::Taskbar, Material::Acrylic, false));
        assert_eq!(kind(Part::Files), Kind::Framed);
        assert_eq!(kind(Part::Start), Kind::Popup);
    }

    #[test]
    fn light_theme_tints_with_the_light_base() {
        let light = Env { dark: false, ..DARK };
        let p = plan(Material::Acrylic, 40, Kind::Popup, light);
        assert_eq!((p.base, p.dark), ((0xF3, 0xF3, 0xF3), false));
    }

    #[test]
    fn high_contrast_fills_every_surface_with_the_system_window_colour() {
        let hc = Env { high_contrast: Some((0, 0, 0x30)), ..DARK };
        for m in Material::ALL {
            for kind in [Kind::Popup, Kind::Framed] {
                let p = plan(m, 40, kind, hc);
                assert_eq!((p.route, p.base, p.alpha, p.accent), (Route::Solid, (0, 0, 0x30), 1.0, 0), "{m:?} {kind:?}");
            }
        }
    }

    #[test]
    fn a_failed_dwm_call_gives_the_solid_colour_instead_of_a_see_through_paint() {
        for m in [Material::Windows, Material::Acrylic, Material::Mica, Material::Transparent] {
            let p = settle(plan(m, 30, Kind::Popup, DARK), false);
            assert_eq!((p.route, p.base, p.alpha, p.accent), (Route::Solid, (0x20, 0x20, 0x20), 1.0, 0), "{m:?}");
        }
        let ok = plan(Material::Mica, 30, Kind::Framed, DARK);
        assert_eq!(settle(ok, true), ok);
        let oled = plan(Material::Oled, 0, Kind::Popup, DARK);
        assert_eq!(settle(oled, false), oled);
    }

    #[test]
    fn transparent_carries_its_accent_alpha_in_the_plan_and_never_zero() {
        let at = |o| plan(Material::Transparent, o, Kind::Popup, DARK).accent;
        assert_eq!(at(100), 255);
        assert_eq!(at(50), 127);
        // Alpha 0 in the gradient is the value the old code never sent: the lowest is 1.
        assert_eq!(at(0), 1);
        assert_eq!(plan(Material::Acrylic, 50, Kind::Popup, DARK).accent, 0);
    }

    #[test]
    fn an_open_toast_follows_a_theme_change_in_both_directions() {
        let acrylic = Style { material: Material::Acrylic, opacity: 0 };
        let light = Env { dark: false, ..DARK };
        let to_light = resolve(Part::Notifications, acrylic, light);
        assert_eq!((to_light.dark, to_light.base), (false, (0xF3, 0xF3, 0xF3)));
        let to_dark = resolve(Part::Notifications, acrylic, DARK);
        assert_eq!((to_dark.dark, to_dark.base), (true, (0x20, 0x20, 0x20)));
        // The solid fallback in the light theme: light base, dark text.
        let solid = resolve(Part::Notifications, acrylic, Env { transparency: false, ..light });
        assert_eq!((solid.route, solid.dark, solid.base), (Route::Solid, false, (0xF3, 0xF3, 0xF3)));
        // Mica keeps its dark recipe whatever the theme.
        assert!(resolve(Part::Notifications, Style { material: Material::Mica, opacity: 0 }, light).dark);
    }
}
