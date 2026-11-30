//! Dismissals apply to one use of a recent document.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecentKey {
    pub link: String,
    pub modified: u64,
}

#[derive(Clone, Default)]
pub(crate) struct Dismissals(Vec<RecentKey>);

impl Dismissals {
    pub fn contains(&self, recent: &RecentKey) -> bool {
        self.0.iter().any(|item| item.modified == recent.modified && item.link.eq_ignore_ascii_case(&recent.link))
    }

    pub fn dismiss(&mut self, recent: RecentKey) {
        self.0.retain(|item| !item.link.eq_ignore_ascii_case(&recent.link));
        self.0.push(recent);
    }

    pub fn to_json(&self) -> String {
        let entries: Vec<_> = self.0.iter().map(|item| format!("{}:{}", item.modified, item.link)).collect();
        crate::model::pins_to_json(&entries)
    }

    pub fn from_json(json: &str) -> Option<Self> {
        let entries = crate::model::pins_from_json(json)?;
        Some(Self(entries.into_iter().filter_map(|entry| {
            let (modified, link) = entry.split_once(':')?;
            Some(RecentKey { link: link.to_owned(), modified: modified.parse().ok()? })
        }).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent(link: &str, modified: u64) -> RecentKey {
        RecentKey { link: link.into(), modified }
    }

    #[test]
    fn removing_one_recommendation_hides_it_until_its_next_use() {
        let mut hidden = Dismissals::default();
        hidden.dismiss(recent("C:\\Recent\\Plan.lnk", 10));
        assert!(hidden.contains(&recent("c:\\recent\\plan.lnk", 10)));
        assert!(!hidden.contains(&recent("C:\\Recent\\Budget.lnk", 10)));
        assert!(!hidden.contains(&recent("C:\\Recent\\Plan.lnk", 11)));
    }

    #[test]
    fn dismissals_survive_restart_with_windows_paths() {
        let file = recent("C:\\Recent\\Bilan été.lnk", 1_700_000_000_123_456_000);
        let mut hidden = Dismissals::default();
        hidden.dismiss(file.clone());
        let restored = Dismissals::from_json(&hidden.to_json()).unwrap();
        assert!(restored.contains(&file));
    }
}
