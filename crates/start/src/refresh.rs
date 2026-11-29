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

pub(crate) struct Snapshot<Apps, Recents> {
    pub(crate) apps: Option<Apps>,
    pub(crate) recents: Recents,
}

impl<Apps, Recents> Snapshot<Apps, Recents> {
    pub(crate) fn supersede(self, pending: Option<Self>) -> Self {
        Self {
            apps: self.apps.or_else(|| pending.and_then(|prior| prior.apps)),
            recents: self.recents,
        }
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

    #[test]
    fn failed_catalog_load_keeps_pending_apps_and_uses_latest_recents() {
        let valid = Snapshot { apps: Some(("new app", 40)), recents: ["old recent"] };
        let failed = Snapshot { apps: None, recents: ["new recent"] };
        let pending = failed.supersede(Some(valid));
        assert_eq!(pending.apps, Some(("new app", 40)));
        assert_eq!(pending.recents, ["new recent"]);
    }
}
