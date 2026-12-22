//! The moving values of the window, asked for by name while a frame is drawn: a knob, the bar of
//! the miniature sliding away, a page's scroll. Each follows its target with the springs of
//! explorust's other surfaces.

use render::motion::{SETTLE, Spring};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// The switch of an option row.
    Switch(u8),
    /// The lit segment of an option row: its left edge and its width.
    Segment(u8),
    SegmentWidth(u8),
    /// The tint slider making room for itself.
    Tint,
    Scroll,
    /// The height the page asks for, which the miniature leaves to it.
    Pane,
    /// The miniature: the desktop it has to show, the taskbar's parts, and the page's surface
    /// coming in.
    WorldWidth,
    WorldHeight,
    Align,
    Hide,
    Badges,
    Flash,
    Corner,
    Displays,
    Surface,
    JumpList,
    Wallpaper,
}

struct Value {
    spring: Spring,
    /// The last frame that asked for it.
    seen: u64,
}

/// The values of one window.
#[derive(Default)]
pub struct Motion {
    values: HashMap<Key, Value>,
    frame: u64,
    dt: f32,
    still: bool,
    moving: bool,
}

impl Motion {
    /// Starts a frame `dt` seconds after the previous one. `animate` off (Windows' "Animation
    /// effects"): every value goes to its target at once.
    pub fn begin(&mut self, dt: f32, animate: bool) {
        self.frame += 1;
        self.dt = dt;
        self.still = !animate;
        self.moving = false;
    }

    /// Where `key` is in this frame, on its way to `target`. A value nobody asked for in the
    /// previous frame starts at its target: a page that opens does not replay its switches.
    pub fn to(&mut self, key: Key, target: f32) -> f32 {
        let (frame, dt) = (self.frame, self.dt);
        let v = self.values.entry(key).or_insert(Value { spring: Spring::at(target), seen: frame });
        if self.still || v.seen + 1 < frame {
            v.spring.jump(target);
        }
        v.seen = frame;
        v.spring.to(target);
        self.moving |= v.spring.tick(dt, SETTLE);
        v.spring.value()
    }

    /// Puts `key` at `value`, from where the next frame moves it.
    pub fn set(&mut self, key: Key, value: f32) {
        self.values.insert(key, Value { spring: Spring::at(value), seen: self.frame });
    }

    /// Whether another frame is needed.
    pub fn moving(&self) -> bool {
        self.moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn settle(m: &mut Motion, key: Key, target: f32) -> usize {
        for n in 1..200 {
            m.begin(FRAME, true);
            m.to(key, target);
            if !m.moving() {
                return n;
            }
        }
        panic!("never at rest");
    }

    #[test]
    fn a_value_starts_at_rest_then_follows_its_target() {
        let mut m = Motion::default();
        m.begin(FRAME, true);
        assert_eq!(m.to(Key::Switch(1), 1.0), 1.0);
        assert!(!m.moving(), "the first frame does not animate");
        m.begin(FRAME, true);
        let v = m.to(Key::Switch(1), 0.0);
        assert!(v < 1.0 && v > 0.0 && m.moving());
        assert!(settle(&mut m, Key::Switch(1), 0.0) < 30, "at rest within half a second");
    }

    #[test]
    fn a_value_left_out_of_a_frame_does_not_replay() {
        let mut m = Motion::default();
        m.begin(FRAME, true);
        m.to(Key::Switch(1), 0.0);
        m.begin(FRAME, true);
        m.begin(FRAME, true);
        assert_eq!(m.to(Key::Switch(1), 1.0), 1.0);
        assert!(!m.moving());
    }

    #[test]
    fn without_animation_effects_everything_is_at_its_target() {
        let mut m = Motion::default();
        m.begin(FRAME, false);
        m.to(Key::Hide, 0.0);
        m.begin(FRAME, false);
        assert_eq!(m.to(Key::Hide, 1.0), 1.0);
        m.set(Key::Surface, 0.0);
        m.begin(FRAME, false);
        assert_eq!(m.to(Key::Surface, 1.0), 1.0);
        assert!(!m.moving());
    }

    #[test]
    fn a_value_put_somewhere_leaves_from_there() {
        let mut m = Motion::default();
        m.begin(FRAME, true);
        m.to(Key::Surface, 1.0);
        m.set(Key::Surface, 0.0);
        m.begin(FRAME, true);
        assert!(m.to(Key::Surface, 1.0) < 0.5);
        assert!(m.moving());
    }
}
