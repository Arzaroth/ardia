mod common;

use ardia_mobile_store::tabs::{Delta, OpenRequest, TabOrigin, TabSpaces, TabsData};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::{ProfileId, TabId, WindowId};
use ardia_state::settings::AfterClosingTab;
use common::{World, check_invariants};
use std::collections::HashSet;

struct ParityHarness {
    world: World,
    window: WindowId,
    mobile: TabsData,
    now: i64,
    next_id: usize,
    desktop_profiles: Vec<ProfileId>,
    mobile_spaces: Vec<String>,
    active_space_idx: usize,
}

impl ParityHarness {
    fn new(desktop_policy: AfterClosingTab, initial_urls: &[&str]) -> Self {
        let mut world = World::new();
        world.set_setting("afterClosingTab", desktop_policy);
        let window = world.open();
        let initial_blank = world.active(&window);
        let default_profile = world.default_profile();

        let mut harness = Self {
            world,
            window,
            mobile: TabsData::default(),
            now: 1_000,
            next_id: 0,
            desktop_profiles: vec![default_profile],
            mobile_spaces: vec!["space-0".to_owned()],
            active_space_idx: 0,
        };

        for url in initial_urls {
            harness.open_tab(url, true);
        }
        harness.world.close(&[&initial_blank]);
        if let Some(last) = initial_urls.last() {
            harness.select_url(last);
        }
        harness.assert_invariants();
        harness
    }

    fn add_space(&mut self, name: &str) -> usize {
        let profile = self.world.create_profile(name);
        self.desktop_profiles.push(profile);
        let space_id = format!("space-{}", self.mobile_spaces.len());
        self.mobile_spaces.push(space_id);
        let spaces = TabSpaces {
            current: Some(self.mobile_spaces[self.active_space_idx].clone()),
            default_id: Some(self.mobile_spaces[0].clone()),
            known: self.mobile_spaces.clone(),
        };
        self.mobile.set_spaces(spaces);
        self.desktop_profiles.len() - 1
    }

    fn switch_space(&mut self, idx: usize) {
        self.active_space_idx = idx;
        let profile = self.desktop_profiles[idx].clone();
        self.world.act(Action::SwitchProfile {
            window: self.window.clone(),
            profile,
        });
        let spaces = TabSpaces {
            current: Some(self.mobile_spaces[idx].clone()),
            default_id: Some(self.mobile_spaces[0].clone()),
            known: self.mobile_spaces.clone(),
        };
        self.mobile.set_spaces(spaces);
    }

    fn open_tab(&mut self, url: &str, selecting: bool) {
        self.now += 100;
        let index = self.world.state.windows[&self.window].tab_ids.len();
        let profile = self.desktop_profiles[self.active_space_idx].clone();
        self.world.act(Action::NewTab {
            window: self.window.clone(),
            tab: NewTab {
                url: Some(url.to_owned()),
                profile: Some(profile),
                index: Some(index),
                background: !selecting,
                ..NewTab::default()
            },
        });
        let id = format!("m-{}", self.next_id);
        self.next_id += 1;
        let mut req = OpenRequest::new(url, TabOrigin::Typed);
        req.selecting = selecting;
        if self.mobile_spaces.len() > 1 {
            req.space_id = Some(self.mobile_spaces[self.active_space_idx].clone());
        }
        let mut delta = Delta::default();
        self.mobile.open_tab(&req, self.now, id, &mut delta);
    }

    fn desktop_tab_id(&self, url: &str) -> TabId {
        self.world
            .state
            .view_tabs(self.window.as_str(), None)
            .into_iter()
            .find(|t| t.url == url)
            .map(|t| t.id.clone())
            .unwrap_or_else(|| panic!("desktop tab not found for {url}"))
    }

    fn mobile_tab_id(&self, url: &str) -> String {
        self.mobile
            .space_tabs()
            .find(|t| t.url == url)
            .map(|t| t.id.clone())
            .unwrap_or_else(|| panic!("mobile tab not found for {url}"))
    }

    fn select_url(&mut self, url: &str) {
        self.now += 100;
        let desktop_id = self.desktop_tab_id(url);
        self.world.act(Action::ActivateTab { tab: desktop_id });
        let mobile_id = self.mobile_tab_id(url);
        let mut delta = Delta::default();
        self.mobile
            .select(Some(mobile_id.as_str()), self.now, &mut delta);
    }

    fn close_urls(&mut self, urls: &[&str]) {
        self.now += 100;
        let desktop_ids: Vec<TabId> = urls.iter().map(|url| self.desktop_tab_id(url)).collect();
        self.world.act(Action::CloseTabs {
            tabs: desktop_ids,
            last_closes_window: false,
        });
        let mobile_ids: Vec<String> = urls.iter().map(|url| self.mobile_tab_id(url)).collect();
        let mut delta = Delta::default();
        self.mobile
            .archive_tabs(&mobile_ids, true, self.now, &mut delta);
    }

    fn reopen_single(&mut self) {
        self.now += 100;
        let _ = self.world.try_act(Action::ReopenClosed {
            window: Some(self.window.clone()),
        });
        let mut delta = Delta::default();
        self.mobile.reopen_last_closed(self.now, &mut delta);
    }

    fn desktop_urls(&self) -> Vec<String> {
        self.world.urls(&self.window)
    }

    fn mobile_urls(&self) -> Vec<String> {
        self.mobile.space_tabs().map(|t| t.url.clone()).collect()
    }

    fn desktop_active_url(&self) -> Option<String> {
        self.world
            .state
            .active_tab(self.window.as_str())
            .map(|t| t.url.clone())
    }

    fn mobile_active_url(&self) -> Option<String> {
        self.mobile.selected().map(|t| t.url.clone())
    }

    fn assert_invariants(&self) {
        check_invariants(&self.world.state);
        let mut seen = HashSet::new();
        for pair in self.mobile.open.windows(2) {
            assert!(pair[0].position <= pair[1].position);
        }
        for tab in &self.mobile.open {
            assert!(seen.insert(tab.id.as_str()));
        }
        if let Some(selected) = self.mobile.selected_id.as_deref() {
            assert!(
                self.mobile
                    .open
                    .iter()
                    .chain(self.mobile.privates.iter())
                    .any(|tab| tab.id == selected)
            );
        }
    }

    fn assert_parity(&self) {
        self.assert_invariants();
        assert_eq!(self.desktop_urls(), self.mobile_urls());
        assert_eq!(self.desktop_active_url(), self.mobile_active_url());
    }

    fn assert_selection_and_set_parity(&self) {
        self.assert_invariants();
        let mut desktop = self.desktop_urls();
        let mut mobile = self.mobile_urls();
        desktop.sort();
        mobile.sort();
        assert_eq!(desktop, mobile);
        assert_eq!(self.desktop_active_url(), self.mobile_active_url());
    }
}

#[test]
fn close_first_middle_and_last_match_under_tab_below_policy() {
    let urls = [
        "https://a.test/",
        "https://b.test/",
        "https://c.test/",
        "https://d.test/",
    ];
    for (target, expected_active, expected_left) in [
        (
            "https://a.test/",
            "https://b.test/",
            vec!["https://b.test/", "https://c.test/", "https://d.test/"],
        ),
        (
            "https://b.test/",
            "https://c.test/",
            vec!["https://a.test/", "https://c.test/", "https://d.test/"],
        ),
        (
            "https://d.test/",
            "https://c.test/",
            vec!["https://a.test/", "https://b.test/", "https://c.test/"],
        ),
    ] {
        let mut h = ParityHarness::new(AfterClosingTab::TabBelow, &urls);
        h.select_url(target);
        h.assert_parity();
        h.close_urls(&[target]);
        h.assert_parity();
        assert_eq!(h.desktop_active_url().as_deref(), Some(expected_active));
        assert_eq!(
            h.desktop_urls(),
            expected_left
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn explicit_policy_split_tab_above_vs_mobile_below() {
    let urls = ["https://a.test/", "https://b.test/", "https://c.test/"];
    let mut h = ParityHarness::new(AfterClosingTab::TabAbove, &urls);
    h.select_url("https://b.test/");
    h.assert_parity();

    h.close_urls(&["https://b.test/"]);
    h.assert_invariants();
    assert_eq!(h.desktop_urls(), h.mobile_urls());
    assert_eq!(h.desktop_active_url().as_deref(), Some("https://a.test/"));
    assert_eq!(h.mobile_active_url().as_deref(), Some("https://c.test/"));
}

#[test]
fn closing_inactive_tab_preserves_selection_on_both_platforms() {
    let urls = [
        "https://a.test/",
        "https://b.test/",
        "https://c.test/",
        "https://d.test/",
    ];
    let mut h = ParityHarness::new(AfterClosingTab::TabBelow, &urls);
    h.select_url("https://b.test/");
    h.assert_parity();

    h.close_urls(&["https://d.test/"]);
    h.assert_parity();
    assert_eq!(h.desktop_active_url().as_deref(), Some("https://b.test/"));

    h.close_urls(&["https://a.test/"]);
    h.assert_parity();
    assert_eq!(h.desktop_active_url().as_deref(), Some("https://b.test/"));
}

#[test]
fn batch_close_and_reopen_preserve_order_and_selection() {
    let urls = [
        "https://a.test/",
        "https://b.test/",
        "https://c.test/",
        "https://d.test/",
    ];
    let mut single = ParityHarness::new(AfterClosingTab::TabBelow, &urls);
    single.select_url("https://b.test/");
    single.close_urls(&["https://b.test/"]);
    single.assert_parity();
    single.reopen_single();
    single.assert_parity();
    assert_eq!(
        single.desktop_active_url().as_deref(),
        Some("https://b.test/")
    );

    let mut h = ParityHarness::new(AfterClosingTab::TabBelow, &urls);
    h.select_url("https://b.test/");
    h.close_urls(&["https://b.test/", "https://c.test/"]);
    h.assert_parity();
    assert_eq!(h.desktop_active_url().as_deref(), Some("https://d.test/"));

    h.now += 100;
    let mut delta = Delta::default();
    h.mobile.reopen_last_closed(h.now, &mut delta);
    h.world.act(Action::ReopenClosed {
        window: Some(h.window.clone()),
    });
    h.world.act(Action::ReopenClosed {
        window: Some(h.window.clone()),
    });
    h.assert_selection_and_set_parity();
    assert_eq!(h.desktop_active_url().as_deref(), Some("https://b.test/"));
}

#[test]
fn profile_and_space_isolation_match_across_close_and_switch() {
    let mut h = ParityHarness::new(
        AfterClosingTab::TabBelow,
        &["https://p0-a.test/", "https://p0-b.test/"],
    );
    let second = h.add_space("Work");
    h.switch_space(second);
    let initial_work_blank = h.world.active(&h.window);
    h.open_tab("https://p1-a.test/", true);
    h.open_tab("https://p1-b.test/", true);
    h.open_tab("https://p1-c.test/", true);
    h.world.close(&[&initial_work_blank]);
    h.select_url("https://p1-b.test/");
    h.assert_parity();

    h.close_urls(&["https://p1-b.test/"]);
    h.assert_parity();
    assert_eq!(
        h.desktop_active_url().as_deref(),
        Some("https://p1-c.test/")
    );

    h.switch_space(0);
    h.assert_parity();
    assert_eq!(
        h.desktop_urls(),
        vec![
            "https://p0-a.test/".to_owned(),
            "https://p0-b.test/".to_owned()
        ]
    );
    assert_eq!(
        h.desktop_active_url().as_deref(),
        Some("https://p0-b.test/")
    );
}

#[test]
fn bounded_exhaustive_short_sequences_maintain_parity_and_invariants() {
    let initial = ["https://t0.test/", "https://t1.test/", "https://t2.test/"];
    for op0 in 0..5u8 {
        for op1 in 0..5u8 {
            for op2 in 0..5u8 {
                let mut h = ParityHarness::new(AfterClosingTab::TabBelow, &initial);
                let mut fresh = 3usize;
                let mut reopened = false;
                for op in [op0, op1, op2] {
                    let urls = h.desktop_urls();
                    match op {
                        0 => {
                            let url = format!("https://t{fresh}.test/");
                            fresh += 1;
                            h.open_tab(&url, true);
                        }
                        1 => {
                            let target = urls[0].clone();
                            h.select_url(&target);
                        }
                        2 => {
                            if urls.len() > 1 {
                                let target = urls[urls.len() / 2].clone();
                                h.close_urls(&[target.as_str()]);
                            }
                        }
                        3 => {
                            if urls.len() > 1 {
                                let target = urls[urls.len() - 1].clone();
                                h.close_urls(&[target.as_str()]);
                            }
                        }
                        _ => {
                            h.reopen_single();
                            reopened = true;
                        }
                    }
                    if reopened {
                        h.assert_selection_and_set_parity();
                    } else {
                        h.assert_parity();
                    }
                }
            }
        }
    }
}
