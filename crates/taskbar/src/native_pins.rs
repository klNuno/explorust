use std::collections::HashMap;

#[derive(Default)]
pub struct NativePins {
    pidls: Vec<Vec<u8>>,
    hidden: HashMap<String, Vec<u8>>,
}

impl NativePins {
    pub fn replace(&mut self, pidls: Vec<Vec<u8>>) {
        self.observe(&pidls);
        self.pidls = pidls;
    }

    pub fn pidls(&self) -> &[Vec<u8>] {
        &self.pidls
    }

    pub fn observe(&mut self, pidls: &[Vec<u8>]) {
        // A missing native record ends the session override, even before identities resolve.
        self.hidden.retain(|_, pidl| pidls.contains(pidl));
    }

    pub fn hide(&mut self, source: usize, key: String) {
        if let Some(pidl) = self.pidls.get(source) {
            self.hidden.insert(key, pidl.clone());
        }
    }

    pub fn unhide(&mut self, key: &str) {
        self.hidden.remove(key);
    }

    pub fn hides(&self, source: usize, key: &str) -> bool {
        // Keep a hidden pin out of the model while its placeholder is still anonymous.
        self.hidden.contains_key(key)
            || self
                .pidls
                .get(source)
                .is_some_and(|pidl| self.hidden.values().any(|hidden| hidden == pidl))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_native_removal_clears_a_session_unpin() {
        let edge = vec![1];
        let calculator = vec![2];
        let notes = vec![3];
        let mut native = NativePins::default();
        native.replace(vec![edge.clone(), calculator.clone()]);
        native.hide(0, "edge".into());
        native.hide(1, "calculator".into());

        native.replace(vec![notes, calculator.clone(), edge.clone()]);
        assert_eq!(native.pidls()[2], edge);
        assert!(!native.hides(0, "notes"));
        assert!(native.hides(2, "\0pin2"));
        assert!(native.hides(2, "edge"));
        assert!(native.hides(1, "calculator"));

        native.replace(vec![calculator.clone()]);
        native.replace(vec![calculator, edge]);
        assert!(!native.hides(1, "edge"));
        assert!(native.hides(0, "calculator"));
        native.unhide("calculator");
        assert!(!native.hides(0, "calculator"));
    }
}
