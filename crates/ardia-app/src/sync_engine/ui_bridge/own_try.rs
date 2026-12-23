use ardia_ui::host_data::HostTopics;

use super::paused::{Load, after_a_while, loads_of};
use super::{SyncInit, engine};
use crate::coordinator::AppCoordinator;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Step {
    #[default]
    NotDue,
    ToCome,
    Running,
    RoundDone,
}

#[derive(Default)]
pub(super) struct OwnTry {
    pub(super) step: Step,
    pub(super) stops_running: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Over,
    Later,
    Now,
}

fn turn(init: &SyncInit) -> Turn {
    let own = &init.own_try;
    if init.closed || init.load != Load::Paused || own.step != Step::ToCome {
        Turn::Over
    } else if own.stops_running > 0 {
        Turn::Later
    } else {
        Turn::Now
    }
}

pub(super) fn wait_for_the_try(coordinator: &AppCoordinator) {
    if turn(&coordinator.bridge.lock().sync_init) != Turn::Over {
        after_a_while(coordinator, "ardia-sync-own-try", try_once);
    }
}

fn try_once(coordinator: &AppCoordinator) {
    let drain_save = coordinator.bridge.lock().sync_init.drain_save.clone();
    let Some(_serial) = drain_save.try_lock() else {
        coordinator.post(wait_for_the_try);
        return;
    };
    let before = turn(&coordinator.bridge.lock().sync_init);
    let may = before == Turn::Now && !coordinator.is_shutting_down();
    let Some(loads) = loads_of(coordinator).filter(|_| may) else {
        coordinator.post(wait_for_the_try);
        return;
    };
    let noted = loads.note_try(&crate::cli::current_app_version());
    let now = {
        let mut bridge = coordinator.bridge.lock();
        let init = &mut bridge.sync_init;
        let now = turn(init);
        if now == Turn::Now {
            init.own_try.step = if noted { Step::Running } else { Step::NotDue };
            if noted {
                init.load = Load::Resumed;
            }
        }
        now
    };
    if now != Turn::Now {
        loads.take_back_try();
        coordinator.post(wait_for_the_try);
        return;
    }
    if noted {
        log::info!("[sync] sync was paused after crashes and is tried once more");
    }
    coordinator.post(move |coordinator| {
        coordinator.signal.emit(HostTopics::SYNC);
        if noted {
            engine(coordinator);
        }
    });
}

pub(super) fn note_round_done(coordinator: &AppCoordinator) -> bool {
    let mut bridge = coordinator.bridge.lock();
    let step = &mut bridge.sync_init.own_try.step;
    let own = matches!(step, Step::Running | Step::RoundDone);
    if own {
        *step = Step::RoundDone;
    }
    own
}

pub(super) struct StopRunning(pub(super) std::sync::Weak<AppCoordinator>);

impl Drop for StopRunning {
    fn drop(&mut self) {
        if let Some(coordinator) = self.0.upgrade() {
            let mut bridge = coordinator.bridge.lock();
            let stops = &mut bridge.sync_init.own_try.stops_running;
            *stops = stops.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_state::IdGen;

    use super::super::paused::stayed_alive;
    use super::*;
    use crate::sync_engine::unfinished_loads::{Start, UnfinishedLoads};

    struct Paused {
        app: Arc<AppCoordinator>,
        data: tempfile::TempDir,
        _scope: crate::control_scope::Entered,
    }

    impl Paused {
        fn new() -> Self {
            let _scope = crate::control_scope::ControlScope::isolated();
            let data = tempfile::tempdir().unwrap();
            let ids = IdGen::with_launch("own-try");
            let app = AppCoordinator::new(
                Arc::new(crate::test_fixtures::fresh_store(ids)),
                Arc::new(ardia_engine::MockBrowserEngine::started()),
                crate::CoordinatorConfig {
                    data_dir: Some(data.path().to_owned()),
                    scratch: true,
                    ..Default::default()
                },
            );
            let paused = Self { app, data, _scope };
            assert_eq!(paused.next_start(), Start::Counted);
            assert_eq!(paused.next_start(), Start::Counted);
            paused.set(|init| {
                init.load = Load::Paused;
                init.own_try.step = Step::ToCome;
            });
            paused
        }

        fn set(&self, change: impl FnOnce(&mut SyncInit)) {
            change(&mut self.app.bridge.lock().sync_init);
        }

        fn next_start(&self) -> Start {
            let version = crate::cli::current_app_version();
            UnfinishedLoads::of(self.data.path()).pause_or_count(&version)
        }

        fn now(&self) -> (Load, Step) {
            let bridge = self.app.bridge.lock();
            (bridge.sync_init.load, bridge.sync_init.own_try.step)
        }
    }

    const STILL_TRIES: Start = Start::Paused { tries_itself: true };
    const HAS_TRIED: Start = Start::Paused {
        tries_itself: false,
    };

    #[test]
    fn a_due_try_is_noted_and_ends_the_pause_once() {
        let paused = Paused::new();
        for _ in 0..2 {
            try_once(&paused.app);
            assert_eq!(paused.now(), (Load::Resumed, Step::Running));
            assert_eq!(paused.next_start(), HAS_TRIED);
        }
    }

    #[test]
    fn only_the_two_minutes_of_the_try_itself_clear_its_note() {
        let paused = Paused::new();
        try_once(&paused.app);
        stayed_alive(&paused.app, Load::Allowed);
        assert_eq!(paused.now(), (Load::Resumed, Step::Running));
        assert_eq!(paused.next_start(), HAS_TRIED);
        stayed_alive(&paused.app, Load::Resumed);
        assert_eq!(paused.next_start(), Start::Counted);
    }

    #[test]
    fn a_pause_that_ended_or_a_quit_leaves_no_note() {
        type Change = fn(&mut SyncInit);
        let changes: [(&str, Change); 5] = [
            ("Sync Now", |init| init.load = Load::Resumed),
            ("settled", |init| init.load = Load::Allowed),
            ("sync was stopped", |init| init.load = Load::Undecided),
            ("quitting", |init| init.closed = true),
            ("tried already", |init| init.own_try.step = Step::NotDue),
        ];
        for (what, change) in changes {
            let paused = Paused::new();
            paused.set(change);
            let before = paused.now();
            try_once(&paused.app);
            assert_eq!(paused.now(), before, "{what}");
            assert_eq!(paused.next_start(), STILL_TRIES, "{what}");
        }
    }

    #[test]
    fn a_running_stop_puts_the_try_off_and_a_failed_one_lets_it_come() {
        let paused = Paused::new();
        paused.set(|init| init.own_try.stops_running = 2);
        let stops = [(); 2].map(|()| StopRunning(paused.app.weak()));
        for stop in stops {
            try_once(&paused.app);
            assert_eq!(paused.now(), (Load::Paused, Step::ToCome));
            assert_eq!(paused.next_start(), STILL_TRIES);
            drop(stop);
        }
        try_once(&paused.app);
        assert_eq!(paused.now(), (Load::Resumed, Step::Running));
    }

    #[test]
    fn a_save_that_is_running_puts_the_try_off() {
        let paused = Paused::new();
        let drain_save = paused.app.bridge.lock().sync_init.drain_save.clone();
        let saving = drain_save.lock();
        try_once(&paused.app);
        assert_eq!(paused.now(), (Load::Paused, Step::ToCome));
        drop(saving);
        try_once(&paused.app);
        assert_eq!(paused.now(), (Load::Resumed, Step::Running));
    }
}
