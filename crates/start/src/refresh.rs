/// Coalesces opens while one catalog request is in flight.
#[derive(Default)]
pub(crate) struct Refresh {
    busy: bool,
    queued: bool,
}

impl Refresh {
    /// Returns whether to start loading now.
    pub(crate) fn request(&mut self) -> bool {
        if self.busy {
            self.queued = true;
            return false;
        }
        self.busy = true;
        true
    }

    /// Returns whether another open needs a fresh snapshot.
    pub(crate) fn complete(&mut self) -> bool {
        self.busy = std::mem::take(&mut self.queued);
        self.busy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_after_a_load_requests_new_apps_and_recents() {
        let mut refresh = Refresh::default();
        assert!(refresh.request());
        assert!(!refresh.complete());
        assert!(refresh.request());
    }

    #[test]
    fn opens_during_a_load_schedule_one_more_snapshot() {
        let mut refresh = Refresh::default();
        assert!(refresh.request());
        assert!(!refresh.request());
        assert!(!refresh.request());
        assert!(refresh.complete());
        assert!(!refresh.complete());
    }
}
