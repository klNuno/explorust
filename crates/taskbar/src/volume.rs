//! A mouse wheel can send fractions of a notch, especially on a touchpad.

const NOTCH: i32 = 120;
const STEP: f32 = 0.02;

#[derive(Default)]
pub(crate) struct Wheel(i32);

impl Wheel {
    pub(crate) fn push(&mut self, delta: i16) -> i32 {
        let total = self.0 + i32::from(delta);
        self.0 = total % NOTCH;
        total / NOTCH
    }
}

pub(crate) fn adjust(level: f32, notches: i32) -> f32 {
    (level + STEP * notches as f32).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_accumulates_fine_input_and_clamps_the_output() {
        let mut wheel = Wheel::default();
        assert_eq!(wheel.push(60), 0);
        assert_eq!(wheel.push(60), 1);
        assert_eq!(wheel.push(-300), -2);
        assert_eq!(wheel.push(60), 0);
        assert_eq!(wheel.push(-120), -1);
        assert!((adjust(0.5, 1) - 0.52).abs() < f32::EPSILON);
        assert_eq!(adjust(0.99, 2), 1.0);
        assert_eq!(adjust(0.01, -1), 0.0);
    }
}
