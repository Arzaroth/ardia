use super::super::pin_mirror::{is_regular, pinned_section};
use super::*;

impl Tx<'_> {
    fn list_pins_of(&mut self, source: &WindowId, window: &WindowId, profile: &ProfileId) {
        if let Some(w) = self.s.windows.get(source).cloned() {
            let pins = pinned_section(self.s, &w, profile);
            let _ = self.conform(window, profile, &pins);
        }
    }

    pub(in crate::actions) fn landing_before(
        &self,
        tabs: &[TabId],
        window: &WindowId,
        index: usize,
    ) -> Option<TabId> {
        let moving: HashSet<(&ProfileId, &str)> = tabs
            .iter()
            .filter(|id| self.s.in_pinned_container(id.as_str()))
            .filter_map(|id| self.s.tabs.get(id))
            .map(|t| (&t.profile_id, t.pin_key()))
            .collect();
        let w = self.s.windows.get(window)?;
        let from_index = w.tab_ids.iter().skip(index);
        from_index
            .filter_map(|id| self.s.tabs.get(id))
            .find(|t| !moving.contains(&(&t.profile_id, t.pin_key())))
            .map(|t| t.id.clone())
    }

    pub(in crate::actions) fn leave_splits(&mut self, id: &TabId, gone: &HashSet<TabId>) {
        let (mut carried, dissolved) = self.detach_from_splits(gone);
        if let Some(origin) = carried.shift_remove(id) {
            self.restore_origin_pin(id, &origin);
        }
        self.restore_dissolved_origins(dissolved);
    }

    pub(in crate::actions) fn place_pins(
        &mut self,
        pins: &[TabId],
        window: &WindowId,
        before: Option<&TabId>,
    ) -> Result<(), ActionError> {
        let profile_of = |id: &TabId| self.s.tabs.get(id).map(|t| &t.profile_id);
        let beside = pins
            .first()
            .zip(before)
            .is_some_and(|(pin, next)| profile_of(pin) == profile_of(next));
        if beside {
            self.move_tabs(pins, window, before)?;
        }
        Ok(())
    }

    pub(in crate::actions) fn move_pin(
        &mut self,
        id: &TabId,
        window: &WindowId,
    ) -> Result<Option<TabId>, ActionError> {
        let tab = self.require_listed_tab(id)?;
        let source = self.require_window(&tab.window_id)?;
        let regular = is_regular(Some(&source)) && is_regular(self.s.windows.get(window));
        if !regular || !self.s.in_pinned_container(id.as_str()) {
            return Ok(None);
        }
        if self.mirrored_copy(window, &tab).is_none() {
            self.list_pins_of(&source.id, window, &tab.profile_id);
        }
        let Some(copy) = self.mirrored_copy(window, &tab) else {
            return Ok(None);
        };
        let gone = HashSet::from([id.clone()]);
        self.settle_peeks(&gone);
        if self.s.split_of(copy.as_str()).is_none() {
            self.leave_splits(id, &gone);
            if !self.s.in_pinned_container(id.as_str()) {
                return Ok(None);
            }
        }
        let next = (source.active_tab_ids.get(&tab.profile_id) == Some(id))
            .then(|| self.successor(&source, &tab.profile_id, id, &gone))
            .flatten();
        let has_page = |id: &TabId| self.s.tabs.get(id).is_some_and(|t| t.page.has_page());
        let into_split = self.s.split_of(copy.as_str()).is_some();
        if into_split && has_page(id) && !has_page(&copy) {
            self.swap_places(id, &copy);
            self.activate(id);
        } else {
            self.activate(&copy);
        }
        let landed = self.s.windows[window].active_tab_ids[&tab.profile_id].clone();
        if source.tab_ids == [id.clone()] {
            self.close_window(&source.id, false);
        } else if let Some(next) = next
            && let Some(w) = self.window_mut(&source.id)
        {
            w.active_tab_ids.insert(tab.profile_id.clone(), next);
        }
        Ok(Some(landed))
    }
}
