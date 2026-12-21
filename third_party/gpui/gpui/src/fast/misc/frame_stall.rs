use std::time::{Duration, Instant};

pub(crate) const STALL_FRAMES: u32 = 8;
pub(crate) const STALL_FLOOR: Duration = Duration::from_millis(250);
pub(crate) const RECOVERY_GAP: Duration = Duration::from_secs(2);

pub(crate) fn threshold(refresh_interval: Option<Duration>) -> Duration {
    refresh_interval
        .map_or(STALL_FLOOR, |interval| interval * STALL_FRAMES)
        .max(STALL_FLOOR)
}

#[derive(Default)]
pub(crate) struct FrameStall {
    watching: Option<(u64, Instant)>,
    recovered_epoch: Option<u64>,
    last_recovery: Option<Instant>,
}

impl FrameStall {
    pub(crate) fn recovery_due(
        &mut self,
        owed: Option<u64>,
        now: Instant,
        threshold: Duration,
    ) -> bool {
        let Some(epoch) = owed else {
            self.watching = None;
            return false;
        };
        let since = match self.watching {
            Some((watched, since)) if watched == epoch => since,
            _ => {
                self.watching = Some((epoch, now));
                now
            }
        };
        self.recovered_epoch != Some(epoch)
            && now.saturating_duration_since(since) >= threshold
            && self
                .last_recovery
                .is_none_or(|last| now.saturating_duration_since(last) >= RECOVERY_GAP)
    }

    pub(crate) fn recovered(&mut self, owed: Option<u64>, now: Instant) {
        self.recovered_epoch = owed;
        self.last_recovery = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn the_threshold_is_a_few_refreshes_and_never_below_the_floor() {
        assert_eq!(threshold(None), STALL_FLOOR);
        assert_eq!(
            threshold(Some(Duration::from_secs_f64(1. / 120.))),
            STALL_FLOOR
        );
        assert_eq!(threshold(Some(Duration::from_millis(50))), 400 * MS);
    }

    #[test]
    fn a_window_that_keeps_drawing_while_typed_into_never_recovers() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        for key in 0..400u64 {
            let now = start + MS * (key as u32 * 120);
            assert!(!stall.recovery_due(Some(key), now, 250 * MS));
            assert!(!stall.recovery_due(None, now + 8 * MS, 250 * MS));
        }
    }

    #[test]
    fn a_dirty_window_fed_input_recovers_once_per_stall() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        let epoch = Some(7);
        assert!(!stall.recovery_due(epoch, start, 250 * MS));
        assert!(!stall.recovery_due(epoch, start + 249 * MS, 250 * MS));
        assert!(stall.recovery_due(epoch, start + 250 * MS, 250 * MS));
        stall.recovered(epoch, start + 250 * MS);
        for later in [300, 3_000, 30_000] {
            assert!(
                !stall.recovery_due(epoch, start + MS * later, 250 * MS),
                "the same stall is never restarted twice"
            );
        }
    }

    #[test]
    fn a_refused_recovery_stays_due() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        assert!(!stall.recovery_due(Some(1), start, 250 * MS));
        assert!(stall.recovery_due(Some(1), start + 300 * MS, 250 * MS));
        assert!(stall.recovery_due(Some(1), start + 400 * MS, 250 * MS));
    }

    #[test]
    fn every_input_sequence_restarts_each_stall_at_most_once_and_never_inside_the_gap() {
        const STEPS: usize = 7;
        const EVENTS: usize = 4;
        for mut code in 0..EVENTS.pow(STEPS as u32) {
            let start = Instant::now();
            let mut now = start;
            let mut stall = FrameStall::default();
            let mut epoch = 0u64;
            let mut dirty = true;
            let mut dirty_since = now;
            let mut recovered_epochs = Vec::new();
            let mut recoveries: Vec<Instant> = Vec::new();
            for _ in 0..STEPS {
                let event = code % EVENTS;
                code /= EVENTS;
                match event {
                    0 => now += 100 * MS,
                    1 => now += 900 * MS,
                    2 => {
                        dirty = !dirty;
                        if dirty {
                            epoch += 1;
                            dirty_since = now;
                        }
                    }
                    _ => {}
                }
                let observed = dirty.then_some(epoch);
                if stall.recovery_due(observed, now, 250 * MS) {
                    assert!(dirty, "only a dirty window recovers");
                    assert!(
                        now.saturating_duration_since(dirty_since) >= 250 * MS,
                        "never before the window has been dirty for the threshold"
                    );
                    assert!(!recovered_epochs.contains(&epoch), "once per stall");
                    assert!(
                        recoveries
                            .last()
                            .is_none_or(|last| now.saturating_duration_since(*last) >= RECOVERY_GAP),
                        "rate limited"
                    );
                    stall.recovered(observed, now);
                    recovered_epochs.push(epoch);
                    recoveries.push(now);
                }
            }
        }
    }

    #[test]
    fn a_stall_that_lasts_while_input_arrives_is_always_recovered() {
        for gap_ms in [8u32, 16, 50, 120] {
            let start = Instant::now();
            let mut stall = FrameStall::default();
            let mut recovered_at = None;
            for input in 0..200u32 {
                let now = start + MS * (input * gap_ms);
                if stall.recovery_due(Some(3), now, 250 * MS) {
                    stall.recovered(Some(3), now);
                    recovered_at.get_or_insert(input * gap_ms);
                }
            }
            let at = recovered_at.expect("a stalled window fed input is recovered");
            assert!(
                at < 250 + gap_ms,
                "within one input of the threshold: {at} ms"
            );
        }
    }
}
