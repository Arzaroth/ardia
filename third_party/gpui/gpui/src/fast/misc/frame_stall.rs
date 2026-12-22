use std::time::{Duration, Instant};

pub(crate) const STALL_FRAMES: u32 = 8;
pub(crate) const STALL_FLOOR: Duration = Duration::from_millis(250);
pub(crate) const RECOVERY_GAP: Duration = Duration::from_secs(2);
pub(crate) const FIRST_RETRY_GAP: Duration = Duration::from_millis(250);

pub(crate) fn threshold(refresh_interval: Option<Duration>) -> Duration {
    refresh_interval
        .map_or(STALL_FLOOR, |interval| interval * STALL_FRAMES)
        .max(STALL_FLOOR)
}

pub(crate) fn retry_gap(failures: u32) -> Duration {
    FIRST_RETRY_GAP
        .saturating_mul(1 << failures.saturating_sub(1).min(8))
        .min(RECOVERY_GAP)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Nothing,
    Restart,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameStall {
    watching: Option<(u64, Instant)>,
    next_try: Option<Instant>,
    failures: u32,
}

impl FrameStall {
    pub(crate) fn decide(
        &mut self,
        owed: Option<u64>,
        now: Instant,
        threshold: Duration,
    ) -> Decision {
        let Some(marker) = owed else {
            self.watching = None;
            self.failures = 0;
            return Decision::Nothing;
        };
        let since = match self.watching {
            Some((watched, since)) if watched == marker => since,
            _ => {
                self.watching = Some((marker, now));
                now
            }
        };
        let stalled = now.saturating_duration_since(since) >= threshold;
        let allowed = self.next_try.is_none_or(|next| now >= next);
        if stalled && allowed {
            Decision::Restart
        } else {
            Decision::Nothing
        }
    }

    pub(crate) fn restarted(&mut self, succeeded: bool, now: Instant) {
        let wait = if succeeded {
            self.failures = 0;
            RECOVERY_GAP
        } else {
            self.failures = self.failures.saturating_add(1);
            retry_gap(self.failures)
        };
        self.next_try = Some(now + wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const THRESHOLD: Duration = Duration::from_millis(250);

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
    fn failed_restarts_wait_longer_each_time_up_to_the_recovery_gap() {
        let gaps: Vec<u128> = (1..=6)
            .map(|failures| retry_gap(failures).as_millis())
            .collect();
        assert_eq!(gaps, [250, 500, 1_000, 2_000, 2_000, 2_000]);
        assert_eq!(retry_gap(u32::MAX), RECOVERY_GAP);
    }

    #[test]
    fn a_window_that_keeps_presenting_while_typed_into_never_restarts() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        for key in 0..400u64 {
            let now = start + MS * (key as u32 * 120);
            assert_eq!(stall.decide(Some(key), now, THRESHOLD), Decision::Nothing);
            assert_eq!(
                stall.decide(None, now + 8 * MS, THRESHOLD),
                Decision::Nothing
            );
        }
    }

    #[test]
    fn a_stall_restarts_after_the_threshold_and_again_two_seconds_after_a_restart() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        assert_eq!(stall.decide(Some(7), start, THRESHOLD), Decision::Nothing);
        assert_eq!(
            stall.decide(Some(7), start + 249 * MS, THRESHOLD),
            Decision::Nothing
        );
        assert_eq!(
            stall.decide(Some(7), start + 250 * MS, THRESHOLD),
            Decision::Restart
        );
        stall.restarted(true, start + 250 * MS);
        for later in [300, 1_000, 2_249] {
            assert_eq!(
                stall.decide(Some(7), start + MS * later, THRESHOLD),
                Decision::Nothing,
                "no second restart inside 2 s ({later} ms)"
            );
        }
        assert_eq!(
            stall.decide(Some(7), start + 2_250 * MS, THRESHOLD),
            Decision::Restart,
            "a stall the restart didn't end is restarted again"
        );
    }

    #[test]
    fn failed_restarts_back_off_and_a_present_clears_the_backoff() {
        let start = Instant::now();
        let mut stall = FrameStall::default();
        stall.decide(Some(1), start, THRESHOLD);
        let mut now = start + 250 * MS;
        let mut tries = Vec::new();
        while now < start + 9_000 * MS {
            if stall.decide(Some(1), now, THRESHOLD) == Decision::Restart {
                stall.restarted(false, now);
                tries.push((now - start).as_millis() as u64);
            }
            now += 16 * MS;
        }
        let gaps: Vec<u64> = tries.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(gaps.len() >= 5, "{tries:?}");
        assert!(gaps.iter().all(|gap| *gap >= 250), "{gaps:?}");
        assert!(gaps.windows(2).all(|pair| pair[1] >= pair[0]), "{gaps:?}");
        assert!(
            gaps.iter()
                .rev()
                .take(2)
                .all(|gap| (2_000..2_016).contains(gap)),
            "{gaps:?}"
        );
        assert_eq!(stall.decide(None, now, THRESHOLD), Decision::Nothing);
        let healed = now + RECOVERY_GAP;
        stall.decide(Some(2), healed, THRESHOLD);
        assert_eq!(
            stall.decide(Some(2), healed + THRESHOLD, THRESHOLD),
            Decision::Restart
        );
        stall.restarted(false, healed + THRESHOLD);
        assert_eq!(
            stall.decide(Some(2), healed + THRESHOLD + FIRST_RETRY_GAP, THRESHOLD),
            Decision::Restart,
            "a present starts the backoff over at the first gap"
        );
    }

    #[derive(Clone, Copy, Debug)]
    enum Event {
        Input,
        Wait100,
        Wait900,
        RefusedPresent,
        Present,
        PlatformBreaks,
        PlatformHeals,
    }

    const EVENTS: [Event; 7] = [
        Event::Input,
        Event::Wait100,
        Event::Wait900,
        Event::RefusedPresent,
        Event::Present,
        Event::PlatformBreaks,
        Event::PlatformHeals,
    ];

    #[test]
    fn every_short_sequence_retries_stalled_windows_spares_healthy_ones_and_respects_the_limits() {
        const STEPS: u32 = 7;
        for mut code in 0..EVENTS.len().pow(STEPS) {
            let start = Instant::now();
            let mut now = start;
            let mut stall = FrameStall::default();
            let mut presents = 0u64;
            let mut owes = false;
            let mut owed_since = now;
            let mut platform_works = true;
            let mut last_restart: Option<(Instant, Duration)> = None;
            let mut failures_in_a_row = 0u32;
            let mut path = Vec::new();
            for _ in 0..STEPS {
                let event = EVENTS[code % EVENTS.len()];
                code /= EVENTS.len();
                path.push(event);
                match event {
                    Event::Wait100 => now += 100 * MS,
                    Event::Wait900 => now += 900 * MS,
                    Event::RefusedPresent => {
                        if !owes {
                            owes = true;
                            owed_since = now;
                        }
                    }
                    Event::Present => {
                        presents += 1;
                        owes = false;
                    }
                    Event::PlatformBreaks => platform_works = false,
                    Event::PlatformHeals => platform_works = true,
                    Event::Input => {
                        if !owes {
                            failures_in_a_row = 0;
                        }
                        if stall.decide(owes.then_some(presents), now, THRESHOLD)
                            == Decision::Restart
                        {
                            assert!(owes, "a healthy window never resets: {path:?}");
                            assert!(
                                now - owed_since >= THRESHOLD,
                                "never before the threshold: {path:?}"
                            );
                            if let Some((at, limit)) = last_restart {
                                assert!(
                                    now - at >= limit,
                                    "resets never come faster than the limit: {path:?}"
                                );
                            }
                            failures_in_a_row = if platform_works {
                                0
                            } else {
                                failures_in_a_row + 1
                            };
                            let limit = if platform_works {
                                RECOVERY_GAP
                            } else {
                                retry_gap(failures_in_a_row)
                            };
                            assert!(limit >= FIRST_RETRY_GAP, "{path:?}");
                            stall.restarted(platform_works, now);
                            last_restart = Some((now, limit));
                        }
                    }
                }
            }
            if owes {
                let mut probe = stall;
                let mut later = now;
                let retried = (0..200).any(|_| {
                    later += 16 * MS;
                    probe.decide(Some(presents), later, THRESHOLD) == Decision::Restart
                });
                assert!(
                    retried,
                    "a stalled window fed input always gets another try: {path:?}"
                );
            }
        }
    }
}
