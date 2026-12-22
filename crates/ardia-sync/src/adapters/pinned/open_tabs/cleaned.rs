use std::collections::HashSet;
use std::sync::Arc;

use ardia_state::sync_engine::scope::ScopeState;
use ardia_state::{BrowserState, ProfileId};

use super::{OPEN_TAB, local_open_tabs};

pub fn cleaned_up_here(s: &BrowserState, profile: &ProfileId) -> HashSet<String> {
    let mut keys = listed(s, profile);
    keys.extend(remembered(s, profile).cloned());
    keys
}

pub(super) fn not_adoptable(
    s: &BrowserState,
    profile: &ProfileId,
    mut excluded: HashSet<String>,
) -> HashSet<String> {
    let listed = listed(s, profile);
    let dropped = remembered(s, profile).filter(|key| !listed.contains(*key));
    excluded.extend(dropped.cloned());
    excluded
}

pub(super) fn without_returned_keys(
    s: &BrowserState,
    profile: &ProfileId,
    state: &ScopeState,
) -> Option<BrowserState> {
    let held = local_open_tabs(s, profile).held;
    let returned = |key: &String| {
        held.contains(key)
            || state
                .records
                .get(&format!("{OPEN_TAB}{key}"))
                .is_some_and(|r| r.v.is_null())
    };
    if !remembered(s, profile).any(returned) {
        return None;
    }
    let mut next = s.clone();
    if let Some(keys) = Arc::make_mut(&mut next.persisted)
        .cleaned_keys
        .get_mut(profile)
    {
        keys.retain(|key| !returned(key));
    }
    Some(next)
}

fn remembered<'a>(s: &'a BrowserState, profile: &ProfileId) -> impl Iterator<Item = &'a String> {
    s.persisted.cleaned_keys.get(profile).into_iter().flatten()
}

fn listed(s: &BrowserState, profile: &ProfileId) -> HashSet<String> {
    s.closed
        .cleaned_tabs
        .iter()
        .filter(|c| c.tab.profile_id == *profile)
        .filter_map(|c| c.sync_key().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use ardia_state::sync_engine::scope::SyncRecord;
    use ardia_state::tabs::Tab;
    use ardia_state::{TabId, WindowId};
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_cleaned_key_is_forgotten_only_once_the_tab_is_back_or_its_record_is_deleted() {
        let profile = ProfileId::default_profile();
        let mut s = BrowserState::default();
        let held = Tab::new(
            TabId::new("held"),
            WindowId::new("window"),
            profile.clone(),
            "https://a.test/",
            1,
        );
        Arc::make_mut(&mut s.tabs).insert(held.id.clone(), Arc::new(held));
        let keys = ["held", "deleted", "live", "not-loaded"];
        Arc::make_mut(&mut s.persisted).cleaned_keys.insert(
            profile.clone(),
            keys.map(str::to_owned).into_iter().collect(),
        );
        let mut state = ScopeState::default();
        for (key, v) in [("deleted", Value::Null), ("live", json!({}))] {
            let record = SyncRecord {
                h: "1".into(),
                v,
                o: ("other".into(), 1),
            };
            state.records.insert(format!("{OPEN_TAB}{key}"), record);
        }
        let next = without_returned_keys(&s, &profile, &state).unwrap();
        let left: Vec<&String> = remembered(&next, &profile).collect();
        assert_eq!(left, ["live", "not-loaded"]);
        assert!(without_returned_keys(&next, &profile, &state).is_none());
    }
}
