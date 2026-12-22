use super::*;

impl AppCoordinator {
    pub(crate) fn check_loaded_page(&self, tab: &TabId, engine_tab: EngineTabId) {
        let Some(missing) = crate::host_window::PAGE_MISSING else {
            return;
        };
        let (window, frame) = {
            let bridge = self.bridge.lock();
            let Some(window) = bridge.tab_home(tab) else {
                return;
            };
            let Some(SlotPlacement::Placed(target)) = bridge
                .placed_slots
                .get(window)
                .and_then(|slots| slots.get(&engine_tab))
            else {
                return;
            };
            if !target.holes.is_empty() {
                return;
            }
            (window.clone(), target.frame)
        };
        if !missing(self, &window, frame) {
            return;
        }
        let mut bridge = self.bridge.lock();
        if let Some(placement) = bridge
            .placed_slots
            .get_mut(&window)
            .and_then(|slots| slots.get_mut(&engine_tab))
            && matches!(placement, SlotPlacement::Placed(target) if target.frame == frame && target.holes.is_empty())
        {
            *placement = SlotPlacement::Refresh;
            drop(bridge);
            self.mark_dirty();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_slot_refresh_applies_the_latest_target_once_even_if_unchanged_or_hidden() {
        let frame = Rect::new(240.0, 45.0, 700.0, 560.0);
        let now = Instant::now();
        for next in [Some(frame), None] {
            let mut placement = SlotPlacement::Refresh;
            assert!(placement.is_visible());
            assert_eq!(
                placement.try_update(next.map(Into::into), now, |actual| {
                    assert_eq!(actual.map(|target| target.frame), next);
                    Ok(())
                }),
                Some(Ok(()))
            );
            assert_eq!(placement.is_visible(), next.is_some());
            assert_eq!(
                placement.try_update(next.map(Into::into), now, |_| unreachable!()),
                None
            );
        }
    }
}
