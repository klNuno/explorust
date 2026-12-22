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

/// What a load brought: the apps, None when Windows' list could not be read, and the user's
/// picture, None without one.
pub(crate) struct Snapshot<Apps, Picture> {
    pub(crate) apps: Option<Apps>,
    pub(crate) picture: Option<Picture>,
}

impl<Apps, Picture> Snapshot<Apps, Picture> {
    /// This load over an earlier one that was not applied yet.
    pub(crate) fn supersede(self, pending: Option<Self>) -> Self {
        Self {
            apps: self.apps.or_else(|| pending.and_then(|prior| prior.apps)),
            picture: self.picture,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_after_a_load_requests_new_apps() {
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
    fn failed_catalog_load_keeps_pending_apps_and_uses_the_latest_picture() {
        let valid = Snapshot { apps: Some(("new app", 40)), picture: Some("old") };
        let failed = Snapshot { apps: None, picture: Some("new") };
        let pending = failed.supersede(Some(valid));
        assert_eq!(pending.apps, Some(("new app", 40)));
        assert_eq!(pending.picture, Some("new"));
    }
}
