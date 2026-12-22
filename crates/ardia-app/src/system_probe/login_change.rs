use std::time::{Duration, Instant};

use super::{LoginItem, ProbeCache};

type Told = Box<dyn FnOnce() + Send>;

struct Asked {
    on: bool,
    generation: u64,
}

struct State {
    asked: Option<Asked>,
    told: Vec<Told>,
    working: bool,
}

struct LoginChanges {
    state: parking_lot::Mutex<State>,
    settled: parking_lot::Condvar,
}

impl LoginChanges {
    const fn new() -> Self {
        Self {
            state: parking_lot::const_mutex(State {
                asked: None,
                told: Vec::new(),
                working: false,
            }),
            settled: parking_lot::Condvar::new(),
        }
    }

    fn working(&self) -> bool {
        self.state.lock().working
    }

    #[must_use]
    fn ask(
        &self,
        on: bool,
        expect: impl FnOnce() -> u64,
        told: impl FnOnce() + Send + 'static,
    ) -> bool {
        let mut state = self.state.lock();
        let generation = expect();
        state.asked = Some(Asked { on, generation });
        state.told.push(Box::new(told));
        !std::mem::replace(&mut state.working, true)
    }

    fn give_up(&self, restore: impl FnOnce()) {
        let mut state = self.state.lock();
        state.asked = None;
        restore();
        self.settle(state);
    }

    fn work(&self, apply: impl Fn(bool, u64)) {
        loop {
            let asked = {
                let mut state = self.state.lock();
                match state.asked.take() {
                    Some(asked) => asked,
                    None => return self.settle(state),
                }
            };
            apply(asked.on, asked.generation);
        }
    }

    fn settle(&self, mut state: parking_lot::MutexGuard<'_, State>) {
        state.working = false;
        let told = std::mem::take(&mut state.told);
        self.settled.notify_all();
        drop(state);
        told.into_iter().for_each(|told| told());
    }

    fn finish_by(&self, deadline: Instant) -> bool {
        let mut state = self.state.lock();
        !self
            .settled
            .wait_while_until(&mut state, |state| state.working, deadline)
            .timed_out()
    }
}

pub(super) type Job = Box<dyn FnOnce() + Send>;

pub(super) struct LoginSwitch {
    changes: LoginChanges,
    pub(super) item: ProbeCache<LoginItem>,
    applied: parking_lot::Mutex<Option<(bool, bool)>>,
    set: fn(bool) -> bool,
    pub(super) read: fn() -> LoginItem,
}

impl LoginSwitch {
    pub(super) const fn new(
        fresh_for: Duration,
        set: fn(bool) -> bool,
        read: fn() -> LoginItem,
    ) -> Self {
        Self {
            changes: LoginChanges::new(),
            item: ProbeCache::new(fresh_for),
            applied: parking_lot::const_mutex(None),
            set,
            read,
        }
    }

    pub(super) fn shown(
        &'static self,
        on_change: impl FnOnce() + Send + 'static,
    ) -> Option<LoginItem> {
        if self.changes.working() {
            return self.item.known();
        }
        self.item.peek(self.read, on_change)
    }

    pub(super) fn change(
        &'static self,
        on: bool,
        told: impl FnOnce() + Send + 'static,
        start: impl FnOnce(Job) -> std::io::Result<()>,
    ) {
        let expected = if on {
            LoginItem::Enabled
        } else {
            LoginItem::NotRegistered
        };
        let before = self.item.known();
        if !self.changes.ask(on, || self.item.expect(expected), told) {
            return;
        }
        let Err(problem) = start(Box::new(move || self.work())) else {
            return;
        };
        log::warn!("open-at-login: not changed, no worker could start: {problem}");
        self.changes.give_up(|| {
            *self.applied.lock() = None;
            match before {
                Some(before) => self.item.expect(before),
                None => self.item.forget(),
            };
        });
    }

    fn work(&self) {
        self.changes.work(|on, generation| {
            let done = (self.set)(on);
            *self.applied.lock() = Some((on, done));
            self.item.store_if_current((self.read)(), generation);
        });
    }

    pub(super) fn change_and_wait(
        &'static self,
        on: bool,
        start: impl FnOnce(Job) -> std::io::Result<()>,
    ) -> bool {
        let (told, settled) = std::sync::mpsc::channel();
        self.change(
            on,
            move || {
                let _ = told.send(());
            },
            start,
        );
        settled.recv().is_ok() && *self.applied.lock() == Some((on, true))
    }

    pub(super) fn finish_by(&self, deadline: Instant) -> bool {
        self.changes.finish_by(deadline)
    }
}
