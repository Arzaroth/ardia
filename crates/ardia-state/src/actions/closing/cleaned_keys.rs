use crate::actions::Tx;
use crate::closed::{ClosedLists, ClosedTab};
use crate::ids::{ProfileId, TabId, WindowId, is_own_id};
use crate::model::Millis;
use crate::state::{Persisted, ProfileMap};
use ardia_browsing_core::url::is_syncable_url;
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value};
use std::sync::Arc;

impl Tx<'_> {
    pub(super) fn push_cleaned(
        &mut self,
        private_window: Option<&WindowId>,
        entries: Vec<ClosedTab>,
    ) {
        if private_window.is_none() {
            let persisted = Arc::make_mut(&mut self.s.persisted);
            persisted.remember_cleaned(&self.s.profiles, &self.s.closed.cleaned_tabs);
            persisted.remember_cleaned(&self.s.profiles, &entries);
        }
        let now = self.now;
        self.closed_mut()
            .push_cleaned_batch(private_window, entries, now);
    }
}

impl ClosedTab {
    pub fn sync_key(&self) -> Option<&str> {
        self.pin_key
            .as_deref()
            .or_else(|| self.tab_id.as_ref().map(TabId::as_str))
    }
}

impl Persisted {
    fn remember_cleaned(&mut self, profiles: &ProfileMap, entries: &[ClosedTab]) {
        for entry in entries {
            let profile = &entry.tab.profile_id;
            if profiles.get(profile).is_some_and(|p| p.sync_tabs)
                && is_syncable_url(&entry.tab.url)
                && let Some(key) = entry.sync_key()
            {
                self.cleaned_keys
                    .entry(profile.clone())
                    .or_default()
                    .insert(key.to_owned());
            }
        }
    }

    pub(crate) fn load_cleaned(
        &mut self,
        profiles: &ProfileMap,
        closed: &mut ClosedLists,
        now: Millis,
    ) {
        self.cleaned_keys
            .retain(|profile, _| profiles.contains_key(profile));
        let listed = closed.cleaned_tabs.clone();
        closed.purge_week_old(now);
        closed
            .cleaned_tabs
            .retain(|c| !c.tab.profile_id.is_incognito());
        if closed.cleaned_tabs.len() < listed.len() {
            self.remember_cleaned(profiles, &listed);
        }
    }

    pub(crate) fn cleaned_keys_from(
        saved: Map<String, Value>,
    ) -> IndexMap<ProfileId, IndexSet<String>> {
        saved
            .into_iter()
            .filter(|(profile, _)| is_own_id(profile))
            .map(|(profile, keys)| {
                let keys = crate::json::strings(Some(&keys));
                (ProfileId::new(profile), keys.into_iter().collect())
            })
            .collect()
    }

    pub(crate) fn save_cleaned_keys(&self, out: &mut Map<String, Value>) {
        if !self.cleaned_keys.is_empty() {
            let keys = serde_json::to_value(&self.cleaned_keys).unwrap_or_default();
            out.insert("cleanedKeys".into(), keys);
        }
    }
}
