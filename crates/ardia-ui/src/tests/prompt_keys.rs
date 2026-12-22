use std::time::Duration;

use ardia_engine::{PasswordPromptAction, PermissionResult};
use ardia_state::TabId;
use gpui::TestAppContext;

use super::support::{Browser, SteppedClock, activate, advance_frames as frames};
use crate::mock::HostCall;
use crate::mock::keyboard::KeyboardHolder;
use crate::site::model::{
    DeviceAsk, DeviceOptionView, PasswordAsk, PermissionAsk, SiteAnswer, SitePage,
};

struct Asking {
    browser: Browser,
    tab: TabId,
    _clock: SteppedClock,
}

impl Asking {
    fn open(cx: &mut TestAppContext, page: SitePage) -> Self {
        let asking = Self::before(cx);
        asking.asks(cx, page);
        asking
    }

    fn before(cx: &mut TestAppContext) -> Self {
        let clock = SteppedClock::start();
        cx.update(crate::bind_global_keybindings);
        let browser = Browser::open_with(cx, |host| {
            host.enable_viewless_page_slots();
            host.answer_site_prompts_with_keys();
        });
        activate(cx, browser.handle.into());
        let tab = browser.new_tab(cx, "https://news.example/story");
        browser.redraw(cx);
        frames(&browser, cx, 4);
        browser.host.give_keyboard_to(KeyboardHolder::Page);
        Asking {
            browser,
            tab,
            _clock: clock,
        }
    }

    fn asks(&self, cx: &mut TestAppContext, page: SitePage) {
        self.browser
            .host
            .set_site_page(self.tab.clone(), Some(page));
        self.settle(cx);
    }

    fn settle(&self, cx: &mut TestAppContext) {
        self.browser.redraw(cx);
        frames(&self.browser, cx, 4);
    }

    fn wait(&self, cx: &mut TestAppContext, millis: u64) {
        crate::sidebar::motion_clock::advance(Duration::from_millis(millis));
        cx.executor().advance_clock(Duration::from_millis(millis));
        self.settle(cx);
    }

    fn press(&self, cx: &mut TestAppContext, key: &'static str) {
        self.browser.press_and_release(cx, key);
        self.settle(cx);
    }

    fn hold(&self, cx: &mut TestAppContext, key: &'static str, marked: bool) {
        let keystroke = gpui::Keystroke::parse(key).expect("a key");
        for _ in 0..60 {
            self.browser.visual(cx).simulate_event(gpui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: marked,
                prefer_character_input: false,
            });
            self.wait(cx, 40);
        }
        self.browser
            .visual(cx)
            .simulate_event(gpui::KeyUpEvent { keystroke });
        self.settle(cx);
    }

    fn ring_on(&self, cx: &mut TestAppContext, button: &'static str) -> bool {
        let button = self.browser.drawn(cx, button);
        self.browser
            .bounds(cx, "focus-ring")
            .is_some_and(|ring| button.contains(&ring.center()))
    }

    fn no_ring(&self, cx: &mut TestAppContext) -> bool {
        self.browser.bounds(cx, "focus-ring").is_none()
    }

    fn tab_to_allow(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            self.press(cx, "tab");
        }
        assert!(self.ring_on(cx, "prompt-allow"));
    }

    fn saves(&self) -> usize {
        self.browser
            .host
            .calls()
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    HostCall::Password {
                        action: PasswordPromptAction::Save,
                        ..
                    }
                )
            })
            .count()
    }

    fn permissions(&self) -> Vec<(PermissionResult, bool)> {
        self.browser
            .host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::Permission {
                    result, remember, ..
                } => Some((result, remember)),
                _ => None,
            })
            .collect()
    }

    fn answers(&self) -> Vec<SiteAnswer> {
        self.browser
            .host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                HostCall::SiteAnswer(_, answer) => Some(answer),
                _ => None,
            })
            .collect()
    }

    fn page_types(&self) -> bool {
        self.browser.host.page_has_keyboard()
    }
}

fn down(key: &'static str) -> gpui::KeyDownEvent {
    gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(key).expect("a key"),
        is_held: false,
        prefer_character_input: false,
    }
}

fn permission(temporary: bool) -> SitePage {
    SitePage {
        permission: Some(PermissionAsk {
            id: "p1".into(),
            origin: "https://news.example".into(),
            permissions: vec!["geolocation".into()],
            temporary,
        }),
        ..SitePage::default()
    }
}

fn devices(names: &[&str]) -> SitePage {
    SitePage {
        device: Some(DeviceAsk {
            id: 4,
            title: "news.example wants to connect".into(),
            options: (11..)
                .zip(names)
                .map(|(pick, name)| DeviceOptionView {
                    pick,
                    name: (*name).into(),
                    ..DeviceOptionView::default()
                })
                .collect(),
            ..DeviceAsk::default()
        }),
        ..SitePage::default()
    }
}

fn password() -> SitePage {
    SitePage {
        password: Some(PasswordAsk {
            generation: 3,
            origin: "https://news.example".into(),
            username: "sam".into(),
            password_length: 8,
            ..PasswordAsk::default()
        }),
        ..SitePage::default()
    }
}

#[gpui::test]
fn a_two_button_permission_prompt_opens_on_no_button_and_arrows_move_between_them(
    cx: &mut TestAppContext,
) {
    let asking = Asking::open(cx, permission(false));
    assert!(!asking.page_types(), "the prompt has the keyboard");
    assert!(asking.no_ring(cx));
    asking.wait(cx, 1000);
    for key in ["enter", "space", "down"] {
        asking.press(cx, key);
    }
    assert!(asking.permissions().is_empty() && asking.no_ring(cx));
    asking.tab_to_allow(cx);
    asking.press(cx, "right");
    assert!(asking.ring_on(cx, "prompt-block"));
    asking.press(cx, "left");
    assert!(asking.ring_on(cx, "prompt-allow"));
    asking.wait(cx, 1000);
    asking.press(cx, "enter");
    assert_eq!(asking.permissions(), [(PermissionResult::Accept, true)]);
}

#[gpui::test]
fn a_three_button_permission_prompt_opens_on_no_button(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, permission(true));
    assert!(!asking.page_types());
    assert!(asking.browser.bounds(cx, "focus-ring").is_none());
    asking.wait(cx, 1000);
    for key in ["enter", "space"] {
        asking.press(cx, key);
    }
    assert!(asking.permissions().is_empty(), "no button was focused");
    asking.press(cx, "tab");
    assert!(
        !asking.ring_on(cx, "prompt-block"),
        "the first tab lands on the close button, like Chromium's"
    );
    asking.press(cx, "tab");
    assert!(asking.ring_on(cx, "prompt-block"));
    asking.press(cx, "tab");
    asking.press(cx, "space");
    assert_eq!(asking.permissions(), [(PermissionResult::Accept, false)]);
}

#[gpui::test]
fn tab_then_enter_closes_the_prompt_without_a_lasting_answer(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, permission(true));
    asking.wait(cx, 1000);
    asking.press(cx, "tab");
    asking.press(cx, "enter");
    assert_eq!(asking.permissions(), [(PermissionResult::Dismiss, false)]);
}

#[gpui::test]
fn tab_skips_a_connect_button_that_cannot_be_pressed(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, devices(&[]));
    for _ in 0..4 {
        asking.press(cx, "tab");
        assert!(!asking.ring_on(cx, "device-connect"));
    }
}

#[gpui::test]
fn a_key_pressed_as_the_prompt_opens_answers_nothing(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let asking = Asking::open(cx, permission(false));
        asking.tab_to_allow(cx);
        asking.press(cx, key);
        asking.wait(cx, 200);
        asking.press(cx, key);
        assert!(asking.permissions().is_empty(), "{key} came too early");
    }
}

#[gpui::test]
fn a_key_held_since_before_the_prompt_answers_nothing(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        for marked in [true, false] {
            let asking = Asking::open(cx, permission(false));
            asking.tab_to_allow(cx);
            asking.hold(cx, key, marked);
            assert!(asking.permissions().is_empty(), "{key}, marked {marked}");
            asking.wait(cx, 1000);
            asking.press(cx, key);
            assert_eq!(asking.permissions(), [(PermissionResult::Accept, true)]);
        }
    }
}

#[gpui::test]
fn letting_go_of_a_key_pressed_before_the_prompt_answers_nothing(cx: &mut TestAppContext) {
    for (before, inside) in [("enter", None), ("space", None), ("enter", Some("space"))] {
        let asking = Asking::before(cx);
        let event = |key: &'static str| gpui::Keystroke::parse(key).expect("a key");
        asking.browser.visual(cx).simulate_event(down(before));
        asking.asks(cx, permission(false));
        asking.tab_to_allow(cx);
        asking.wait(cx, 5000);
        if let Some(inside) = inside {
            asking.browser.visual(cx).simulate_event(down(inside));
        }
        asking.browser.visual(cx).simulate_event(gpui::KeyUpEvent {
            keystroke: event(before),
        });
        asking.settle(cx);
        assert!(asking.permissions().is_empty(), "{before} answered");
        assert!(asking.ring_on(cx, "prompt-allow"), "the prompt stays open");
    }
}

#[gpui::test]
fn escape_closes_a_prompt_and_does_nothing_else(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, permission(false));
    let before = asking.browser.host.calls().len();
    asking.press(cx, "escape");
    let after: Vec<HostCall> = asking.browser.host.calls().split_off(before);
    assert_eq!(asking.permissions(), [(PermissionResult::Dismiss, false)]);
    assert!(
        after.iter().all(|call| matches!(
            call,
            HostCall::Permission { .. } | HostCall::TakeKeyboardFromPage(_)
        )),
        "escape reached something besides the prompt: {after:?}"
    );
}

#[gpui::test]
fn the_page_gets_the_keyboard_back_after_an_answer(cx: &mut TestAppContext) {
    for key in ["enter", "escape"] {
        let asking = Asking::open(cx, permission(false));
        asking.tab_to_allow(cx);
        asking.wait(cx, 1000);
        assert!(!asking.page_types());
        asking.press(cx, key);
        asking.asks(cx, SitePage::default());
        assert!(asking.page_types(), "{key} gives the keyboard back");
        assert_eq!(
            asking.browser.host.page_focus_asks().last(),
            Some(&asking.tab)
        );
    }
}

#[gpui::test]
fn a_prompt_never_takes_the_keyboard_from_another_window(cx: &mut TestAppContext) {
    let asking = Asking::before(cx);
    asking.browser.host.give_keyboard_to(KeyboardHolder::Ardia);
    asking.browser.visual(cx).deactivate_window();
    let focused = |cx: &mut TestAppContext| {
        asking
            .browser
            .update(cx, |_, window, cx| window.focused(cx))
    };
    let before = focused(cx);
    asking.asks(cx, permission(false));
    assert!(asking.browser.bounds(cx, "prompt-allow").is_some());
    assert_eq!(focused(cx), before);
}

#[gpui::test]
fn a_prompt_takes_the_keyboard_from_its_own_page_in_a_window_windows_calls_inactive(
    cx: &mut TestAppContext,
) {
    let asking = Asking::before(cx);
    asking.browser.visual(cx).deactivate_window();
    asking.browser.host.give_keyboard_to(KeyboardHolder::Page);
    asking.asks(cx, permission(false));
    assert!(!asking.page_types());
}

#[gpui::test]
fn the_device_chooser_opens_on_cancel_and_enter_cancels(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, devices(&["Keyboard", "Mouse"]));
    assert!(asking.ring_on(cx, "device-cancel"));
    asking.wait(cx, 1000);
    asking.press(cx, "enter");
    assert_eq!(
        asking.answers(),
        [SiteAnswer::Device(
            4,
            ardia_engine::DevicePickerAction::Cancel
        )]
    );
}

#[gpui::test]
fn arrow_keys_pick_a_device_and_enter_connects_it(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, devices(&["Keyboard", "Mouse", "Pen"]));
    asking.wait(cx, 1000);
    asking.press(cx, "shift-tab");
    for key in ["down", "down", "down", "up"] {
        asking.press(cx, key);
    }
    asking.press(cx, "enter");
    assert_eq!(
        asking.answers(),
        [SiteAnswer::ChooseDevice {
            chooser: 4,
            index: 12
        }]
    );
}

#[gpui::test]
fn a_password_prompt_answers_keys_only_after_a_click(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, password());
    assert!(asking.page_types(), "the page keeps the keyboard");
    asking.wait(cx, 1000);
    asking.press(cx, "enter");
    assert_eq!(asking.saves(), 0);
    asking.browser.click(cx, "site-password-prompt");
    asking.settle(cx);
    assert!(!asking.page_types());
    assert!(asking.ring_on(cx, "password-save"));
    asking.press(cx, "enter");
    assert_eq!(asking.saves(), 1);
}

#[gpui::test]
fn tab_from_the_page_goes_round_inside_a_waiting_prompt(cx: &mut TestAppContext) {
    let asking = Asking::open(cx, password());
    let round = ["password-never", "password-not-now", "password-save"];
    for (back, first, key) in [(false, None, "tab"), (true, Some(2), "shift-tab")] {
        asking.browser.host.give_keyboard_to(KeyboardHolder::Page);
        asking.browser.host.tab_leaves_page(back);
        asking.settle(cx);
        assert!(!asking.page_types(), "the prompt took the keyboard");
        let on =
            |cx: &mut TestAppContext| round.iter().position(|button| asking.ring_on(cx, button));
        assert_eq!(on(cx), first, "none is the close button");
        assert!(!asking.no_ring(cx));
        let mut seen = Vec::new();
        for _ in 0..4 {
            asking.press(cx, key);
            seen.push(on(cx));
        }
        let expected = if back {
            [Some(1), Some(0), None, Some(2)]
        } else {
            [Some(0), Some(1), Some(2), None]
        };
        assert_eq!(seen, expected);
    }
}

#[gpui::test]
fn an_old_tab_from_the_page_never_moves_into_a_new_prompt(cx: &mut TestAppContext) {
    let asking = Asking::before(cx);
    asking.browser.host.tab_leaves_page(false);
    asking.asks(cx, password());
    assert!(asking.page_types());
}

#[gpui::test]
fn a_clicked_prompt_gives_the_keyboard_to_whatever_had_it_last(cx: &mut TestAppContext) {
    let asking = Asking::before(cx);
    let address = asking.browser.update(cx, |view, window, cx| {
        let field = view.find_input.clone();
        crate::primitives::text_input::focus_input(&field, window, cx);
        window.focused(cx)
    });
    asking.asks(cx, password());
    asking.browser.update(cx, |view, window, cx| {
        assert_eq!(window.focused(cx), address, "typing isn't interrupted");
        view.refocus_page(window, cx);
    });
    asking.settle(cx);
    asking.browser.click(cx, "site-password-prompt");
    asking.settle(cx);
    assert!(!asking.page_types());
    asking.wait(cx, 1000);
    asking.press(cx, "enter");
    asking.asks(cx, SitePage::default());
    assert!(asking.page_types());
}

#[gpui::test]
fn prompts_leave_the_keyboard_with_the_page_where_the_host_says_so(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    activate(cx, browser.handle.into());
    let tab = browser.new_tab(cx, "https://news.example/story");
    browser.host.set_site_page(tab, Some(permission(false)));
    browser.redraw(cx);
    frames(&browser, cx, 4);
    assert!(browser.bounds(cx, "prompt-allow").is_some());
    assert!(browser.bounds(cx, "focus-ring").is_none());
}
