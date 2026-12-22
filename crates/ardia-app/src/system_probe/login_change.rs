use std::time::Instant;

type Told = Box<dyn FnOnce() + Send>;
type Job = Box<dyn FnOnce() + Send>;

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

    pub(super) fn ask(
        &'static self,
        on: bool,
        generation: u64,
        told: impl FnOnce() + Send + 'static,
        apply: fn(bool, u64),
        spawn: impl FnOnce(Job) -> std::io::Result<()>,
    ) {
        {
            let mut state = self.state.lock();
            state.asked = Some(Asked { on, generation });
            state.told.push(Box::new(told));
            if std::mem::replace(&mut state.working, true) {
                return;
            }
        }
        if let Err(problem) = spawn(Box::new(move || self.work(apply))) {
            log::warn!("open-at-login: no worker, changing it here: {problem}");
            self.work(apply);
        }
    }

    fn work(&self, apply: fn(bool, u64)) {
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
