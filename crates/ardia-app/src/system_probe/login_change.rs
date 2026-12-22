use std::time::Instant;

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

pub(super) struct LoginChanges {
    state: parking_lot::Mutex<State>,
    settled: parking_lot::Condvar,
}

impl LoginChanges {
    pub(super) const fn new() -> Self {
        Self {
            state: parking_lot::const_mutex(State {
                asked: None,
                told: Vec::new(),
                working: false,
            }),
            settled: parking_lot::Condvar::new(),
        }
    }

    pub(super) fn working(&self) -> bool {
        self.state.lock().working
    }

    #[must_use]
    pub(super) fn ask(
        &self,
        on: bool,
        generation: u64,
        told: impl FnOnce() + Send + 'static,
    ) -> bool {
        let mut state = self.state.lock();
        state.asked = Some(Asked { on, generation });
        state.told.push(Box::new(told));
        !std::mem::replace(&mut state.working, true)
    }

    pub(super) fn give_up(&self) {
        self.state.lock().asked = None;
        self.work(|_, _| {});
    }

    pub(super) fn work(&self, apply: impl Fn(bool, u64)) {
        loop {
            let asked = {
                let mut state = self.state.lock();
                match state.asked.take() {
                    Some(asked) => asked,
                    None => {
                        state.working = false;
                        let told = std::mem::take(&mut state.told);
                        self.settled.notify_all();
                        drop(state);
                        told.into_iter().for_each(|told| told());
                        return;
                    }
                }
            };
            apply(asked.on, asked.generation);
        }
    }

    pub(super) fn finish_by(&self, deadline: Instant) -> bool {
        let mut state = self.state.lock();
        !self
            .settled
            .wait_while_until(&mut state, |state| state.working, deadline)
            .timed_out()
    }
}
