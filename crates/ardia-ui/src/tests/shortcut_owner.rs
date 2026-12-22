use ardia_state::{ProfileId, TabId};
use gpui::{
    Focusable as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowHandle, point,
    px,
};

use super::support::{
    Browser, activate, advance_frames as frames, chord, open_settings, send_and_park as send,
};
use crate::msg::{FindMsg, MenuTarget, Msg, RenameTarget};
use crate::settings::SettingsWindowView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaves {
    TabbedButtonHides,
    RenamedTabCloses,
    ProfileSwitchCutsRenameShort,
    SearchTabsCloses,
    FindCloses,
    AddressBarCloses,
    MenuCloses,
    FocusIsDropped,
    FocusedControlIsGone,
    TabSwitches,
    WindowLeavesAndReturns,
}

const LEAVES: [Leaves; 11] = [
    Leaves::TabbedButtonHides,
    Leaves::RenamedTabCloses,
    Leaves::ProfileSwitchCutsRenameShort,
    Leaves::SearchTabsCloses,
    Leaves::FindCloses,
    Leaves::AddressBarCloses,
    Leaves::MenuCloses,
    Leaves::FocusIsDropped,
    Leaves::FocusedControlIsGone,
    Leaves::TabSwitches,
    Leaves::WindowLeavesAndReturns,
];

fn every_run_of_three(symbols: usize) -> Vec<usize> {
    let mut seen = std::collections::HashSet::new();
    let mut sequence = vec![0, 0];
    while let Some(next) = (0..symbols).rev().find(|next| {
        let run = [
            sequence[sequence.len() - 2],
            sequence[sequence.len() - 1],
            *next,
        ];
        seen.insert(run)
    }) {
        sequence.push(next);
    }
    assert_eq!(seen.len(), symbols.pow(3));
    sequence
}

struct Walked {
    browser: Browser,
    profiles: [ProfileId; 2],
    unreached: std::cell::RefCell<std::collections::BTreeSet<String>>,
}

impl Walked {
    fn open(cx: &mut TestAppContext) -> Self {
        let browser = Browser::open_on_with(cx, ardia_state::platform::Platform::Windows, |host| {
            host.enable_viewless_page_slots();
        });
        activate(cx, browser.handle.into());
        let first = browser.profile();
        browser.create_profile(cx, "Work", None);
        let second = browser
            .state()
            .profile_order
            .iter()
            .find(|profile| **profile != first)
            .cloned()
            .expect("two profiles");
        let walked = Self {
            browser,
            profiles: [first, second],
            unreached: Default::default(),
        };
        for profile in walked.profiles.clone() {
            walked.browser.switch_profile(cx, &profile);
            walked.browser.new_tab(cx, "https://first.example/");
            walked.browser.new_tab(cx, "https://second.example/");
        }
        frames(&walked.browser, cx, 2);
        walked
    }

    fn reached(&self, step: &str, reached: bool) {
        if !reached {
            self.unreached.borrow_mut().insert(step.to_owned());
        }
    }

    fn put_address_bar_in(&self, cx: &mut TestAppContext, place: &str) {
        self.browser.patch(
            cx,
            ardia_state::settings::SettingsPatch::new().set("addressBar", place),
        );
        frames(&self.browser, cx, 3);
    }

    fn toggle_sidebar_at_once(&self, cx: &mut TestAppContext) {
        self.browser.toggle_sidebar(cx);
        frames(&self.browser, cx, 1);
        self.browser
            .update(cx, |view, _, _| view.snap_dock(view.dock.target()));
        frames(&self.browser, cx, 3);
    }

    fn hide_sidebar_from_its_menu_button(&self, cx: &mut TestAppContext) {
        let browser = &self.browser;
        self.put_address_bar_in(cx, "sidebar");
        browser.update(cx, |view, window, cx| {
            let root = view.focus.clone();
            window.focus(&root, cx);
        });
        let tabbed = browser.tab_to_app_menu(cx, "tab");
        self.reached("Tab reaches the menu button in the sidebar", tabbed);
        let button = browser.update(cx, |_, window, cx| window.focused(cx));
        self.toggle_sidebar_at_once(cx);
        let gone = browser.update(cx, |_, window, _| {
            button.is_some_and(|button| !button.is_rendered(window))
        });
        self.reached("hiding the sidebar takes its menu button away", gone);
    }

    fn every_step_was_reached(&self) {
        let unreached = self.unreached.borrow();
        assert!(unreached.is_empty(), "never got there: {unreached:#?}");
    }

    fn other_tab(&self) -> TabId {
        let active = self.browser.active();
        super::support::order(&self.browser)
            .into_iter()
            .find(|tab| *tab != active)
            .expect("another tab is open")
    }

    fn rename(&self, cx: &mut TestAppContext, tab: &TabId) {
        send(
            &self.browser,
            cx,
            Msg::Rename(Some(RenameTarget::Tab(tab.clone()))),
        );
        frames(&self.browser, cx, 2);
        let taken = self.browser.update(cx, |view, window, cx| {
            view.rename_input.focus_handle(cx).is_focused(window)
        });
        self.reached("the rename field takes the keyboard", taken);
    }

    fn happen(&self, cx: &mut TestAppContext, leaves: Leaves) {
        let browser = &self.browser;
        match leaves {
            Leaves::TabbedButtonHides => self.hide_sidebar_from_its_menu_button(cx),
            Leaves::RenamedTabCloses => {
                let spare = browser.dispatch_new_tab("https://spare.example/");
                frames(browser, cx, 1);
                let kept = self.other_tab();
                browser.activate_tab(cx, &kept);
                self.rename(cx, &spare);
                browser.close_tabs(cx, vec![spare]);
            }
            Leaves::ProfileSwitchCutsRenameShort => {
                self.rename(cx, &browser.active());
                let shown = browser.profile();
                let next = self.profiles.iter().find(|profile| **profile != shown);
                let next = next.expect("two profiles").clone();
                send(
                    browser,
                    cx,
                    Msg::Store(ardia_state::Action::SwitchProfile {
                        window: browser.window.clone(),
                        profile: next.clone(),
                    }),
                );
                let ended = browser.view(cx, |view| view.ui().rename.is_none());
                self.reached("the profile switches", browser.profile() == next);
                self.reached("the profile switch ends the rename", ended);
            }
            Leaves::SearchTabsCloses => {
                browser.run(cx, "searchTabs");
                let open = || crate::sidebar::search_tabs::is_open(browser.window.as_str());
                self.reached("Search Tabs opens", open());
                browser.keys(cx, "escape");
                self.reached("Search Tabs closes", !open());
            }
            Leaves::FindCloses => {
                send(browser, cx, Msg::Find(FindMsg::Open));
                frames(browser, cx, 2);
                let taken = browser.update(cx, |view, window, cx| {
                    view.find_input.focus_handle(cx).is_focused(window)
                });
                self.reached("find takes the keyboard", taken);
                browser.keys(cx, "escape");
            }
            Leaves::AddressBarCloses => {
                send(browser, cx, Msg::command("focusCommandBar"));
                let open = super::support::bar_open(browser, cx);
                self.reached("the address bar opens", open);
                browser.keys(cx, "escape");
                browser.keys(cx, "escape");
            }
            Leaves::MenuCloses => {
                send(
                    browser,
                    cx,
                    Msg::Menu(Some((
                        MenuTarget::Tab(browser.active()),
                        point(px(60.), px(80.)),
                    ))),
                );
                let open = browser.view(cx, |view| view.ui().menu.is_some());
                self.reached("the menu opens", open);
                browser.keys(cx, "escape");
                let closed = browser.view(cx, |view| view.ui().menu.is_none());
                self.reached("the menu closes", closed);
            }
            Leaves::FocusIsDropped => browser.update(cx, |_, window, cx| {
                window.blur(cx);
                assert!(window.focused(cx).is_none());
            }),
            Leaves::FocusedControlIsGone => browser.update(cx, |_, window, cx| {
                let gone = cx.focus_handle();
                window.focus(&gone, cx);
                assert!(!gone.is_rendered(window));
            }),
            Leaves::TabSwitches => browser.activate_tab(cx, &self.other_tab()),
            Leaves::WindowLeavesAndReturns => {
                VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
                activate(cx, browser.handle.into());
            }
        }
        frames(browser, cx, 1);
    }

    fn tidy(&self, cx: &mut TestAppContext, leaves: Leaves) {
        if leaves == Leaves::TabbedButtonHides {
            self.toggle_sidebar_at_once(cx);
            self.put_address_bar_in(cx, "toolbar");
        }
    }

    fn focus_is_on_nothing(&self, cx: &mut TestAppContext) -> bool {
        self.browser.update(cx, |_, window, cx| {
            window
                .focused(cx)
                .is_none_or(|focus| !focus.is_rendered(window))
        })
    }

    fn dead(&self, cx: &mut TestAppContext) -> Vec<&'static str> {
        let browser = &self.browser;
        let zoom = |browser: &Browser| {
            let state = browser.state();
            state
                .active_tab(browser.window.as_str())
                .expect("a page is shown")
                .zoom
        };
        let mut dead = Vec::new();
        let before = zoom(browser);
        browser.keys(cx, "cmd-=");
        if zoom(browser) == before {
            dead.push("ordinary Ctrl+=");
        } else {
            browser.keys(cx, "cmd--");
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("nothing copied".into()));
        browser.keys(cx, "cmd-shift-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        if copied.is_none_or(|text| text == "nothing copied") {
            dead.push("reserved Ctrl+Shift+C");
        }
        dead
    }
}

#[gpui::test]
fn every_run_of_three_ways_to_lose_focus_leaves_shortcuts_running(cx: &mut TestAppContext) {
    let walked = Walked::open(cx);
    assert_eq!(walked.dead(cx), Vec::<&str>::new(), "before anything");
    let mut trace = Vec::new();
    let mut on_nothing = std::collections::BTreeMap::<String, usize>::new();
    let mut failures = std::collections::BTreeMap::<String, (usize, String)>::new();
    for leaves in every_run_of_three(LEAVES.len())
        .into_iter()
        .map(|index| LEAVES[index])
    {
        trace.push(leaves);
        walked.happen(cx, leaves);
        if walked.focus_is_on_nothing(cx) {
            *on_nothing.entry(format!("{leaves:?}")).or_default() += 1;
        }
        let dead = walked.dead(cx);
        if !dead.is_empty() {
            let recent = &trace[trace.len().saturating_sub(3)..];
            failures
                .entry(format!("{leaves:?}"))
                .or_insert_with(|| (0, format!("{dead:?} after {recent:?}")))
                .0 += 1;
            walked.browser.update(cx, |view, window, cx| {
                let root = view.focus.clone();
                window.focus(&root, cx);
            });
        }
        walked.tidy(cx, leaves);
    }
    eprintln!("focus ended on nothing after: {on_nothing:?}");
    let unreached = walked.unreached.borrow().clone();
    assert!(
        failures.is_empty() && unreached.is_empty(),
        "shortcuts died: {failures:#?}\nnever got there: {unreached:#?}\nfocus ended on nothing after: {on_nothing:?}"
    );
}

#[gpui::test]
fn a_new_tab_opens_after_every_way_to_lose_focus(cx: &mut TestAppContext) {
    let walked = Walked::open(cx);
    let mut dead = Vec::new();
    for leaves in LEAVES {
        walked.happen(cx, leaves);
        let tabs = walked.browser.tab_count();
        walked.browser.keys(cx, "cmd-t");
        frames(&walked.browser, cx, 1);
        let opened =
            walked.browser.tab_count() > tabs || super::support::bar_open(&walked.browser, cx);
        if !opened {
            dead.push(leaves);
        }
        walked.tidy(cx, leaves);
        walked.browser.keys(cx, "escape");
        walked.browser.keys(cx, "escape");
        let page = walked.other_tab();
        walked.browser.activate_tab(cx, &page);
    }
    assert_eq!(
        dead,
        Vec::<Leaves>::new(),
        "Ctrl+T does nothing after these"
    );
    walked.every_step_was_reached();
}

#[gpui::test]
fn the_page_gets_the_keyboard_back_when_focus_is_left_on_nothing(cx: &mut TestAppContext) {
    let walked = Walked::open(cx);
    let mut silent = Vec::new();
    for leaves in [
        Leaves::TabbedButtonHides,
        Leaves::RenamedTabCloses,
        Leaves::ProfileSwitchCutsRenameShort,
        Leaves::FocusIsDropped,
    ] {
        let before = walked.browser.host.page_focus_asks().len();
        walked.happen(cx, leaves);
        frames(&walked.browser, cx, 4);
        let asks = walked.browser.host.page_focus_asks().split_off(before);
        if asks.last() != Some(&walked.browser.active()) {
            silent.push((leaves, asks));
        }
        walked.tidy(cx, leaves);
    }
    assert!(silent.is_empty(), "typing goes nowhere after {silent:?}");
    walked.every_step_was_reached();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsLeaves {
    SelectClosesWithNothingToReturnTo,
    PopupClosesWithNothingToReturnTo,
    SelectCloses,
    PopupCloses,
    FocusIsDropped,
    FocusedControlIsGone,
}

const SETTINGS_LEAVES: [SettingsLeaves; 6] = [
    SettingsLeaves::SelectClosesWithNothingToReturnTo,
    SettingsLeaves::PopupClosesWithNothingToReturnTo,
    SettingsLeaves::SelectCloses,
    SettingsLeaves::PopupCloses,
    SettingsLeaves::FocusIsDropped,
    SettingsLeaves::FocusedControlIsGone,
];

struct WalkedSettings {
    host: std::sync::Arc<crate::MockUiHost>,
    handle: WindowHandle<SettingsWindowView>,
    profile: ProfileId,
}

impl WalkedSettings {
    fn click(&self, cx: &mut TestAppContext, selector: &str, button: MouseButton) {
        let mut visual = VisualTestContext::from_window(self.handle.into(), cx);
        let at = visual
            .debug_bounds(super::support::leak(selector.to_owned()))
            .unwrap_or_else(|| panic!("{selector} is shown"))
            .center();
        visual.simulate_mouse_down(at, button, Modifiers::none());
        visual.simulate_mouse_up(at, button, Modifiers::none());
        visual.run_until_parked();
    }

    fn pane(&self, cx: &mut TestAppContext, pane: crate::settings::rows::Pane) {
        self.handle
            .update(cx, |view, _, cx| {
                if view.pane != pane {
                    view.go_to(pane, cx);
                }
            })
            .expect("open");
        cx.run_until_parked();
        crate::sidebar::motion_clock::advance(std::time::Duration::from_secs(1));
        self.handle
            .update(cx, |_, window, _| window.refresh())
            .expect("open");
        cx.run_until_parked();
    }

    fn drop_focus(&self, cx: &mut TestAppContext) {
        self.handle
            .update(cx, |_, window, cx| window.blur(cx))
            .expect("open");
        cx.run_until_parked();
    }

    fn assert_on_nothing(&self, cx: &mut TestAppContext, leaves: SettingsLeaves) {
        let focused = self
            .handle
            .update(cx, |_, window, cx| window.focused(cx).is_some())
            .expect("open");
        assert!(!focused, "{leaves:?} leaves focus on nothing");
    }

    fn happen(&self, cx: &mut TestAppContext, leaves: SettingsLeaves) {
        match leaves {
            SettingsLeaves::SelectClosesWithNothingToReturnTo | SettingsLeaves::SelectCloses => {
                self.pane(cx, crate::settings::rows::Pane::General);
                if leaves == SettingsLeaves::SelectClosesWithNothingToReturnTo {
                    self.drop_focus(cx);
                }
                self.click(cx, "checklist:general.askBefore", MouseButton::Left);
                cx.simulate_keystrokes(self.handle.into(), "escape");
                cx.run_until_parked();
                if matches!(
                    leaves,
                    SettingsLeaves::SelectClosesWithNothingToReturnTo
                        | SettingsLeaves::PopupClosesWithNothingToReturnTo
                ) {
                    self.assert_on_nothing(cx, leaves);
                }
            }
            SettingsLeaves::PopupClosesWithNothingToReturnTo | SettingsLeaves::PopupCloses => {
                self.pane(cx, crate::settings::rows::Pane::Profiles);
                if leaves == SettingsLeaves::PopupClosesWithNothingToReturnTo {
                    self.drop_focus(cx);
                }
                let pill = format!("profile-pill:{}", self.profile);
                self.click(cx, &pill, MouseButton::Right);
                cx.simulate_keystrokes(self.handle.into(), "escape");
                cx.run_until_parked();
                if matches!(
                    leaves,
                    SettingsLeaves::SelectClosesWithNothingToReturnTo
                        | SettingsLeaves::PopupClosesWithNothingToReturnTo
                ) {
                    self.assert_on_nothing(cx, leaves);
                }
            }
            SettingsLeaves::FocusIsDropped => self.drop_focus(cx),
            SettingsLeaves::FocusedControlIsGone => {
                self.handle
                    .update(cx, |_, window, cx| window.focus(&cx.focus_handle(), cx))
                    .expect("open");
            }
        }
        cx.run_until_parked();
    }

    fn focus_root(&self, cx: &mut TestAppContext) {
        self.handle
            .update(cx, |view, window, cx| {
                let root = view.focus.clone();
                window.focus(&root, cx);
            })
            .expect("open");
    }

    fn ordinary_shortcut_runs(&self, cx: &mut TestAppContext) -> bool {
        cx.simulate_keystrokes(self.handle.into(), &chord("cmd-f"));
        cx.run_until_parked();
        let searching = self
            .handle
            .update(cx, |view, window, cx| {
                view.search.focus_handle(cx).is_focused(window)
            })
            .expect("open");
        self.focus_root(cx);
        searching
    }

    fn reserved_shortcut_runs(&self, cx: &mut TestAppContext) -> bool {
        use crate::UiHost;
        let windows = || self.host.store().snapshot().windows.len();
        let before = windows();
        cx.simulate_keystrokes(self.handle.into(), &chord("cmd-n"));
        cx.run_until_parked();
        self.focus_root(cx);
        windows() > before
    }
}

#[gpui::test]
fn every_pair_of_ways_to_lose_focus_in_settings_leaves_shortcuts_running(cx: &mut TestAppContext) {
    let (host, handle) = open_settings(cx);
    let profile = {
        use crate::UiHost;
        host.store().snapshot().profile_order[0].clone()
    };
    let walked = WalkedSettings {
        host,
        handle,
        profile,
    };
    assert!(walked.ordinary_shortcut_runs(cx), "before anything");
    assert!(walked.reserved_shortcut_runs(cx), "before anything");
    let mut dead = Vec::new();
    for first in SETTINGS_LEAVES {
        for second in SETTINGS_LEAVES {
            for reserved in [false, true] {
                walked.happen(cx, first);
                walked.happen(cx, second);
                let (key, runs) = if reserved {
                    ("reserved Ctrl+N", walked.reserved_shortcut_runs(cx))
                } else {
                    ("ordinary Ctrl+F", walked.ordinary_shortcut_runs(cx))
                };
                if !runs {
                    dead.push(format!("{key} after {first:?}, {second:?}"));
                }
            }
        }
    }
    assert!(dead.is_empty(), "{} died: {dead:#?}", dead.len());
}
