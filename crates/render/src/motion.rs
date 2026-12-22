//! Motion of explorust's own surfaces: critically damped springs, so a target that changes
//! mid-flight bends the movement instead of restarting it, and the highlight that glides from one
//! item to the next. Pure: the caller gives the time since its last frame.

/// How fast a highlight or a scroll follows its target, in 1/s: 95 % of the way in 170 ms.
pub const FOLLOW: f32 = 28.0;
/// How fast an item grows, fades and settles.
pub const SETTLE: f32 = 34.0;
/// Under this distance (DIPs, or a fraction of one for opacity) a spring is at rest.
const REST: f32 = 0.02;
/// The longest step one frame may take, in seconds: after a stall the movement goes on from where
/// it was instead of jumping to its end.
const MAX_STEP: f32 = 0.034;

/// One value on its way to a target.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
}

impl Spring {
    pub const fn at(value: f32) -> Self {
        Self { value, velocity: 0.0, target: value }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Moves toward `target` from here, at the current speed.
    pub fn to(&mut self, target: f32) {
        self.target = target;
    }

    /// Goes to `value` at once.
    pub fn jump(&mut self, value: f32) {
        *self = Self::at(value);
    }

    /// Moves the value and its target together, as when the content under it scrolls.
    pub fn shift(&mut self, by: f32) {
        self.value += by;
        self.target += by;
    }

    pub fn moving(&self) -> bool {
        self.value != self.target || self.velocity != 0.0
    }

    /// One frame of `dt` seconds; false once at rest. The exact solution of a critically damped
    /// spring, so the path does not depend on the frame rate.
    pub fn tick(&mut self, dt: f32, speed: f32) -> bool {
        if !self.moving() {
            return false;
        }
        let dt = dt.clamp(0.0, MAX_STEP);
        let from = self.value - self.target;
        let pull = self.velocity + speed * from;
        let decay = (-speed * dt).exp();
        self.value = self.target + (from + pull * dt) * decay;
        self.velocity = (self.velocity - speed * pull * dt) * decay;
        if (self.value - self.target).abs() < REST && self.velocity.abs() < REST * speed {
            self.jump(self.target);
        }
        self.moving()
    }
}

/// A box in DIPs: left, top, width, height.
pub type Frame = [f32; 4];

/// The one highlight of a surface. It glides to the item under the pointer or the keyboard, and
/// fades in place when it first appears or when nothing is selected any more.
#[derive(Clone, Debug, Default)]
pub struct Glide {
    edges: [Spring; 4],
    opacity: Spring,
    on: bool,
}

impl Glide {
    /// Selects `item`. The highlight appears on its first item, and glides to the next ones.
    pub fn to(&mut self, item: Option<Frame>) {
        self.on = item.is_some();
        self.opacity.to(if self.on { 1.0 } else { 0.0 });
        let Some(item) = item else { return };
        let hidden = self.opacity.value() <= REST;
        for (edge, target) in self.edges.iter_mut().zip(item) {
            if hidden {
                edge.jump(target);
            } else {
                edge.to(target);
            }
        }
    }

    /// Goes to the current item at once (the surface opens, or Windows' animations are off).
    pub fn settle(&mut self) {
        for spring in self.edges.iter_mut().chain([&mut self.opacity]) {
            let target = spring.target();
            spring.jump(target);
        }
    }

    /// The items moved under the highlight by (`dx`, `dy`): it moves with them.
    pub fn shift(&mut self, dx: f32, dy: f32) {
        self.edges[0].shift(dx);
        self.edges[1].shift(dy);
    }

    /// One frame of `dt` seconds; false once at rest.
    pub fn tick(&mut self, dt: f32) -> bool {
        let mut moving = self.opacity.tick(dt, SETTLE);
        for edge in &mut self.edges {
            moving |= edge.tick(dt, FOLLOW);
        }
        moving
    }

    pub fn moving(&self) -> bool {
        self.opacity.moving() || self.edges.iter().any(Spring::moving)
    }

    /// Where to draw it and how opaque, None while hidden.
    pub fn shown(&self) -> Option<(Frame, f32)> {
        let opacity = self.opacity.value().clamp(0.0, 1.0);
        (opacity > 0.0).then(|| (self.edges.map(|e| e.value()), opacity))
    }

    /// How much the highlight covers `item`, 0 to 1: an item grows as the highlight reaches it.
    pub fn over(&self, item: Frame) -> f32 {
        let Some((at, opacity)) = self.shown() else { return 0.0 };
        let near = |side: usize| {
            let size = item[side + 2].max(1.0);
            let distance = (at[side] + at[side + 2] / 2.0 - item[side] - item[side + 2] / 2.0).abs();
            (1.0 - distance / size).clamp(0.0, 1.0)
        };
        near(0) * near(1) * opacity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Frame = [0.0, 0.0, 100.0, 80.0];
    const B: Frame = [300.0, 0.0, 100.0, 80.0];

    fn run(glide: &mut Glide, seconds: f32, hz: f32) {
        for _ in 0..(seconds * hz).round() as usize {
            glide.tick(1.0 / hz);
        }
    }

    fn left(glide: &Glide) -> f32 {
        glide.shown().unwrap().0[0]
    }

    #[test]
    fn the_path_is_the_same_at_60_and_240_hz() {
        let at = |hz: f32| {
            let mut s = Spring::at(0.0);
            s.to(100.0);
            for _ in 0..(0.05 * hz) as usize {
                s.tick(1.0 / hz, FOLLOW);
            }
            s.value()
        };
        assert!((at(60.0) - at(240.0)).abs() < 0.5, "{} at 60 Hz, {} at 240 Hz", at(60.0), at(240.0));
    }

    #[test]
    fn it_arrives_without_passing_its_target() {
        let mut s = Spring::at(0.0);
        s.to(100.0);
        let mut last = 0.0;
        let mut frames = 0;
        while s.tick(1.0 / 165.0, FOLLOW) {
            assert!(s.value() >= last && s.value() <= 100.0);
            last = s.value();
            frames += 1;
            assert!(frames < 165, "still moving after a second");
        }
        assert_eq!(s.value(), 100.0);
    }

    #[test]
    fn the_first_item_is_highlighted_in_place_and_the_next_one_reached_by_gliding() {
        let mut g = Glide::default();
        assert_eq!(g.shown(), None);
        g.to(Some(B));
        g.tick(0.01);
        assert_eq!(left(&g), 300.0, "it slid in from elsewhere");
        run(&mut g, 1.0, 165.0);
        assert!(!g.moving());
        g.to(Some(A));
        run(&mut g, 0.05, 165.0);
        assert!(left(&g) > 0.0 && left(&g) < 300.0);
        run(&mut g, 1.0, 165.0);
        assert_eq!(g.shown(), Some((A, 1.0)));
    }

    #[test]
    fn it_fades_where_it_is_when_nothing_is_selected() {
        let mut g = Glide::default();
        g.to(Some(A));
        g.settle();
        assert_eq!(g.shown(), Some((A, 1.0)));
        g.to(None);
        g.tick(0.02);
        let (at, opacity) = g.shown().unwrap();
        assert_eq!(at, A);
        assert!(opacity < 1.0);
        run(&mut g, 1.0, 165.0);
        assert_eq!(g.shown(), None);
    }

    #[test]
    fn scrolled_content_takes_the_highlight_with_it() {
        let mut g = Glide::default();
        g.to(Some(A));
        g.settle();
        g.shift(0.0, -40.0);
        assert_eq!(g.shown().unwrap().0[1], -40.0);
        assert!(!g.moving());
    }

    #[test]
    fn an_item_grows_as_the_highlight_reaches_it() {
        let mut g = Glide::default();
        g.to(Some(A));
        g.settle();
        assert_eq!((g.over(A), g.over(B)), (1.0, 0.0));
        g.to(Some(B));
        let mut last = 0.0;
        while g.tick(1.0 / 165.0) {
            assert!(g.over(B) >= last);
            last = g.over(B);
        }
        assert_eq!((g.over(A), g.over(B)), (0.0, 1.0));
    }

    #[test]
    fn a_stall_does_not_make_it_jump() {
        let mut s = Spring::at(0.0);
        s.to(100.0);
        s.tick(5.0, FOLLOW);
        assert!(s.value() < 60.0, "jumped to {}", s.value());
    }
}
