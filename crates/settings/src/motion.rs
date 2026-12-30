//! The moving values of the window, asked for by name while a frame is drawn: a knob, the bar of
//! the miniature sliding away, a page's scroll. Each follows its target with the springs of
//! explorust's other surfaces.

use crate::view::Action;
use render::motion::{SETTLE, Spring};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// The close-up on explorust's icon.
    Near,
    /// The light under a control, which stays a moment after the pointer.
    Lit(Action),
    /// How far Smooth covers a page of the list, and the page shown; the ink one of their items
    /// takes back under the pointer or the keyboard.
    Covered(u8),
    Cover,
    Ink(Action),
    /// The page shown and the material chosen, sliding from one to the other.
    Page,
    Tile,
    /// A dot of the welcome.
    Dot(u8),
    /// The update's bar.
    Progress,
    /// A key of the way out, held.
    Held(u8),
    /// The four of them were heard.
    Heard,
}

struct Value {
    key: Key,
    spring: Spring,
    /// The last frame that asked for it.
    seen: u64,
}

/// The values of one window.
#[derive(Default)]
pub struct Motion {
    /// A few dozen: looked through, not hashed.
    values: Vec<Value>,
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
        let still = self.still;
        let v = self.value(key, target);
        if still || v.seen + 1 < frame {
            v.spring.jump(target);
        }
        v.seen = frame;
        v.spring.to(target);
        let moving = v.spring.tick(dt, SETTLE);
        let at = v.spring.value();
        self.moving |= moving;
        at
    }

    /// Like [`Motion::to`], but there at once when it rises: what answers the pointer or a key does
    /// not wait for a spring, only its end is smooth.
    pub fn lit(&mut self, key: Key, on: bool) -> f32 {
        if on {
            self.set(key, 1.0);
            return 1.0;
        }
        self.to(key, 0.0)
    }

    /// Puts `key` at `value`, from where the next frame moves it.
    pub fn set(&mut self, key: Key, value: f32) {
        let frame = self.frame;
        let v = self.value(key, value);
        v.spring.jump(value);
        v.seen = frame;
    }

    /// The value of `key`, at `start` when it is new.
    fn value(&mut self, key: Key, start: f32) -> &mut Value {
        let i = self.values.iter().position(|v| v.key == key).unwrap_or_else(|| {
            self.values.push(Value { key, spring: Spring::at(start), seen: self.frame });
            self.values.len() - 1
        });
        &mut self.values[i]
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
    fn a_light_comes_on_in_the_first_frame_and_goes_out_slowly() {
        let mut m = Motion::default();
        m.begin(FRAME, true);
        assert_eq!(m.lit(Key::Held(1), false), 0.0);
        m.begin(FRAME, true);
        assert_eq!(m.lit(Key::Held(1), true), 1.0);
        assert!(!m.moving(), "nothing to draw again while it is held");
        m.begin(FRAME, true);
        assert!(m.lit(Key::Held(1), false) > 0.5 && m.moving());
        assert!(settle(&mut m, Key::Held(1), 0.0) < 30);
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
