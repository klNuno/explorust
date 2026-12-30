//! The Windows side: the bar window and its message loop.

mod actions;
mod appbars;
mod app_resolver;
mod audio;
mod bar;
mod context;
mod drops;
mod embedded;
mod focus_back;
mod fullscreen;
mod icon_worker;
mod input_switch;
mod input_switch_band;
mod shell_displays;
mod shell_view;
mod xaml_app;
mod jumplist;
mod log;
mod media_keys;
mod menu;
mod notification_state;
mod own_icon;
mod peek;
mod pin_changes;
mod pin_links;
mod pin_worker;
mod pin_order;
mod popup;
mod presence;
mod proto;
mod scene;
mod side;
mod sources;
mod status;
mod settings;
pub(crate) mod smooth;
mod taskband;
mod task_lookup;
mod tasks;
mod thumbs;
mod tips;
mod trayhost;
mod tray_settings;
mod window_icon;
mod workarea;
mod winx;

pub use winx::set_dry_power;

pub fn run() {
    bar::run();
}
