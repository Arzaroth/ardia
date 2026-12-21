use super::*;

impl SlotPlacement {
    pub(crate) fn is_visible(&self) -> bool {
        matches!(self, Self::Placed(_) | Self::Refresh)
    }

    pub(crate) fn retry_at(&self) -> Option<Instant> {
        match *self {
            Self::Pending {
                attempts, retry_at, ..
            } if attempts < PAGE_SLOT_ATTEMPTS => Some(retry_at),
            _ => None,
        }
    }

    pub(crate) fn needs_retry(&self) -> bool {
        self.retry_at().is_some()
    }

    pub(crate) fn try_update(
        &mut self,
        target: Option<SlotTarget>,
        now: Instant,
        apply: impl FnOnce(Option<Rect>) -> Result<(), EngineError>,
    ) -> Option<Result<(), EngineError>> {
        let (attempts, waits) = match self {
            Self::Hidden if target.is_none() => return None,
            Self::Placed(placed) if target.as_ref() == Some(placed) => return None,
            Self::Pending {
                target: pending,
                attempts,
                waits,
                retry_at,
            } if *pending == target => {
                if *attempts >= PAGE_SLOT_ATTEMPTS || now < *retry_at {
                    return None;
                }
                (*attempts, *waits)
            }
            _ => (0, 0),
        };
        let outcome = apply(target.as_ref().map(|target| target.frame));
        *self = match (&outcome, target) {
            (Ok(()), Some(placed)) => Self::Placed(placed),
            (Ok(()), None) => Self::Hidden,
            (Err(problem), _) if problem.is_gone() || is_still_opening(problem) => Self::Hidden,
            (Err(problem), target) if is_waiting_for_attach(problem) => Self::Pending {
                target,
                attempts,
                waits: waits.saturating_add(1),
                retry_at: now
                    + if waits < PAGE_SLOT_ATTACH_WAITS {
                        PAGE_SLOT_RETRY_DELAY
                    } else {
                        PAGE_SLOT_SLOW_ATTACH_DELAY
                    },
            },
            (Err(_), target) => Self::Pending {
                target,
                attempts: attempts.saturating_add(1),
                waits,
                retry_at: now + PAGE_SLOT_RETRY_DELAY,
            },
        };
        Some(outcome)
    }
}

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
                    assert_eq!(actual, next);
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
