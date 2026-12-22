use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
#[cfg(test)]
use std::sync::Arc;
use std::sync::Weak;
#[cfg(test)]
use std::sync::mpsc::Sender;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use ardia_ui::host_data::{HostTopics, ImportBrowser, UnreadBrowser, UnreadReason};

use super::discovery::{Listed, detect_browser, each_profile_once, is_installed};
use super::{BROWSERS, BrowserDefinition, Places, user_home};
use crate::coordinator::AppCoordinator;

#[cfg(test)]
pub(super) type StandIn = Arc<dyn Fn(&BrowserDefinition) -> Option<ImportBrowser> + Send + Sync>;

#[derive(Clone)]
pub(super) enum Look {
    Home(Option<PathBuf>),
    #[cfg(test)]
    StandIn(StandIn),
}

impl Look {
    fn at(&self, browser: &BrowserDefinition) -> Option<Listed> {
        let found = match self {
            Look::Home(home) => {
                detect_browser(browser, &Places::current(home.as_deref()?), &is_installed)
            }
            #[cfg(test)]
            Look::StandIn(look) => look(browser),
        };
        found.map(|found| Listed::of(browser, found))
    }
}

pub(super) enum Heard {
    Answer(usize),
    TimeUp,
}

#[derive(Clone)]
pub(super) enum Waits {
    Real {
        together: Duration,
        answer: Duration,
    },
    #[cfg(test)]
    ByHand(Arc<parking_lot::Mutex<Vec<Sender<Heard>>>>),
}

const WAITS: Waits = Waits::Real {
    together: Duration::from_millis(400),
    answer: Duration::from_secs(10),
};

impl Waits {
    #[cfg(test)]
    fn watched_by(&self, watcher: &Sender<Heard>) {
        if let Waits::ByHand(watchers) = self {
            watchers.lock().push(watcher.clone());
        }
    }

    fn next(&self, heard: &Receiver<Heard>, started: Instant, shown: bool) -> Heard {
        match self {
            Waits::Real { together, answer } => {
                let wait = if shown { *answer } else { *together };
                heard
                    .recv_timeout(wait.saturating_sub(started.elapsed()))
                    .unwrap_or(Heard::TimeUp)
            }
            #[cfg(test)]
            Waits::ByHand(_) => heard.recv().unwrap_or(Heard::TimeUp),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) enum Answer {
    #[default]
    Unknown,
    NothingThere,
    Found(Box<Listed>),
    Failed,
}

#[derive(Default)]
struct Lookup {
    looking: bool,
    asked_again: bool,
    late: bool,
    answer: Answer,
}

#[derive(Default)]
pub struct Lookups {
    shown: bool,
    each: BTreeMap<usize, Lookup>,
    #[cfg(test)]
    pub(super) stand_in: Option<(Look, Waits)>,
}

impl Lookups {
    pub(super) fn ask(&mut self, browsers: usize) -> Vec<usize> {
        (0..browsers)
            .filter(|at| {
                let lookup = self.each.entry(*at).or_default();
                lookup.asked_again = lookup.looking;
                !std::mem::replace(&mut lookup.looking, true)
            })
            .collect()
    }

    pub(super) fn show(&mut self) -> bool {
        !std::mem::replace(&mut self.shown, true)
    }

    pub(super) fn answered(&mut self, at: usize, answer: Answer) -> bool {
        let lookup = self.each.entry(at).or_default();
        let changed = lookup.late || lookup.answer != answer;
        lookup.late = false;
        lookup.looking = false;
        lookup.answer = answer;
        changed && self.shown
    }

    pub(super) fn ask_once_more(&mut self, at: usize) -> bool {
        let lookup = self.each.entry(at).or_default();
        let again = std::mem::take(&mut lookup.asked_again);
        lookup.looking |= again;
        again
    }

    pub(super) fn give_up_waiting(&mut self, left: &BTreeSet<usize>) {
        for at in left {
            if let Some(lookup) = self.each.get_mut(at) {
                lookup.late = lookup.looking;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn still_looking(&self) -> Vec<&'static str> {
        self.each
            .iter()
            .filter(|(_, lookup)| lookup.looking)
            .map(|(at, _)| BROWSERS[*at].id)
            .collect()
    }

    pub fn found(&self) -> Option<Vec<ImportBrowser>> {
        self.shown.then(|| {
            each_profile_once(
                self.each
                    .values()
                    .filter_map(|lookup| match &lookup.answer {
                        Answer::Found(listed) => Some((**listed).clone()),
                        Answer::Unknown | Answer::NothingThere | Answer::Failed => None,
                    }),
            )
        })
    }

    pub fn unread(&self) -> Vec<UnreadBrowser> {
        self.each
            .iter()
            .filter(|_| self.shown)
            .filter_map(|(at, lookup)| {
                let reason = match lookup.answer {
                    Answer::Found(_) => return None,
                    _ if lookup.late => UnreadReason::NoAnswer,
                    Answer::Failed => UnreadReason::Failed,
                    Answer::Unknown => UnreadReason::Looking,
                    Answer::NothingThere => return None,
                };
                let browser = BROWSERS.get(*at)?;
                Some(UnreadBrowser {
                    id: browser.id.to_owned(),
                    name: browser.name.to_owned(),
                    reason,
                })
            })
            .collect()
    }
}

pub fn refresh_browsers(coordinator: &AppCoordinator) {
    #[cfg(test)]
    {
        let stand_in = coordinator.bridge.lock().import_lookups.stand_in.clone();
        if let Some((look, waits)) = stand_in {
            return refresh_with(coordinator, &look, &waits);
        }
    }
    refresh_with(coordinator, &Look::Home(user_home()), &WAITS);
}

pub(super) fn refresh_with(coordinator: &AppCoordinator, look: &Look, waits: &Waits) {
    let asked = coordinator.bridge.lock().import_lookups.ask(BROWSERS.len());
    look_up(coordinator, asked, look, waits);
}

fn look_up(coordinator: &AppCoordinator, asked: Vec<usize>, look: &Look, waits: &Waits) {
    if asked.is_empty() {
        return;
    }
    let (done, heard) = channel();
    #[cfg(test)]
    waits.watched_by(&done);
    for at in asked.iter().copied() {
        let carried = crate::counted::carried();
        let me = coordinator.weak();
        let (own_look, own_waits, done_too) = (look.clone(), waits.clone(), done.clone());
        let spawned = std::thread::Builder::new()
            .name("ardia-import-lookup".into())
            .spawn(move || {
                let _counting = carried.enter();
                let answer = match catch_unwind(AssertUnwindSafe(|| own_look.at(&BROWSERS[at]))) {
                    Ok(Some(browser)) => Answer::Found(Box::new(browser)),
                    Ok(None) => Answer::NothingThere,
                    Err(_) => Answer::Failed,
                };
                tell(&me, move |coordinator| {
                    take_answer(coordinator, at, answer, &own_look, &own_waits);
                });
                let _ = done_too.send(Heard::Answer(at));
            });
        if let Err(problem) = spawned {
            log::warn!("{} couldn't be looked up: {problem}", BROWSERS[at].id);
            take_answer(coordinator, at, Answer::Failed, look, waits);
            let _ = done.send(Heard::Answer(at));
        }
    }
    drop(done);
    let me = coordinator.weak();
    let own_waits = waits.clone();
    let carried = crate::counted::carried();
    let watched = std::thread::Builder::new()
        .name("ardia-import-browsers".into())
        .spawn(move || {
            let _counting = carried.enter();
            watch(&me, &heard, asked.into_iter().collect(), &own_waits);
        });
    if let Err(problem) = watched {
        log::warn!("the search for other browsers isn't timed: {problem}");
        show(coordinator);
    }
}

fn watch(
    me: &Weak<AppCoordinator>,
    heard: &Receiver<Heard>,
    mut left: BTreeSet<usize>,
    waits: &Waits,
) {
    let started = Instant::now();
    let mut shown = false;
    while !left.is_empty() {
        match waits.next(heard, started, shown) {
            Heard::Answer(at) => {
                left.remove(&at);
            }
            Heard::TimeUp if !shown => {
                shown = true;
                tell(me, show);
            }
            Heard::TimeUp => {
                tell(me, move |coordinator| {
                    coordinator
                        .bridge
                        .lock()
                        .import_lookups
                        .give_up_waiting(&left);
                    coordinator.signal.emit(HostTopics::IMPORT);
                });
                return;
            }
        }
    }
    if !shown {
        tell(me, show);
    }
}

fn tell(me: &Weak<AppCoordinator>, what: impl FnOnce(&AppCoordinator) + Send + 'static) {
    if let Some(coordinator) = me.upgrade() {
        coordinator.post(what);
    }
}

fn show(coordinator: &AppCoordinator) {
    if coordinator.bridge.lock().import_lookups.show() {
        coordinator.signal.emit(HostTopics::IMPORT);
    }
}

fn take_answer(
    coordinator: &AppCoordinator,
    at: usize,
    answer: Answer,
    look: &Look,
    waits: &Waits,
) {
    let (changed, again) = {
        let mut bridge = coordinator.bridge.lock();
        let lookups = &mut bridge.import_lookups;
        (lookups.answered(at, answer), lookups.ask_once_more(at))
    };
    if again {
        look_up(coordinator, vec![at], look, waits);
    }
    if changed {
        coordinator.signal.emit(HostTopics::IMPORT);
    }
}
