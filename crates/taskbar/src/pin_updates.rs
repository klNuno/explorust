pub struct PinUpdates<T> {
    generation: u64,
    pending: Vec<T>,
}

impl<T> Default for PinUpdates<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            pending: Vec::new(),
        }
    }
}

impl<T> PinUpdates<T> {
    pub fn publish_snapshot(&mut self, snapshot: T) -> u64 {
        self.generation += 1;
        // Every observed snapshot can prove that a pin was removed.
        self.pending.push(snapshot);
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    pub fn publish(&mut self, generation: u64, update: T) -> bool {
        if !self.is_current(generation) {
            return false;
        }
        self.pending.push(update);
        true
    }

    pub fn take(&mut self) -> Vec<T> {
        std::mem::take(&mut self.pending)
    }

    #[cfg(all(test, target_os = "windows"))]
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.pending.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_pins::NativePins;

    #[test]
    fn a_queued_native_removal_survives_the_next_snapshot() {
        let edge = vec![1];
        let calculator = vec![2];
        let mut native = NativePins::default();
        native.replace(vec![edge.clone(), calculator.clone()]);
        native.hide(0, "edge".into());

        let mut updates = PinUpdates::default();
        let retired = updates.publish_snapshot(vec![calculator.clone()]);
        let current = updates.publish_snapshot(vec![calculator.clone(), edge]);
        assert!(!updates.publish(retired, vec![]));
        assert!(updates.is_current(current));
        for list in updates.take() {
            native.replace(list);
        }
        assert!(!native.hides(1, "edge"));
    }
}
