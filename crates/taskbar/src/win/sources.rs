//! The quick settings' live sources: the status watch (network, battery, volume through COM) and
//! the speaker's volume wheel. Held by the bar, not by the right side: their COM calls dispatch
//! incoming sent messages, and a tray call that arrives then must find the side free
//! (`lent::refresh`), so it is answered.

use super::status::{Status, Watch};
use windows::Win32::Foundation::HWND;

pub struct Sources {
    watch: Watch,
    wheel: crate::volume::Wheel,
}

impl Sources {
    pub fn new(hwnd: HWND, status_msg: u32, output_msg: u32) -> Sources {
        Sources { watch: Watch::new(hwnd, status_msg, output_msg), wheel: Default::default() }
    }

    /// The current status.
    pub fn read(&self) -> Status {
        self.watch.read()
    }

    pub fn read_volume(&self) -> Option<(f32, bool)> {
        self.watch.read_volume()
    }

    pub fn read_net(&self) -> super::status::Net {
        self.watch.read_net()
    }

    pub fn read_battery(&self) -> Option<(u8, bool)> {
        self.watch.read_battery()
    }

    pub fn output_changed(&mut self) {
        self.wheel = Default::default();
        if let Some(audio) = self.watch.audio.as_mut() {
            audio.rebind();
        }
    }

    pub fn volume_wheel(&mut self, delta: i16) {
        let steps = self.wheel.push(delta);
        if steps != 0 && let Some(audio) = self.watch.audio.as_ref() {
            audio.step(steps);
        }
    }

    /// A volume key the foreground app left to the shell. False with no audio watch.
    pub fn volume_key(&self, key: crate::appcommand::Volume) -> bool {
        let audio = self.watch.audio.as_ref();
        audio.inspect(|audio| audio.key(key)).is_some()
    }
}
