use super::{ClosedLists, ClosedTab, PURGED_AFTER_MS};
use crate::model::Millis;

impl ClosedTab {
    pub fn sync_key(&self) -> Option<String> {
        let id = || self.tab_id.as_ref().map(|id| id.as_str().to_owned());
        self.pin_key.clone().or_else(id)
    }
}

impl ClosedLists {
    pub fn purge_week_old(&mut self, now: Millis) {
        let young = |closed_at: Millis| now - closed_at < PURGED_AFTER_MS;
        self.deleted_groups.retain(|c| young(c.closed_at));
        let aged_out = self.cleaned_tabs.iter().filter(|c| !young(c.closed_at));
        self.aged_out = aged_out
            .filter_map(|c| Some((c.tab.profile_id.clone(), c.sync_key()?)))
            .collect();
        self.cleaned_tabs.retain(|c| young(c.closed_at));
        for list in self.private_cleaned.values_mut() {
            list.retain(|c| young(c.closed_at));
        }
    }
}
