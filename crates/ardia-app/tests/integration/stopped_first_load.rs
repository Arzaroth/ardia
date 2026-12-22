use ardia_app::CoordinatorConfig;
use ardia_app::control_scope::ControlScope;
use ardia_engine::{EngineTabId, MockBrowserEngine};
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::TabPin;
use ardia_state::persistence::session::LoadOptions;
use ardia_state::tabs::is_blank_address;
use ardia_state::{BrowserStore, DataDir, TabId};
use ardia_ui::{HostCommand, UiHost};
use serde_json::json;

use crate::common::{Harness, fresh_store};

const HOME: &str = "https://home.example/";
const FIRST: &str = "https://first.example/";
const SECOND: &str = "https://second.example/";
const OWNER: &str = "https://owner.example";
const STEPS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    Blank,
    Address,
    PinOpenedBlank,
    Restored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    First,
    Second,
    Stop,
    Finish,
    Reload,
    Back,
    Crash,
    OwnedBlank,
}

const ALL: [Step; 8] = [
    Step::First,
    Step::Second,
    Step::Stop,
    Step::Finish,
    Step::Reload,
    Step::Back,
    Step::Crash,
    Step::OwnedBlank,
];

struct Walk<'a> {
    h: &'a Harness,
    tab: TabId,
    page: EngineTabId,
    asked: Option<&'static str>,
    owned: bool,
}

fn harness(reports_initial: bool) -> Harness {
    let engine = MockBrowserEngine::started();
    engine.load_slowly(reports_initial);
    engine.set_service_handler("ac_tab_restore_take", |_, _| {
        Ok(json!({ "state": format!("[\"{FIRST}\",\"{HOME}\"]") }))
    });
    Harness::started(
        fresh_store("stopped-first-load"),
        engine,
        CoordinatorConfig::default(),
    )
}

fn blank(address: Option<&str>) -> bool {
    address.is_none_or(is_blank_address)
}

impl<'a> Walk<'a> {
    fn restored(h: &'a Harness) -> Self {
        let closed = h.open_active(HOME);
        h.engine.finish_slow_load_of(h.live(&closed));
        h.pump();
        h.act(Action::CloseTabs {
            tabs: vec![closed.clone()],
            last_closes_window: false,
        });
        h.app.run_command("reopenClosedTab", None).unwrap();
        h.pump();
        let tab = h.active(&h.window());
        assert_ne!(tab, closed, "the closed tab comes back as a new one");
        let page = h.live(&tab);
        assert_eq!(h.engine.page_address(page).as_deref(), Some(HOME));
        assert_eq!(
            h.engine.loading_address(page).as_deref(),
            Some(HOME),
            "a restored page loads again before it shows"
        );
        Self {
            h,
            tab,
            page,
            asked: Some(HOME),
            owned: false,
        }
    }

    fn begin(h: &'a Harness, start: Start) -> Self {
        if start == Start::Restored {
            return Self::restored(h);
        }
        let tab = h
            .app
            .dispatch_action(Action::NewTab {
                window: h.window(),
                tab: NewTab {
                    url: (start == Start::Address).then(|| HOME.to_owned()),
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        h.act(Action::ActivateTab { tab: tab.clone() });
        let page = h.live(&tab);
        let mut walk = Self {
            h,
            tab,
            page,
            asked: (start == Start::Address).then_some(HOME),
            owned: false,
        };
        if start == Start::PinOpenedBlank {
            walk.go(HOME);
            h.act(Action::SetPin {
                tab: walk.tab.clone(),
                pin: Some(TabPin::TILE),
            });
        }
        walk
    }

    fn send(&self, command: HostCommand) {
        self.h.app.send(command);
        self.h.pump();
    }

    fn go(&mut self, url: &'static str) {
        self.h.act(Action::Navigate {
            tab: self.tab.clone(),
            input: url.to_owned(),
        });
        self.asked = Some(url);
    }

    fn take(&mut self, step: Step) -> bool {
        let shown = self.h.engine.page_address(self.page);
        let loading = self.h.engine.loading_address(self.page);
        match step {
            Step::First => self.go(FIRST),
            Step::Second => self.go(SECOND),
            Step::Stop => self.send(HostCommand::StopLoading(self.tab.clone())),
            Step::Reload => self.send(HostCommand::Reload(self.tab.clone(), false)),
            Step::Finish if loading.is_some() => {
                self.h.engine.finish_slow_load_of(self.page);
                self.h.pump();
                self.owned = false;
            }
            Step::Back
                if self
                    .h
                    .state()
                    .tab(self.tab.as_str())
                    .unwrap()
                    .live
                    .can_go_back =>
            {
                self.send(HostCommand::GoBack(self.tab.clone()));
                self.owned = false;
                if blank(self.h.engine.page_address(self.page).as_deref()) {
                    self.asked = None;
                }
            }
            Step::Crash => {
                self.h.engine.simulate_renderer_crash(self.page).unwrap();
                self.h.pump();
            }
            Step::OwnedBlank if shown.as_deref() == Some("about:blank") && loading.is_none() => {
                self.h
                    .engine
                    .replace_with_another_blank_page(self.page, Some(OWNER));
                self.h.pump();
                self.owned = true;
                self.asked = None;
            }
            _ => return false,
        }
        true
    }

    fn check_address(&self, path: &[Step]) {
        let address = self.h.url(&self.tab);
        let shown = self.h.engine.page_address(self.page);
        if self.h.engine.loading_address(self.page).is_some() {
            return;
        }
        match shown.filter(|shown| !is_blank_address(shown)) {
            Some(shown) => assert_eq!(
                address, shown,
                "a page on screen shows its own address: {path:?}"
            ),
            None if self.owned => assert!(
                is_blank_address(&address),
                "a blank page a site controls never shows another address: {path:?}"
            ),
            None => assert!(
                is_blank_address(&address) || Some(address.as_str()) == self.asked,
                "a tab that never loaded shows only what it was asked for: {path:?}"
            ),
        }
    }

    fn check_way_out(&self, path: &[Step]) {
        let Some(asked) = self.asked else {
            return;
        };
        let shown = self
            .h
            .engine
            .page_address(self.page)
            .filter(|shown| !is_blank_address(shown));
        self.send(HostCommand::Reload(self.tab.clone(), false));
        let wanted = self
            .h
            .engine
            .loading_address(self.page)
            .or_else(|| self.h.engine.page_address(self.page));
        assert_eq!(
            wanted.as_deref(),
            Some(shown.as_deref().unwrap_or(asked)),
            "Reload always asks for the page on screen or the address the tab was asked for: {path:?}"
        );
        assert!(!is_blank_address(&self.h.url(&self.tab)), "{path:?}");
    }

    fn close(self) {
        self.h.act(Action::CloseTabs {
            tabs: vec![self.tab.clone()],
            last_closes_window: false,
        });
    }
}

fn walk_every_path(start: Start, reports_initial: bool) {
    let _scope = ControlScope::isolated();
    let h = harness(reports_initial);
    let mut walked = 0;
    for length in 0..=STEPS {
        for mut code in 0..ALL.len().pow(length as u32) {
            let path: Vec<Step> = (0..length)
                .map(|_| {
                    let step = ALL[code % ALL.len()];
                    code /= ALL.len();
                    step
                })
                .collect();
            let mut walk = Walk::begin(&h, start);
            let mut possible = true;
            for (index, step) in path.iter().enumerate() {
                possible = walk.take(*step);
                if !possible {
                    break;
                }
                walk.check_address(&path[..=index]);
            }
            if possible {
                walk.check_way_out(&path);
                walked += 1;
            }
            walk.close();
        }
    }
    assert!(walked > 500, "{start:?} walked only {walked} paths");
}

#[test]
fn a_tab_opened_blank_always_has_a_way_back_to_its_address() {
    for reports_initial in [true, false] {
        walk_every_path(Start::Blank, reports_initial);
    }
}

#[test]
fn a_tab_opened_at_an_address_always_has_a_way_back_to_it() {
    for reports_initial in [true, false] {
        walk_every_path(Start::Address, reports_initial);
    }
}

#[test]
fn a_pin_opened_blank_never_loses_the_address_it_was_loading() {
    for reports_initial in [true, false] {
        walk_every_path(Start::PinOpenedBlank, reports_initial);
    }
}

#[test]
fn a_tab_restored_with_its_history_always_has_a_way_back_to_its_page() {
    for reports_initial in [true, false] {
        walk_every_path(Start::Restored, reports_initial);
    }
}

#[test]
fn stopping_a_first_load_keeps_the_address_and_reload_loads_it() {
    for reports_initial in [true, false] {
        let _scope = ControlScope::isolated();
        let h = harness(reports_initial);
        let mut walk = Walk::begin(&h, Start::Blank);
        assert!(walk.take(Step::First));
        assert!(walk.take(Step::Stop));
        assert_eq!(h.url(&walk.tab), FIRST);
        assert_eq!(h.engine.loading_address(walk.page), None);
        assert!(walk.take(Step::Reload));
        assert_eq!(h.engine.loading_address(walk.page).as_deref(), Some(FIRST));
    }
}

#[test]
fn another_blank_page_drops_the_stopped_address() {
    let _scope = ControlScope::isolated();
    let h = harness(true);
    let mut walk = Walk::begin(&h, Start::Blank);
    assert!(walk.take(Step::First));
    assert!(walk.take(Step::Stop));
    h.engine.replace_with_another_blank_page(walk.page, None);
    h.pump();
    assert!(is_blank_address(&h.url(&walk.tab)));
}

#[test]
fn a_blank_page_a_site_controls_never_shows_a_stopped_address() {
    for reports_initial in [true, false] {
        let _scope = ControlScope::isolated();
        let h = harness(reports_initial);
        let mut walk = Walk::begin(&h, Start::Blank);
        for step in [Step::OwnedBlank, Step::Second, Step::Stop] {
            assert!(walk.take(step));
        }
        assert!(is_blank_address(&h.url(&walk.tab)));
        assert!(walk.take(Step::Reload));
        assert_eq!(h.engine.loading_address(walk.page).as_deref(), Some(SECOND));
    }
}

fn relaunched(dir: &std::path::Path, reports_initial: bool) -> Harness {
    let engine = MockBrowserEngine::started();
    engine.load_slowly(reports_initial);
    let (store, _) = BrowserStore::open(DataDir::new(dir), LoadOptions::default()).unwrap();
    Harness::started(store, engine, CoordinatorConfig::default())
}

#[test]
fn a_stopped_tab_comes_back_at_its_address_after_a_relaunch() {
    for start in [Start::Blank, Start::PinOpenedBlank] {
        for reports_initial in [true, false] {
            let _scope = ControlScope::isolated();
            let dir = tempfile::tempdir().unwrap();
            let h = relaunched(dir.path(), reports_initial);
            let mut walk = Walk::begin(&h, start);
            if start == Start::Blank {
                assert!(walk.take(Step::First));
            }
            assert!(walk.take(Step::Stop));
            let asked = walk.asked.expect("an address was asked for");
            let tab = walk.tab.clone();
            assert_eq!(h.url(&tab), asked, "{start:?} before the quit");
            h.engine.quit().unwrap();
            h.pump();
            assert!(!h.app.store().has_unsaved_changes(), "the quit saves");
            drop(h);

            let h = relaunched(dir.path(), reports_initial);
            assert_eq!(h.url(&tab), asked, "{start:?} after the relaunch");
            h.act(Action::ActivateTab { tab: tab.clone() });
            assert_eq!(
                h.engine.loading_address(h.live(&tab)).as_deref(),
                Some(asked),
                "{start:?} loads its address again"
            );
        }
    }
}
