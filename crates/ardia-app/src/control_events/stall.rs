use std::sync::Weak;
use std::time::{Duration, Instant};

use crate::clock::Clock;
use crate::coordinator::AppCoordinator;

pub(crate) const STALL_LIMIT: Duration = Duration::from_secs(60);
pub(crate) const STALL_CHECK: Duration = Duration::from_secs(1);

pub(crate) struct Stall {
    clock: Clock,
    since: Option<Instant>,
}

impl Stall {
    pub(crate) fn new(clock: Clock) -> Self {
        Self { clock, since: None }
    }

    pub(crate) fn of(coordinator: &Weak<AppCoordinator>) -> Self {
        Self::new(coordinator.upgrade().map(|c| c.clock()).unwrap_or_default())
    }

    pub(crate) fn waiting(&mut self) {
        self.since.get_or_insert_with(|| self.clock.now());
    }

    pub(crate) fn moved(&mut self) {
        self.since = None;
    }

    pub(crate) fn given_up(&self) -> bool {
        self.since
            .is_some_and(|since| self.clock.now().saturating_duration_since(since) >= STALL_LIMIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_limit_without_progress_gives_up() {
        let clock = Clock::default();
        let start = Instant::now();
        clock.set(move || start);
        let mut stall = Stall::new(clock.clone());
        assert!(!stall.given_up(), "nothing is waiting");
        stall.waiting();
        clock.set(move || start + STALL_LIMIT - Duration::from_millis(1));
        stall.waiting();
        assert!(!stall.given_up());
        stall.moved();
        stall.waiting();
        clock.set(move || start + STALL_LIMIT * 2 - Duration::from_millis(2));
        assert!(!stall.given_up(), "progress starts the wait again");
        clock.set(move || start + STALL_LIMIT * 2);
        assert!(stall.given_up());
    }
}
