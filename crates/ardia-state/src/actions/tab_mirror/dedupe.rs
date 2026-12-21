use super::*;

fn keep_arrivals(mut x: Section, prev: &BrowserState, window: &WindowId) -> Section {
    let arrived = |i: &Item| {
        prev.tabs
            .get(&i.tab.id)
            .is_some_and(|was| was.window_id != *window)
    };
    let moved_in: HashSet<String> = x
        .items
        .iter()
        .filter(|i| arrived(i))
        .map(|i| i.tab.pin_key().to_owned())
        .collect();
    x.items
        .retain(|i| arrived(i) || !moved_in.contains(i.tab.pin_key()));
    x
}

impl Tx<'_> {
    pub(super) fn dedupe_lists(
        &mut self,
        prev: &BrowserState,
        groups_by_profile: &IndexMap<ProfileId, Vec<WindowId>>,
    ) -> HashSet<(ProfileId, WindowId)> {
        let mut deduplicated: HashSet<(ProfileId, WindowId)> = HashSet::new();
        for (profile, ids) in groups_by_profile {
            for id in ids {
                let Some(w) = self.s.windows.get(id).cloned() else {
                    continue;
                };
                let x = list_section(self.s, &w, profile);
                if has_duplicates(&x) {
                    deduplicated.insert((profile.clone(), id.clone()));
                    let x = keep_arrivals(x, prev, id);
                    let spec = union(std::slice::from_ref(&x), false);
                    self.conform_list(id, profile, &spec, Leaving::KeepPages, None);
                }
            }
        }
        deduplicated
    }
}
