use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::control_scope::{ControlScope, Entered};
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, EngineEvent, EngineTabId, MockBrowserEngine};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::IdGen;
use ardia_state::model::{PageKind, TabPage, TabPin};
use ardia_state::tabs::Tab;
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_state::{BrowserState, BrowserStore, TabId, WindowId};
use ardia_ui::UiHost;

use crate::common::fresh_state;

pub(super) fn shared_pin_state() -> (BrowserState, WindowId, WindowId) {
    let mut s = fresh_state();
    let ids = IdGen::with_launch("seed");
    let w1 = s
        .apply(
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            },
            0,
            &ids,
        )
        .expect("a window opens")
        .window
        .expect("the new window");
    let profile = s.windows[&w1].profile_id.clone();
    let w2 = WindowId::new("w-second");
    let mut held = Tab::new(
        TabId::new("pin-a"),
        w1.clone(),
        profile.clone(),
        "https://mail.example.com/",
        10,
    );
    held.pin = Some(TabPin::TILE);
    held.title = "Mail".into();
    let mut copy = Tab::new(
        TabId::new("pin-b"),
        w2.clone(),
        profile.clone(),
        "https://mail.example.com/",
        0,
    );
    copy.pin = Some(TabPin::TILE);
    copy.pin_key = Some("pin-a".into());
    copy.page = TabPage::ASLEEP;
    let other = Tab::new(
        TabId::new("plain"),
        w2.clone(),
        profile.clone(),
        "https://x.example.com/",
        0,
    );
    let tabs = Arc::make_mut(&mut s.tabs);
    for t in [held, copy, other] {
        tabs.insert(t.id.clone(), Arc::new(t));
    }
    let mut first = (*s.windows[&w1]).clone();
    first.tab_ids.insert(0, TabId::new("pin-a"));
    first
        .active_tab_ids
        .insert(profile.clone(), TabId::new("pin-a"));
    let mut second = BrowserWindow::new(w2.clone(), WindowKind::Main, profile.clone(), 0);
    second.tab_ids = vec![TabId::new("pin-b"), TabId::new("plain")];
    second.active_tab_ids.insert(profile, TabId::new("plain"));
    let windows = Arc::make_mut(&mut s.windows);
    windows.insert(w1.clone(), Arc::new(first));
    windows.insert(w2.clone(), Arc::new(second));
    Arc::make_mut(&mut s.window_order).push(w2.clone());
    Arc::make_mut(&mut s.focus_order).push(w2.clone());
    (s, w1, w2)
}

fn pump(app: &AppCoordinator) {
    for _ in 0..16 {
        app.poll_parked();
        if app.pump().rounds == 0 && app.poll_parked() == 0 {
            break;
        }
    }
}

struct SharedPin {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    first: WindowId,
    second: WindowId,
    neighbour: TabId,
    live: EngineTabId,
    _scope: Entered,
}

impl SharedPin {
    fn new() -> Self {
        let scope = ControlScope::isolated();
        let (state, first, second) = shared_pin_state();
        let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch("pin")));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
        let clicked = Instant::now();
        app.set_clock(move || clicked);
        app.set_waker(|| {});
        app.start();
        pump(&app);
        let neighbour = app
            .dispatch_action(Action::NewTab {
                window: first.clone(),
                tab: NewTab {
                    url: Some("https://beta.example.com/".into()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a neighbour opens")
            .tab
            .expect("the neighbour");
        pump(&app);
        let live = app
            .engine_tab(&TabId::new("pin-a"))
            .expect("the pin has a page");
        assert!(app.engine_tab(&neighbour).is_some());
        app.set_clock(move || clicked + Duration::from_secs(10));
        Self {
            app,
            engine,
            first,
            second,
            neighbour,
            live,
            _scope: scope,
        }
    }

    fn active(&self, window: &WindowId) -> TabId {
        self.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|t| t.id.clone())
            .expect("an active tab")
    }

    fn open_the_copy_in(&self, tab: &str) {
        self.app.dispatch(Action::ActivateTab {
            tab: TabId::new(tab),
        });
        pump(&self.app);
    }

    fn chromium_selects_the_neighbour_in_the_first_window(&self) {
        self.engine.emit(EngineEvent::TabActivated {
            window: self.app.engine_window(&self.first).unwrap(),
            tab: self.app.engine_tab(&self.neighbour).unwrap(),
        });
        pump(&self.app);
    }
}

#[test]
fn activating_a_pinned_copy_moves_the_live_page_and_freezes_the_other_window() {
    let _scope = ControlScope::isolated();
    let (state, w1, w2) = shared_pin_state();
    let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch("pin")));
    let engine = Arc::new(MockBrowserEngine::started());
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
    let clicked = Instant::now();
    app.set_clock(move || clicked);
    app.set_waker(|| {});
    app.start();
    pump(&app);
    let live = app
        .engine_tab(&TabId::new("pin-a"))
        .expect("the pin has a page");
    assert!(app.engine_tab(&TabId::new("pin-b")).is_none());

    app.dispatch(Action::ActivateTab {
        tab: TabId::new("pin-b"),
    });
    pump(&app);

    let s = app.store().snapshot();
    assert_eq!(s.tabs[&TabId::new("pin-a")].window_id, w2);
    assert_eq!(
        s.active_tab(w2.as_str()).map(|t| t.id.as_str()),
        Some("pin-a")
    );
    assert_eq!(s.tabs[&TabId::new("pin-b")].window_id, w1);
    assert_eq!(
        s.tabs[&TabId::new("pin-b")].page.kind,
        PageKind::Frozen {
            holder: TabId::new("pin-a")
        }
    );
    assert_eq!(app.engine_tab(&TabId::new("pin-a")), Some(live));
    assert!(
        app.engine_tab(&TabId::new("pin-b")).is_none(),
        "a frozen copy never opens its own page"
    );
    assert!(app.frozen_picture(&w2).is_none());

    let window = app.engine_window(&w2).unwrap();
    let previous = app.engine_tab(&TabId::new("plain")).unwrap();
    assert_eq!(engine.active_tab(window), Some(live));
    app.set_clock(move || clicked + Duration::from_millis(35));
    engine.activate_tab(window, previous).unwrap();
    pump(&app);
    assert_eq!(
        app.store()
            .snapshot()
            .active_tab(w2.as_str())
            .map(|t| t.id.as_str()),
        Some("pin-a"),
        "a late selection must not undo the switch to the live pin"
    );
    assert_eq!(engine.active_tab(window), Some(live));
}

#[test]
fn a_copy_of_a_frozen_pin_clones_the_tab_holding_its_page() {
    let (state, w1, _) = shared_pin_state();
    let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch("pin")));
    let engine = Arc::new(MockBrowserEngine::started());
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
    app.set_waker(|| {});
    app.start();
    pump(&app);
    let live = app
        .engine_tab(&TabId::new("pin-a"))
        .expect("the pin has a page");
    engine
        .load_url(live, "https://mail.example.com/inbox", true)
        .expect("the pin moves on");
    pump(&app);
    app.dispatch(Action::ActivateTab {
        tab: TabId::new("pin-b"),
    });
    pump(&app);
    assert!(matches!(
        app.store().snapshot().tabs[&TabId::new("pin-b")].page.kind,
        PageKind::Frozen { .. }
    ));

    let copy = app
        .dispatch_action(Action::DuplicateTab {
            tab: TabId::new("pin-b"),
            background: true,
        })
        .expect("the copy is made")
        .tab
        .expect("the copy");
    pump(&app);

    let urls = |tab| {
        engine
            .navigation_entries(tab)
            .expect("its history")
            .into_iter()
            .map(|entry| entry.url)
            .collect::<Vec<_>>()
    };
    let copied = app.engine_tab(&copy).expect("the copy has a page");
    assert_eq!(urls(copied), urls(live));
    assert!(urls(copied).len() > 1, "the history comes along");
    assert_eq!(app.store().snapshot().tabs[&copy].window_id, w1);
}

#[test]
fn the_window_that_gave_its_pin_away_keeps_showing_the_frozen_copy() {
    let h = SharedPin::new();
    h.open_the_copy_in("pin-b");
    let frozen = TabId::new("pin-b");
    assert_eq!(h.active(&h.first), frozen);
    assert_eq!(h.active(&h.second), TabId::new("pin-a"));

    h.chromium_selects_the_neighbour_in_the_first_window();

    assert_eq!(
        h.active(&h.first),
        frozen,
        "Chromium picks a neighbour when the page leaves its strip, and the window stays on the frozen copy"
    );
    assert!(matches!(
        h.app.store().snapshot().tabs[&frozen].page.kind,
        PageKind::Frozen { .. }
    ));
    assert_eq!(h.active(&h.second), TabId::new("pin-a"));
}

#[test]
fn opening_the_pin_in_the_first_window_again_brings_the_live_page_back() {
    let h = SharedPin::new();
    h.open_the_copy_in("pin-b");
    assert_eq!(h.active(&h.first), TabId::new("pin-b"));

    h.open_the_copy_in("pin-b");

    let state = h.app.store().snapshot();
    assert_eq!(state.tabs[&TabId::new("pin-a")].window_id, h.first);
    assert_eq!(h.active(&h.first), TabId::new("pin-a"));
    assert_eq!(h.app.engine_tab(&TabId::new("pin-a")), Some(h.live));
    assert_eq!(
        h.engine.active_tab(h.app.engine_window(&h.first).unwrap()),
        Some(h.live),
        "the page that came back is the one the first window's strip shows"
    );
}

#[test]
fn the_pin_comes_back_live_after_chromium_picked_a_neighbour_meanwhile() {
    let h = SharedPin::new();
    h.open_the_copy_in("pin-b");
    h.chromium_selects_the_neighbour_in_the_first_window();
    assert_eq!(h.active(&h.first), TabId::new("pin-b"));

    h.open_the_copy_in("pin-b");

    assert_eq!(h.active(&h.first), TabId::new("pin-a"));
    assert_eq!(
        h.engine.active_tab(h.app.engine_window(&h.first).unwrap()),
        Some(h.live)
    );
    assert_eq!(h.active(&h.second), TabId::new("pin-b"));
}
