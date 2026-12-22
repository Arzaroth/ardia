use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Starting,
    Warming,
    Settled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    WarmItself,
    WarmDefault,
    Settle,
    Inherit,
    Wait,
    Skip,
}

fn advance(phase: &mut Phase, is_default: bool, ok: bool) -> (Next, bool) {
    let was = *phase;
    if was == Phase::Starting {
        *phase = Phase::Warming;
    }
    let next = match (is_default, ok, was) {
        (true, true, _) => Next::WarmItself,
        (true, false, _) => Next::Settle,
        (false, true, Phase::Settled) => Next::Inherit,
        (false, false, Phase::Settled) => Next::Skip,
        (false, _, Phase::Starting) => Next::WarmDefault,
        (false, _, Phase::Warming) => Next::Wait,
    };
    (next, !is_default && ok && was != Phase::Settled)
}

fn settle_phase(phase: &mut Phase) -> bool {
    std::mem::replace(phase, Phase::Settled) != Phase::Settled
}

fn ends(slot: u64, timer: Option<u64>) -> bool {
    timer.is_none_or(|generation| generation == slot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Repeat,
    GiveUp,
    LetGo,
    Stop,
}

pub(crate) fn turn(current: bool, time_is_up: bool, timer_cancelled: bool) -> Turn {
    match (current, time_is_up, timer_cancelled) {
        (false, _, _) => Turn::Stop,
        (true, true, _) => Turn::GiveUp,
        (true, false, true) => Turn::LetGo,
        (true, false, false) => Turn::Repeat,
    }
}

#[derive(Debug)]
pub(crate) struct Launch<P> {
    phase: Phase,
    waiting: Vec<P>,
}

impl<P> Default for Launch<P> {
    fn default() -> Self {
        Launch {
            phase: Phase::Starting,
            waiting: Vec::new(),
        }
    }
}

impl<P: Copy + Eq> Launch<P> {
    pub(crate) fn loaded(&mut self, profile: P, is_default: bool, ok: bool) -> Next {
        let (next, queue) = advance(&mut self.phase, is_default, ok);
        if queue && !self.waiting.contains(&profile) {
            self.waiting.push(profile);
        }
        next
    }

    pub(crate) fn settle(&mut self) -> Option<Vec<P>> {
        settle_phase(&mut self.phase).then(|| std::mem::take(&mut self.waiting))
    }

    pub(crate) fn settled(&self) -> bool {
        self.phase == Phase::Settled
    }

    #[cfg(test)]
    pub(crate) fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(crate) fn forget(&mut self, profile: P) {
        self.waiting.retain(|waiting| *waiting != profile);
    }
}

#[derive(Debug)]
struct Held<P> {
    profile: P,
    generation: u64,
    ends: Instant,
}

#[derive(Debug)]
pub(crate) struct Holds<P> {
    held: Vec<Held<P>>,
    minted: u64,
    switched_off: bool,
}

impl<P> Default for Holds<P> {
    fn default() -> Self {
        Holds {
            held: Vec::new(),
            minted: 0,
            switched_off: false,
        }
    }
}

impl<P: Copy + Eq> Holds<P> {
    pub(crate) fn hold(&mut self, profile: P, ends: Instant) -> Option<u64> {
        if self.switched_off || self.is_held(profile) {
            return None;
        }
        self.minted += 1;
        self.held.push(Held {
            profile,
            generation: self.minted,
            ends,
        });
        Some(self.minted)
    }

    pub(crate) fn release(&mut self, profile: P) -> bool {
        self.take(profile, None)
    }

    pub(crate) fn expire(&mut self, profile: P, generation: u64) -> bool {
        self.take(profile, Some(generation))
    }

    pub(crate) fn is_held(&self, profile: P) -> bool {
        self.generation(profile).is_some()
    }

    pub(crate) fn generation(&self, profile: P) -> Option<u64> {
        self.current(profile).map(|(generation, _)| generation)
    }

    pub(crate) fn current(&self, profile: P) -> Option<(u64, Instant)> {
        self.held
            .iter()
            .find(|held| held.profile == profile)
            .map(|held| (held.generation, held.ends))
    }

    pub(crate) fn switch_off(&mut self, off: bool) {
        self.switched_off = off;
    }

    pub(crate) fn profiles(&self) -> Vec<P> {
        self.held.iter().map(|held| held.profile).collect()
    }

    pub(crate) fn any(&self) -> bool {
        !self.held.is_empty()
    }

    fn take(&mut self, profile: P, timer: Option<u64>) -> bool {
        let before = self.held.len();
        self.held
            .retain(|held| held.profile != profile || !ends(held.generation, timer));
        self.held.len() != before
    }
}

#[cfg(any(test, kani))]
const DEFAULT: usize = 0;

#[cfg(any(test, kani))]
const EVENTS: u8 = 13;

#[cfg(any(test, kani))]
#[derive(Default)]
struct Pending {
    started: [Option<u64>; 6],
    count: usize,
    done: usize,
}

#[cfg(any(test, kani))]
impl Pending {
    fn start(&mut self, generation: Option<u64>) {
        self.started[self.count] = generation;
        self.count += 1;
    }

    fn first(&self) -> Option<u64> {
        self.started[self.done]
    }

    fn next(&mut self) -> Option<Option<u64>> {
        if self.done == self.count {
            return None;
        }
        self.done += 1;
        Some(self.started[self.done - 1])
    }

    fn any(&self) -> bool {
        self.done < self.count
    }
}

#[cfg(any(test, kani))]
#[derive(Default)]
struct Model {
    phase: Phase,
    waiting: [bool; 2],
    slots: [Option<u64>; 2],
    loaded: [bool; 2],
    loads: [bool; 2],
    warms: Pending,
    inherits: Pending,
    timers: [(usize, u64); 6],
    armed: usize,
    fired: usize,
    gave_up: [bool; 2],
    switched_off: bool,
    minted: u64,
    released: u64,
    ended: [bool; 2],
    cut_short: [bool; 2],
    ready: [bool; 2],
}

#[cfg(any(test, kani))]
impl Model {
    fn take(&mut self, profile: usize, timer: Option<u64>, ready: bool) {
        if self.slots[profile]
            .take_if(|slot| ends(*slot, timer))
            .is_some()
        {
            assert!(!ready || self.ready[profile]);
            self.released += 1;
            self.ended[profile] = true;
            self.cut_short[profile] |= !ready;
        }
    }

    fn finish(&mut self, profile: usize, generation: Option<u64>, ready: bool) {
        if let Some(generation) = generation {
            self.take(profile, Some(generation), ready);
        }
    }

    fn hold(&mut self, profile: usize) {
        let waits = !self.gave_up[profile] && !self.switched_off;
        if self.slots[profile].is_none() && !waits {
            self.ended[profile] = true;
            self.cut_short[profile] = true;
        } else if self.slots[profile].is_none() {
            self.minted += 1;
            self.slots[profile] = Some(self.minted);
            self.timers[self.armed] = (profile, self.minted);
            self.armed += 1;
            self.ended[profile] = false;
            self.cut_short[profile] = false;
        }
    }

    fn load(&mut self, profile: usize, ok: bool) {
        if self.loaded[profile] {
            return;
        }
        self.hold(profile);
        self.loads[profile] = true;
        self.loaded[profile] = ok;
        let (next, queue) = advance(&mut self.phase, profile == DEFAULT, ok);
        self.waiting[profile] |= queue;
        if !ok {
            self.take(profile, None, false);
        }
        match next {
            Next::WarmItself => self.warms.start(self.slots[DEFAULT]),
            Next::WarmDefault => {
                self.hold(DEFAULT);
                self.warms.start(self.slots[DEFAULT]);
            }
            Next::Settle => self.settle(),
            Next::Inherit => self.inherits.start(self.slots[1]),
            Next::Wait | Next::Skip => {}
        }
    }

    fn settle(&mut self) {
        if !settle_phase(&mut self.phase) {
            return;
        }
        if std::mem::take(&mut self.waiting[1]) && self.loaded[1] {
            self.inherits.start(self.slots[1]);
        }
    }

    fn tried_again(&self, profile: usize, generation: Option<u64>) -> bool {
        generation.is_some() && generation == self.slots[profile]
    }

    fn warmed(&mut self, ok: bool) {
        if !self.warms.any() {
            return;
        }
        let generation = self.warms.first();
        if ok || !self.tried_again(DEFAULT, generation) {
            self.warms.next();
        }
        self.ready[DEFAULT] |= ok;
        self.gave_up[DEFAULT] &= !ok;
        if ok {
            self.finish(DEFAULT, generation, true);
        }
        self.settle();
    }

    fn inherited(&mut self, ok: bool) {
        if !self.inherits.any() {
            return;
        }
        let generation = self.inherits.first();
        let current = self.tried_again(1, generation);
        if ok || !current {
            self.inherits.next();
        }
        self.ready[1] |= ok && current;
        self.gave_up[1] &= !ok;
        if ok {
            self.finish(1, generation, true);
        }
    }

    fn wake(&mut self, time_is_up: bool, timer_cancelled: bool) {
        if self.fired == self.armed {
            return;
        }
        let (profile, generation) = self.timers[self.fired];
        let current = self.slots[profile] == Some(generation);
        let released = self.released;
        let other = (self.slots[1 - profile], self.gave_up[1 - profile]);
        match turn(current, time_is_up, timer_cancelled) {
            Turn::Repeat => {
                assert!(current && !time_is_up && !timer_cancelled);
                return;
            }
            Turn::GiveUp => {
                self.take(profile, Some(generation), false);
                self.gave_up[profile] = true;
            }
            Turn::LetGo => self.take(profile, Some(generation), false),
            Turn::Stop => {}
        }
        self.fired += 1;
        assert!(self.released == released + u64::from(current));
        assert!(self.slots[profile] != Some(generation));
        assert!(other == (self.slots[1 - profile], self.gave_up[1 - profile]));
    }

    fn switch(&mut self) {
        self.switched_off = !self.switched_off;
        for profile in 0..2 {
            if self.switched_off {
                self.take(profile, None, false);
            }
        }
    }

    fn close(&mut self) {
        self.take(1, None, false);
        self.waiting[1] = false;
        self.loaded[1] = false;
    }

    fn step(&mut self, event: u8) {
        match event {
            0 => self.load(DEFAULT, true),
            1 => self.load(DEFAULT, false),
            2 => self.load(1, true),
            3 => self.load(1, false),
            4 => self.warmed(true),
            5 => self.warmed(false),
            6 => self.inherited(true),
            7 => self.inherited(false),
            8 => self.wake(true, false),
            9 => self.wake(false, false),
            10 => self.wake(false, true),
            11 => self.switch(),
            _ => self.close(),
        }
        for profile in 0..2 {
            assert!(!self.loads[profile] || self.slots[profile].is_some() || self.ended[profile]);
        }
    }

    fn finish_work(&mut self) {
        while self.warms.any() || self.inherits.any() {
            if self.warms.any() {
                self.warmed(true);
            } else {
                self.inherited(true);
            }
        }
    }
}

#[cfg(any(test, kani))]
fn check(events: &[u8]) {
    let mut model = Model::default();
    for event in events {
        model.step(*event);
    }
    model.finish_work();
    assert!(model.slots.iter().all(Option::is_none));
    assert!(!model.loads.iter().any(|loaded| *loaded) || model.phase == Phase::Settled);
    assert!(!model.waiting.iter().any(|waiting| *waiting));
    for profile in 0..2 {
        assert!(!model.loaded[profile] || model.ready[profile] || model.cut_short[profile]);
    }
    while model.fired < model.armed {
        model.wake(true, false);
    }
    assert!(model.released == model.minted);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn every_hold_ends_and_the_launch_settles() {
    let events: [u8; 3] = kani::any();
    kani::assume(events.iter().all(|event| *event < EVENTS));
    check(&events);
}

#[cfg(kani)]
#[kani::proof]
fn a_wait_repeats_only_while_its_hold_is_current_and_ends_when_its_time_is_up() {
    let (current, time_is_up, timer_cancelled) = (kani::any(), kani::any(), kani::any());
    let turn = turn(current, time_is_up, timer_cancelled);
    assert!((turn == Turn::Repeat) == (current && !time_is_up && !timer_cancelled));
    assert!((turn == Turn::GiveUp) == (current && time_is_up));
    assert!((turn == Turn::Stop) == !current);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_five_step_launch_sequence_releases_each_hold_once_and_settles() {
        for mut code in 0..usize::from(EVENTS).pow(5) {
            let events: [u8; 5] = std::array::from_fn(|_| {
                let event = (code % usize::from(EVENTS)) as u8;
                code /= usize::from(EVENTS);
                event
            });
            check(&events);
        }
    }

    #[test]
    fn a_secondary_profile_alone_warms_the_default_and_settles_the_launch() {
        let mut launch = Launch::default();
        assert_eq!(launch.loaded(1u8, false, true), Next::WarmDefault);
        assert_eq!(launch.loaded(2u8, false, true), Next::Wait);
        assert!(!launch.settled());
        assert_eq!(launch.settle(), Some(vec![1, 2]));
        assert!(launch.settled());
        assert_eq!(launch.settle(), None);
        assert_eq!(launch.loaded(3u8, false, true), Next::Inherit);
        assert_eq!(launch.loaded(0u8, true, true), Next::WarmItself);
    }

    #[test]
    fn a_hold_expires_only_for_its_own_generation() {
        let mut holds = Holds::default();
        let ends = Instant::now();
        let first = holds.hold(7u8, ends).expect("a fresh hold");
        assert_eq!(holds.hold(7u8, ends), None);
        assert_eq!(holds.current(7u8), Some((first, ends)));
        assert!(holds.release(7u8));
        let second = holds.hold(7u8, ends).expect("held again after reopening");
        assert!(!holds.expire(7u8, first));
        assert!(holds.is_held(7u8));
        assert!(holds.expire(7u8, second));
        assert!(!holds.any());
        assert!(!holds.release(7u8));
    }
}
