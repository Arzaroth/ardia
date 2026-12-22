use std::time::{Duration, Instant};

pub(crate) const STALL_FRAMES: u32 = 8;
pub(crate) const STALL_FLOOR: Duration = Duration::from_millis(250);
pub(crate) const RECOVERY_GAP: Duration = Duration::from_secs(2);
pub(crate) const ATTEMPT_GAP: Duration = Duration::from_millis(250);

pub(crate) fn threshold(refresh_interval: Option<Duration>) -> Duration {
    refresh_interval
        .map_or(STALL_FLOOR, |interval| interval * STALL_FRAMES)
        .max(STALL_FLOOR)
}

#[derive(Default)]
pub(crate) struct FrameStall {
    watching: Option<(u64, Instant)>,
    last_recovery: Option<Instant>,
    last_attempt: Option<Instant>,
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
        now.saturating_duration_since(since) >= threshold
            && self
                .last_recovery
                .is_none_or(|last| now.saturating_duration_since(last) >= RECOVERY_GAP)
            && self
                .last_attempt
                .is_none_or(|last| now.saturating_duration_since(last) >= ATTEMPT_GAP)
    }

    pub(crate) fn attempted(&mut self, now: Instant) {
        self.last_attempt = Some(now);
    }

    pub(crate) fn recovered(&mut self, now: Instant) {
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
    fn a_stall_that_outlasts_its_restart_is_restarted_again_at_most_every_two_seconds() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        let epoch = Some(7);
        assert!(!stall.recovery_due(epoch, start, 250 * MS));
        assert!(!stall.recovery_due(epoch, start + 249 * MS, 250 * MS));
        assert!(stall.recovery_due(epoch, start + 250 * MS, 250 * MS));
        stall.attempted(start + 250 * MS);
        stall.recovered(start + 250 * MS);
        for later in [300, 1_000, 2_249] {
            assert!(
                !stall.recovery_due(epoch, start + MS * later, 250 * MS),
                "no second restart inside 2 s ({later} ms)"
            );
        }
        assert!(
            stall.recovery_due(epoch, start + 2_250 * MS, 250 * MS),
            "a stall the restart didn't end is restarted again"
        );
    }

    #[test]
    fn a_refused_recovery_retries_after_its_own_short_gap_not_the_recovery_gap() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        assert!(!stall.recovery_due(Some(1), start, 250 * MS));
        assert!(stall.recovery_due(Some(1), start + 300 * MS, 250 * MS));
        stall.attempted(start + 300 * MS);
        for input in [316, 400, 549] {
            assert!(
                !stall.recovery_due(Some(1), start + MS * input, 250 * MS),
                "a refused restart isn't retried on every input ({input} ms)"
            );
        }
        assert!(
            stall.recovery_due(Some(1), start + 550 * MS, 250 * MS),
            "nor held back by the 2 s gap a successful restart starts"
        );
        stall.attempted(start + 550 * MS);
        stall.recovered(start + 550 * MS);
        assert!(!stall.recovery_due(Some(1), start + 2_000 * MS, 250 * MS));
    }

    #[test]
    fn every_input_sequence_restarts_only_stalled_windows_and_never_inside_the_gaps() {
        const STEPS: usize = 7;
        const EVENTS: usize = 4;
        for mut code in 0..EVENTS.pow(STEPS as u32) {
            let start = Instant::now();
            let mut now = start;
            let mut stall = FrameStall::default();
            let mut epoch = 0u64;
            let mut dirty = true;
            let mut dirty_since = now;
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
                    stall.attempted(now);
                    assert!(dirty, "only a dirty window recovers");
                    assert!(
                        now.saturating_duration_since(dirty_since) >= 250 * MS,
                        "never before the window has been dirty for the threshold"
                    );
                    assert!(
                        recoveries
                            .last()
                            .is_none_or(|last| now.saturating_duration_since(*last) >= RECOVERY_GAP),
                        "rate limited"
                    );
                    stall.recovered(now);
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
                    stall.attempted(now);
                    stall.recovered(now);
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
