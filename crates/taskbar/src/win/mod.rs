//! The Windows side: the bar window and its message loop.

mod actions;
mod appbars;
mod app_resolver;
mod bar;
mod context;
mod embedded;
mod fullscreen;
mod jumplist;
mod log;
mod menu;
mod notification_state;
mod pin_changes;
mod pin_links;
mod pin_worker;
mod pin_order;
mod popup;
mod scene;
mod side;
mod status;
mod settings;
mod taskband;
mod task_lookup;
mod tasks;
mod thumbs;
mod trayhost;
mod tray_settings;
mod workarea;
mod winx;

pub use winx::set_dry_power;

pub fn run() {
    bar::run();
}
