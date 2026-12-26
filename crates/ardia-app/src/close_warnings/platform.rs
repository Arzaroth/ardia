use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::oneshot;
use futures::future::{Either, select};

use crate::close_warnings::{CANCEL, Warning, WarningAnswer, WarningAsk, WarningKind};
use crate::coordinator::AppCoordinator;

static LAST_REQUEST: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static SHOWN: RefCell<HashMap<u64, oneshot::Sender<()>>> = RefCell::new(HashMap::new());
}

pub(crate) fn take_away(request: u64) -> bool {
    SHOWN
        .with(|shown| shown.borrow_mut().remove(&request))
        .is_some_and(|withdraw| withdraw.send(()).is_ok())
}

impl AppCoordinator {
    pub(crate) fn show_warning(
        &self,
        warning: &Warning,
        sheet_only: bool,
        _dismissable_as: Option<&str>,
        ask: &WarningAsk,
        answer: oneshot::Sender<WarningAnswer>,
    ) {
        let seen = warning.kind == WarningKind::Quitting || self.a_person_can_see_questions();
        if seen {
            let confirmed = self.ask_confirmation_with(
                warning.window.clone(),
                ardia_ui::host::Confirmation {
                    title: warning.title.clone(),
                    message: warning.message.clone(),
                    confirm: warning.confirm.clone(),
                    destructive: false,
                },
                CANCEL,
                sheet_only,
            );
            let request = LAST_REQUEST.fetch_add(1, Ordering::Relaxed) + 1;
            let (withdraw, withdrawn) = oneshot::channel();
            SHOWN.with(|shown| shown.borrow_mut().insert(request, withdraw));
            ask.showing(Some(request));
            let asked = ask.clone();
            self.spawn(async move {
                let given = match select(confirmed, withdrawn).await {
                    Either::Left((given, _)) => given,
                    Either::Right(_) => Ok(false),
                };
                SHOWN.with(|shown| shown.borrow_mut().remove(&request));
                if sheet_only && given.is_err() {
                    asked.had_none();
                }
                let _ = answer.send(WarningAnswer {
                    confirmed: given.unwrap_or_default(),
                    suppressed: false,
                    dismissed: false,
                });
            });
        } else {
            ask.had_none();
            log::info!(
                "{:?} needs a person to see it, and nobody can here",
                warning.kind
            );
            let _ = answer.send(WarningAnswer::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use ardia_engine::MockBrowserEngine;
    use ardia_platform::LogicalRect;
    use ardia_state::WindowId;
    use ardia_state::ids::IdGen;
    use ardia_state::settings::SettingsPatch;
    use ardia_state::windows::WindowKind;
    use ardia_state::{Action, NewTab};
    use ardia_ui::window::close_question::CloseQuestion;
    use serde_json::{Value, json};

    use super::*;
    use crate::ShellEffect;
    use crate::control_ops::kit::ask_for_caller;
    use crate::control_ops::table::{Run, find};
    use crate::control_ops::targets::{Serving, TIMERS_FAIL};
    use crate::host_window::fake::{DesktopProfile, FakeHostWindowBridge, FakeWindowEntry};
    use crate::ipc::ControlError;
    use crate::shell::{Shell, ShellMode};
    use crate::webkit::tabs::ConfirmRequest;

    const NOBODY: u64 = u64::MAX;
    const CALLER: u64 = 7;

    type Reply = mpsc::Receiver<Result<Value, ControlError>>;

    struct Rig {
        app: Arc<AppCoordinator>,
        window: WindowId,
        screen: Arc<FakeHostWindowBridge>,
        _bridge: crate::host_window::TestBridgeGuard,
    }

    impl Rig {
        fn new() -> Self {
            let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch("ask")));
            let app = AppCoordinator::new(
                store,
                Arc::new(MockBrowserEngine::started()),
                crate::CoordinatorConfig::default(),
            );
            app.start();
            app.pump();
            let window = app
                .dispatch_action(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://one.example/".into()),
                    frame: None,
                })
                .expect("a window")
                .window
                .expect("its id");
            let bridge = FakeHostWindowBridge::for_profile(DesktopProfile::Windows);
            bridge.set_window(
                window.clone(),
                FakeWindowEntry::visible(1, LogicalRect::new(0.0, 0.0, 900.0, 600.0)),
            );
            let rig = Self {
                app,
                window,
                screen: bridge.clone(),
                _bridge: crate::host_window::install_test_bridge(bridge),
            };
            rig.warn(true);
            rig.add_tab("https://two.example/");
            rig.app.pump();
            rig.app.take_effects();
            rig
        }

        fn warn(&self, on: bool) {
            self.app.dispatch_quietly(Action::UpdateSettings {
                patch: SettingsPatch::new().set("warnBeforeClosingWindow", on),
                from_sync: false,
            });
        }

        fn add_tab(&self, url: &str) {
            self.app.dispatch_quietly(Action::NewTab {
                window: self.window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            });
        }

        fn download(&self, state: &str) {
            self.download_as("d1", state, false);
        }

        fn download_as(&self, id: &str, state: &str, private: bool) {
            let row = serde_json::from_value(json!({
                "id": id,
                "url": "https://files.example/big.zip",
                "filename": "big.zip",
                "state": state,
                "offTheRecord": private,
            }))
            .expect("row");
            self.app.dispatch_quietly(Action::UpsertDownload {
                download: Box::new(row),
            });
        }

        fn caller(&self) -> impl Sized + use<> {
            self.app.dispatch_quietly(Action::UpdateSettings {
                patch: SettingsPatch::new().set("cliControl", true),
                from_sync: false,
            });
            crate::control_doorbell::tests::admit_live(&self.app, CALLER, false)
        }

        fn close(&self, connection: u64) -> Reply {
            let (done, reply) = mpsc::channel();
            let Run::Later(close) = find("windows.close").expect("the method").run else {
                panic!("windows.close answers later");
            };
            close(
                &self.app,
                connection,
                json!({ "window": self.window.as_str() }),
                Box::new(move |answer| done.send(answer).expect("a waiting test")),
            );
            reply
        }

        fn by_hand(&self) {
            self.app
                .dispatch_action(Action::CloseWindow {
                    window: self.window.clone(),
                })
                .expect("a close that asks");
        }

        fn shown(&self) -> Option<ConfirmRequest> {
            self.app
                .take_effects()
                .into_iter()
                .find_map(|effect| match effect {
                    ShellEffect::Confirm(request) => Some(request),
                    _ => None,
                })
        }

        fn ask(&self, connection: u64) -> (u64, Reply) {
            self.app.take_effects();
            let reply = self.close(connection);
            let asked = self.shown().expect("a question for the shell");
            assert_eq!(asked.window.as_ref(), Some(&self.window));
            assert!(asked.confirm.starts_with("Close "));
            (asked.id, reply)
        }

        fn answer<T>(&self, reply: mpsc::Receiver<Result<T, ControlError>>) -> Result<T, String> {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                self.app.pump();
                self.app.poll_parked();
                if let Ok(answer) = reply.try_recv() {
                    return answer.map_err(|problem| problem.message);
                }
                assert!(Instant::now() < deadline, "the call never answered");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn settle(&self) {
            for _ in 0..4 {
                self.app.poll_parked();
            }
        }

        fn is_open(&self) -> bool {
            let state = self.app.store().snapshot();
            state.window(self.window.as_str()).is_some()
        }

        fn present(&self, cx: &mut gpui::TestAppContext) {
            let mut shell = Shell::new(self.app.clone(), ShellMode::Standalone);
            for effect in self.app.take_effects() {
                if matches!(effect, ShellEffect::Confirm(_)) {
                    cx.update(|cx| shell.apply(effect, cx));
                }
            }
            cx.run_until_parked();
            self.settle();
        }
    }

    #[test]
    fn closing_a_window_from_the_command_line_asks_in_that_window() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        let app = &rig.app;

        let (id, reply) = rig.ask(NOBODY);
        assert!(app.confirm_wanted(id));
        let message = rig.answer(reply).expect_err("its caller left");
        assert!(!app.confirm_wanted(id));
        assert!(message.contains("took the question away"), "{message}");

        let (id, reply) = rig.ask(0);
        app.answer_confirm(id, false);
        let message = rig.answer(reply).expect_err("Cancel keeps it");
        assert!(message.contains("was canceled"), "{message}");

        let (id, reply) = rig.ask(0);
        app.unanswered_confirm(id);
        let message = rig.answer(reply).expect_err("no window could show it");
        assert!(message.contains("nobody can see"), "{message}");
        assert!(rig.is_open());
        assert!(SHOWN.with(|shown| shown.borrow().is_empty()));

        let (id, reply) = rig.ask(0);
        rig.by_hand();
        assert!(rig.shown().is_none() && app.confirm_wanted(id));
        rig.add_tab("https://late.example/");
        app.answer_confirm(id, true);
        rig.settle();
        let again = rig.shown().expect("a tab it didn't name is asked about");
        assert_eq!(again.title, "Close 3 tabs?");
        assert!(rig.is_open());
        app.answer_confirm(again.id, true);
        assert_eq!(rig.answer(reply), Ok(json!({ "ok": true })));
        assert!(!rig.is_open());
    }

    #[test]
    fn a_running_download_is_asked_about_whatever_else_would_ask() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for (warn, lone) in [(false, false), (true, false), (false, true), (true, true)] {
            let rig = Rig::new();
            let app = &rig.app;
            rig.warn(warn);
            rig.download("downloading");
            if lone {
                let state = app.store().snapshot();
                for window in state.windows.keys().filter(|id| **id != rig.window) {
                    app.dispatch_quietly(Action::CloseWindow {
                        window: window.clone(),
                    });
                }
            }

            let (id, reply) = rig.ask(0);
            app.answer_confirm(id, false);
            let message = rig.answer(reply).expect_err("Cancel keeps it");
            assert!(message.contains("was canceled"), "{message}");

            let (_, reply) = rig.ask(NOBODY);
            let message = rig.answer(reply).expect_err("its caller left");
            assert!(message.contains("took the question away"), "{message}");

            rig.app.take_effects();
            let reply = rig.close(0);
            let asked = rig.shown().expect("a question");
            assert_eq!(asked.title, "A download is still in progress");
            assert!(asked.message.contains("2 tabs"), "{}", asked.message);
            assert!(rig.is_open());
            app.answer_confirm(asked.id, true);
            assert_eq!(rig.answer(reply), Ok(json!({ "ok": true })));
            assert!(!rig.is_open());
        }

        let rig = Rig::new();
        rig.warn(false);
        rig.download("downloading");
        rig.download("finished");
        assert_eq!(rig.answer(rig.close(0)), Ok(json!({ "ok": true })));

        let rig = Rig::new();
        rig.warn(false);
        rig.download("downloading");
        rig.by_hand();
        assert!(rig.shown().is_none());
        rig.app.pump();
        assert!(!rig.is_open());
    }

    #[test]
    fn a_download_started_during_the_question_is_asked_about_after_a_yes() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for (first, late_tab) in [None, Some("downloading"), Some("finished")]
            .into_iter()
            .flat_map(|first| [(first, false), (first, true)])
        {
            let rig = Rig::new();
            if first.is_some() {
                rig.download_as("d0", "downloading", false);
            }
            let (id, reply) = rig.ask(0);
            rig.download("downloading");
            if let Some(meanwhile) = first {
                rig.download_as("d0", meanwhile, false);
            }
            if late_tab {
                rig.add_tab("https://late.example/");
            }
            rig.app.take_effects();
            rig.app.answer_confirm(id, true);
            rig.settle();
            let again = rig.shown().expect("the late download is asked about");
            let running = 1 + usize::from(first == Some("downloading"));
            assert_eq!(
                again.title,
                ardia_ui::popovers::prompts::downloads_running(running)
            );
            let tabs = if late_tab { "3 tabs" } else { "2 tabs" };
            assert!(again.message.contains(tabs), "{}", again.message);
            assert!(rig.is_open());
            rig.app.answer_confirm(again.id, true);
            assert_eq!(rig.answer(reply), Ok(json!({ "ok": true })));
            assert!(!rig.is_open());
        }
    }

    #[test]
    fn a_private_download_is_never_counted_for_a_command() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        rig.warn(false);
        rig.download_as("private", "downloading", true);
        rig.download("downloading");
        rig.app.take_effects();
        let reply = rig.close(0);
        let asked = rig.shown().expect("the other download asks");
        assert_eq!(asked.title, "A download is still in progress");
        rig.app.answer_confirm(asked.id, false);
        rig.answer(reply).expect_err("Cancel keeps it");

        rig.download("finished");
        assert_eq!(rig.answer(rig.close(0)), Ok(json!({ "ok": true })));
    }

    #[test]
    fn closing_little_ardia_asks_nothing_about_downloads() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let mut rig = Rig::new();
        rig.download("downloading");
        rig.window = rig
            .app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://little.example/".into()),
                frame: None,
            })
            .expect("a Little Ardia window")
            .window
            .expect("its id");
        rig.app.pump();
        assert_eq!(rig.answer(rig.close(0)), Ok(json!({ "ok": true })));
    }

    #[test]
    fn a_command_waits_for_the_close_buttons_own_question() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        rig.download("downloading");
        rig.app.take_effects();
        let popover = CloseQuestion::begin(Some(rig.window.clone())).expect("no question yet");
        let message = rig.answer(rig.close(0)).expect_err("a question is up");
        assert!(message.contains("already closing or asking"), "{message}");
        assert!(rig.is_open() && rig.shown().is_none());
        drop(popover);
        let (_, _reply) = rig.ask(0);
        assert!(CloseQuestion::is_open(&rig.window));
    }

    #[test]
    fn an_open_question_keeps_its_window_until_it_is_answered() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        rig.by_hand();
        let id = rig.shown().expect("closing by hand asks").id;
        let refuses_commands = || {
            let message = rig.answer(rig.close(0)).expect_err("a question is up");
            assert!(message.contains("already closing or asking"), "{message}");
            assert!(rig.is_open() && rig.shown().is_none() && rig.app.confirm_wanted(id));
        };
        refuses_commands();
        rig.by_hand();
        refuses_commands();
        rig.warn(false);
        refuses_commands();
        rig.warn(true);
        let state = rig.app.store().snapshot();
        for window in state.windows.keys().filter(|id| **id != rig.window) {
            rig.app.dispatch_quietly(Action::CloseWindow {
                window: window.clone(),
            });
        }
        assert_eq!(rig.app.store().snapshot().windows.len(), 1);
        refuses_commands();
        rig.app.answer_confirm(id, true);
        rig.settle();
        rig.app.pump();
        assert!(!rig.is_open(), "a yes still closes it");
    }

    #[test]
    fn closing_by_hand_needs_no_answer_once_nothing_is_left_to_ask() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for by_command in [false, true] {
            let rig = Rig::new();
            let (id, reply) = if by_command {
                let (id, reply) = rig.ask(0);
                (id, Some(reply))
            } else {
                rig.by_hand();
                (rig.shown().expect("closing by hand asks").id, None)
            };
            rig.warn(false);
            rig.by_hand();
            rig.app.pump();
            assert!(!rig.is_open(), "by_command={by_command}");
            rig.app.unanswered_confirm(id);
            rig.settle();
            assert!(!CloseQuestion::is_open(&rig.window));
            if let Some(reply) = reply {
                assert_eq!(rig.answer(reply), Ok(json!({ "ok": true })));
            }
        }
    }

    #[test]
    fn a_yes_never_closes_a_tab_opened_after_the_question() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for by_hand in [false, true] {
            for replaced in [false, true] {
                let rig = Rig::new();
                let tabs = || {
                    let state = rig.app.store().snapshot();
                    state.window(rig.window.as_str()).unwrap().tab_ids.clone()
                };
                let named = tabs();
                let (id, reply) = if by_hand {
                    rig.by_hand();
                    (rig.shown().expect("closing by hand asks").id, None)
                } else {
                    let (id, reply) = rig.ask(0);
                    (id, Some(reply))
                };
                rig.add_tab("https://late.example/");
                if replaced {
                    rig.app.dispatch_quietly(Action::CloseTabs {
                        tabs: named,
                        last_closes_window: false,
                    });
                    rig.settle();
                    rig.app.pump();
                    assert_eq!(tabs().len(), 1);
                } else {
                    rig.warn(false);
                }
                rig.app.take_effects();
                rig.app.answer_confirm(id, true);
                rig.settle();
                let again = rig.shown().expect("the late tab is asked about");
                let title = if replaced {
                    "Close 1 tab?"
                } else {
                    "Close 3 tabs?"
                };
                assert_eq!(again.title, title, "by_hand={by_hand}");
                assert!(rig.is_open());
                rig.app.answer_confirm(again.id, true);
                rig.settle();
                if let Some(reply) = reply {
                    assert_eq!(rig.answer(reply), Ok(json!({ "ok": true })));
                }
                rig.app.pump();
                assert!(!rig.is_open());
            }
        }
    }

    #[test]
    fn a_yes_given_while_ardia_quits_asks_nothing_more() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for by_hand in [true, false] {
            let rig = Rig::new();
            let (id, reply) = if by_hand {
                rig.by_hand();
                (rig.shown().expect("closing by hand asks").id, None)
            } else {
                let (id, reply) = rig.ask(0);
                (id, Some(reply))
            };
            rig.add_tab("https://late.example/");
            rig.app.take_effects();
            rig.app.shutting_down.store(true, Ordering::Release);
            rig.app.answer_confirm(id, true);
            rig.settle();
            assert!(rig.shown().is_none(), "by_hand={by_hand}");
            assert!(!CloseQuestion::is_open(&rig.window));
            for reply in reply.into_iter().chain([rig.close(0)]) {
                let message = rig.answer(reply).expect_err("Ardia is quitting");
                assert!(message.contains("shutting down"), "{message}");
            }
            assert!(rig.shown().is_none(), "by_hand={by_hand}");
            assert!(rig.is_open());
            rig.app.shutting_down.store(false, Ordering::Release);
        }
    }

    #[test]
    fn a_caller_out_of_time_right_before_the_close_closes_nothing() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for asks in [false, true] {
            let rig = Rig::new();
            rig.warn(asks);
            let _caller = rig.caller();
            rig.app.take_effects();
            let start = Instant::now();
            rig.app.set_clock(move || start);
            let ticket = crate::request_ticket::Ticket::admitted(
                rig.app.clock(),
                Duration::from_secs(10),
                Arc::default(),
            );
            let expires_after = |checks: usize| {
                let seen = std::sync::atomic::AtomicUsize::new(0);
                rig.app.set_clock(move || {
                    let late = seen.fetch_add(1, Ordering::Relaxed) >= checks;
                    start + Duration::from_secs(if late { 60 } else { 0 })
                });
            };
            if !asks {
                expires_after(0);
            }
            let reply = crate::request_ticket::under(Some(ticket), || rig.close(CALLER));
            if asks {
                let id = rig.shown().expect("two tabs ask").id;
                expires_after(1);
                rig.app.answer_confirm(id, true);
                rig.settle();
            }
            let message = rig.answer(reply).expect_err("its time is up");
            assert!(message.contains("ran out of time"), "{message}");
            assert!(rig.is_open(), "asks={asks}");
        }
    }

    #[test]
    fn turning_the_question_off_in_its_own_box_closes_only_what_it_named() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for late in [false, true] {
            let rig = Rig::new();
            let warnings = crate::close_warnings::WarningCaptureGuard::new();
            rig.by_hand();
            let asked = warnings.take_reply().expect("closing by hand asks");
            if late {
                rig.add_tab("https://late.example/");
            }
            let answer = WarningAnswer {
                confirmed: true,
                suppressed: true,
                dismissed: false,
            };
            asked.send(answer).unwrap();
            rig.settle();
            rig.app.pump();
            assert_eq!(rig.is_open(), late);
            assert_eq!(warnings.take_reply().is_some(), late);
        }
    }

    #[test]
    fn a_question_nothing_can_watch_is_taken_back() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        TIMERS_FAIL.set(true);
        let (id, reply) = rig.ask(0);
        let message = rig.answer(reply).expect_err("no timer watches its caller");
        assert!(message.contains("took the question away"), "{message}");
        assert!(rig.is_open() && !rig.app.confirm_wanted(id));

        let (done, reply) = mpsc::channel();
        let serving = Serving::new(&rig.app, 0, "profiles.delete");
        let window = rig.window.clone();
        rig.app.spawn(async move {
            let asked = ask_for_caller(&serving, &window, question(), "Kept".into()).await;
            let _ = done.send(asked.map(|(_, yes)| yes));
        });
        let id = rig.shown().expect("a question for the shell").id;
        let message = rig.answer(reply).expect_err("no timer watches its caller");
        assert!(message.contains("took the question away"), "{message}");
        assert!(!rig.app.confirm_wanted(id));
        TIMERS_FAIL.set(false);

        let (id, reply) = rig.ask(0);
        rig.app.answer_confirm(id, true);
        assert_eq!(rig.answer(reply), Ok(json!({ "ok": true })));
    }

    fn question() -> ardia_ui::Confirmation {
        ardia_ui::Confirmation {
            title: "Delete “Work”?".into(),
            message: String::new(),
            confirm: "Delete".into(),
            destructive: true,
        }
    }

    fn edit_pinned_page(
        handle: gpui::AnyWindowHandle,
        cx: &mut gpui::TestAppContext,
    ) -> oneshot::Receiver<Option<String>> {
        let edit = ardia_ui::TextPrompt {
            title: "Edit Pinned Page".into(),
            message: String::new(),
            value: "https://old.example/".into(),
            placeholder: String::new(),
            confirm: "Save".into(),
        };
        handle
            .update(cx, |_, window, cx| ardia_ui::prompt_text(window, cx, &edit))
            .expect("the window is open")
    }

    fn a_close_leaves_an_open_dialog_alone(cx: &mut gpui::TestAppContext, native: bool) {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        cx.update(ardia_ui::bind_global_keybindings);
        let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| gpui::Empty).into();
        let window = rig.window.clone();
        rig.app.bridge.lock().gpui.insert(window.clone(), handle);
        let mut typed = edit_pinned_page(handle, cx);
        cx.run_until_parked();
        cx.simulate_input(handle, "https://new.example/");

        let reply = rig.close(0);
        rig.present(cx);
        let message = rig.answer(reply).expect_err("a dialog is open there");
        assert!(message.contains("already shows a dialog"), "{message}");
        assert!(rig.is_open() && !CloseQuestion::is_open(&window));
        if native {
            let withdrawn = rig.app.ask_confirmation(Some(window), question(), CANCEL);
            rig.present(cx);
            assert!(cx.has_pending_prompt(), "the system draws this one");
            drop(withdrawn);
            cx.run_until_parked();
        }

        cx.simulate_keystrokes(handle, "enter");
        cx.run_until_parked();
        let entered = typed
            .try_recv()
            .expect("the dialog is still open")
            .flatten();
        assert_eq!(entered.as_deref(), Some("https://new.example/"));

        let _reply = rig.close(0);
        rig.present(cx);
        let drawn = handle.update(cx, |_, window, _| window.has_active_prompt());
        assert_eq!(drawn.ok(), Some(!native), "it asks once the dialog is gone");
        assert!(CloseQuestion::is_open(&rig.window));
    }

    #[gpui::test]
    fn a_close_never_asks_in_another_window(cx: &mut gpui::TestAppContext) {
        let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
        let _scope = crate::control_scope::ControlScope::isolated();
        let leaves: [fn(&Rig); 2] = [
            |rig| {
                rig.app.bridge.lock().gpui.remove(&rig.window);
            },
            |rig| rig.screen.remove_window(&rig.window),
        ];
        for leave in leaves {
            let rig = Rig::new();
            let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| gpui::Empty).into();
            let window = rig.window.clone();
            rig.app.bridge.lock().gpui.insert(window, handle);
            let other = cx.add_window(|window, _| {
                window.activate_window();
                gpui::Empty
            });
            cx.run_until_parked();
            assert_eq!(cx.update(|cx| cx.active_window()), Some(other.into()));

            let reply = rig.close(0);
            leave(&rig);
            rig.present(cx);
            assert!(!cx.has_pending_prompt());
            let message = rig.answer(reply).expect_err("its window can't be seen");
            assert!(message.contains("isn't on screen"), "{message}");
            assert!(rig.is_open());
        }
    }

    fn a_close_by_hand_asks_over_an_open_dialog(cx: &mut gpui::TestAppContext) {
        let _scope = crate::control_scope::ControlScope::isolated();
        let rig = Rig::new();
        let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| gpui::Empty).into();
        let window = rig.window.clone();
        rig.app.bridge.lock().gpui.insert(window.clone(), handle);
        let _typed = edit_pinned_page(handle, cx);
        rig.by_hand();
        rig.present(cx);
        assert!(CloseQuestion::is_open(&window));
    }

    #[gpui::test]
    fn a_close_leaves_a_dialog_drawn_in_the_window_alone(cx: &mut gpui::TestAppContext) {
        let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
        cx.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
        a_close_leaves_an_open_dialog_alone(cx, false);
    }

    #[gpui::test]
    fn a_close_leaves_a_dialog_alone_where_questions_are_native(cx: &mut gpui::TestAppContext) {
        let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
        a_close_leaves_an_open_dialog_alone(cx, true);
    }

    #[gpui::test]
    fn a_close_by_hand_asks_over_a_dialog_drawn_in_the_window(cx: &mut gpui::TestAppContext) {
        let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
        cx.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
        a_close_by_hand_asks_over_an_open_dialog(cx);
    }

    #[gpui::test]
    fn a_close_by_hand_asks_over_a_dialog_where_questions_are_native(
        cx: &mut gpui::TestAppContext,
    ) {
        let _threads = crate::test_fixtures::AppThreads::may_wake_windows(cx);
        a_close_by_hand_asks_over_an_open_dialog(cx);
    }
}
