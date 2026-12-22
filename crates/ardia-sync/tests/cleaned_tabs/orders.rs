use ardia_state::model::TabPage;

use super::*;

const PAGE: &str = "https://kept.example/";
const READ_ON: &str = "https://kept.example/read-on";
const STEPS: usize = 5;
const SHOWN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    CleanUp,
    Undo,
    CloseElsewhere,
    ReopenElsewhere,
    EditElsewhere,
    SyncHere,
    SyncThere,
    WeekPasses,
}

use Step::*;

const WITHIN_A_WEEK: [Step; 7] = [
    CleanUp,
    Undo,
    CloseElsewhere,
    ReopenElsewhere,
    EditElsewhere,
    SyncHere,
    SyncThere,
];
const OVER_WEEKS: [Step; 7] = [
    CleanUp,
    Undo,
    CloseElsewhere,
    ReopenElsewhere,
    SyncHere,
    SyncThere,
    WeekPasses,
];

struct Run {
    pair: Pair,
    cleaned: Keys,
    closed_there: Keys,
    undone: Option<String>,
    reopened: Option<String>,
    used_there: Option<String>,
    use_was_sent: bool,
}

fn on_page(device: &Device) -> Vec<(TabId, String)> {
    let state = device.state();
    let tabs = state.tabs.values().filter(|t| t.url.starts_with(PAGE));
    tabs.map(|t| (t.id.clone(), t.pin_key().to_owned()))
        .collect()
}

impl Run {
    fn new() -> Run {
        let mut pair = Pair::new();
        pair.here.open(&pair.here.window(), PAGE);
        pair.settle();
        assert_eq!(on_page(&pair.there).len(), 1);
        Run {
            pair,
            cleaned: Keys::new(),
            closed_there: Keys::new(),
            undone: None,
            reopened: None,
            used_there: None,
            use_was_sent: false,
        }
    }

    fn forget(&mut self, keys: &Keys) {
        let gone = |key: &String| keys.contains(key);
        self.undone = self.undone.take().filter(|k| !gone(k));
        self.reopened = self.reopened.take().filter(|k| !gone(k));
    }

    fn stop_expecting_use(&mut self, keys: &Keys) {
        self.used_there = self.used_there.take().filter(|k| !keys.contains(k));
    }

    fn take(&mut self, step: Step) -> bool {
        match step {
            CleanUp => {
                let tabs: Vec<TabId> = on_page(&self.pair.here).into_iter().map(|t| t.0).collect();
                if tabs.is_empty() {
                    return false;
                }
                self.pair.here.show_home();
                let cleaned = self.pair.here.clean(tabs);
                self.forget(&cleaned);
                if self.use_was_sent {
                    self.stop_expecting_use(&cleaned);
                }
                self.cleaned.extend(cleaned);
            }
            Undo => {
                let state = self.pair.here.state();
                let Some(entry) = state.closed.cleaned_tabs.last() else {
                    return false;
                };
                let before = on_page(&self.pair.here);
                self.pair.here.act(Action::RestoreClosed {
                    id: entry.id.clone(),
                    window: Some(entry.window_id.clone()),
                });
                let after = on_page(&self.pair.here);
                let back = after.into_iter().find(|t| !before.contains(t)).unwrap().1;
                self.cleaned.remove(&back);
                self.undone = Some(back).filter(|k| !self.closed_there.contains(k));
            }
            CloseElsewhere => {
                let (tabs, keys): (Vec<TabId>, Keys) =
                    on_page(&self.pair.there).into_iter().unzip();
                if tabs.is_empty() {
                    return false;
                }
                self.pair.there.show_home();
                self.pair.there.act(Action::CloseTabs {
                    tabs,
                    last_closes_window: false,
                });
                self.forget(&keys);
                self.stop_expecting_use(&keys);
                self.closed_there.extend(keys);
            }
            ReopenElsewhere => {
                let state = self.pair.there.state();
                let mut closed = state.closed.tabs.iter().rev();
                let Some(entry) = closed.find(|c| c.tab.url.starts_with(PAGE)) else {
                    return false;
                };
                let before = on_page(&self.pair.there);
                self.pair.there.act(Action::RestoreClosed {
                    id: entry.id.clone(),
                    window: Some(entry.window_id.clone()),
                });
                let after = on_page(&self.pair.there);
                self.reopened = after.into_iter().find(|t| !before.contains(t)).map(|t| t.1);
            }
            EditElsewhere => {
                let there = &self.pair.there;
                let mut next = (*there.state()).clone();
                let tabs = Arc::make_mut(&mut next.tabs);
                let Some((id, key)) = on_page(there).into_iter().next() else {
                    return false;
                };
                let tab = Arc::make_mut(tabs.get_mut(&id).unwrap());
                if tab.url == READ_ON {
                    return false;
                }
                tab.url = READ_ON.into();
                tab.page = TabPage::LOADED;
                tab.last_active_at = there.now();
                there.store.replace(next);
                self.cleaned.remove(&key);
                self.used_there = Some(key);
                self.use_was_sent = false;
            }
            SyncHere => self.pair.here.sync(&self.pair.folder),
            SyncThere => {
                self.pair.there.sync(&self.pair.folder);
                self.use_was_sent = true;
            }
            WeekPasses => {
                self.pair.pass(8 * DAY);
                self.pair.here.relaunch();
            }
        }
        true
    }

    fn problem(&mut self) -> Option<String> {
        for _ in 0..2 {
            self.pair.settle();
        }
        let back = self.pair.here.open_again(&self.cleaned);
        if !back.is_empty() {
            return Some("the cleaned tab came back by itself".into());
        }
        for device in [&self.pair.here, &self.pair.there] {
            let keys = device.keys();
            let distinct: Keys = keys.iter().cloned().collect();
            if keys.len() != distinct.len() {
                return Some(format!("a tab is open twice on {}", device.name));
            }
        }
        let holds = |device: &Device, key: &String| device.keys().contains(key);
        if self
            .undone
            .as_ref()
            .is_some_and(|k| !holds(&self.pair.here, k))
        {
            return Some("the tab Undo brought back is gone again".into());
        }
        if self.reopened.is_some() && on_page(&self.pair.there).is_empty() {
            return Some("the tab opened again elsewhere was deleted".into());
        }
        if self
            .used_there
            .as_ref()
            .is_some_and(|k| !holds(&self.pair.there, k))
        {
            return Some("the tab in use elsewhere was deleted".into());
        }
        let writes = self.pair.folder.writes();
        self.pair.settle();
        (self.pair.folder.writes() != writes).then(|| "the two devices never settle".into())
    }
}

enum Replay {
    NotPossible,
    Fine,
    Wrong(String),
}

fn replay(trail: &[Step]) -> Replay {
    let mut run = Run::new();
    for step in trail {
        if !run.take(*step) {
            return Replay::NotPossible;
        }
    }
    run.problem().map_or(Replay::Fine, Replay::Wrong)
}

#[derive(Default)]
struct Walk {
    orders: usize,
    wrong: Vec<(Vec<Step>, String)>,
}

impl Walk {
    fn extend(&mut self, steps: &[Step], trail: &mut Vec<Step>) {
        for step in steps {
            let waits = matches!(step, SyncHere | SyncThere | WeekPasses);
            if waits && trail.last() == Some(step) {
                continue;
            }
            trail.push(*step);
            match replay(trail) {
                Replay::NotPossible => {}
                Replay::Wrong(problem) => {
                    self.orders += 1;
                    self.wrong.push((trail.clone(), problem));
                }
                Replay::Fine => {
                    self.orders += 1;
                    if trail.len() < STEPS {
                        self.extend(steps, trail);
                    }
                }
            }
            trail.pop();
        }
    }
}

fn walk_every_order(steps: &[Step]) {
    let mut walk = Walk::default();
    walk.extend(steps, &mut Vec::new());
    println!("{} orders of {steps:?}", walk.orders);
    walk.wrong.sort_by_key(|(trail, _)| trail.len());
    let shown: Vec<String> = walk
        .wrong
        .iter()
        .take(SHOWN)
        .map(|(trail, problem)| format!("{trail:?}: {problem}"))
        .collect();
    assert!(
        shown.is_empty(),
        "{} of {} orders go wrong, the shortest first:\n{}",
        walk.wrong.len(),
        walk.orders,
        shown.join("\n")
    );
    assert!(walk.orders > 500, "only {} orders ran", walk.orders);
}

#[test]
fn every_order_of_clean_up_undo_close_reopen_edit_and_sync() {
    walk_every_order(&WITHIN_A_WEEK);
}

#[test]
fn every_order_with_weeks_between() {
    walk_every_order(&OVER_WEEKS);
}
