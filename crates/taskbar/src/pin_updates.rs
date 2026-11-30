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
        // The bar remaps its slots and focus through the snapshots in order.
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
    #[test]
    fn snapshots_stay_ordered_and_old_workers_cannot_add_updates() {
        let mut updates = PinUpdates::default();
        let removed = vec![2];
        let restored = vec![2, 1];
        let retired = updates.publish_snapshot(removed.clone());
        let current = updates.publish_snapshot(restored.clone());
        assert!(!updates.publish(retired, vec![]));
        assert!(updates.is_current(current));
        assert_eq!(updates.take(), [removed, restored]);
    }
}
