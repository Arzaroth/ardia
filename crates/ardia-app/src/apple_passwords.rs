use std::collections::HashMap;
use std::sync::atomic::Ordering;

use ardia_engine::{EngineTabId, PageMessage, SystemAutoFill, TabAction};
use ardia_state::{BrowserState, ProfileId, TabId};
use ardia_ui::settings::extras::{APPLE_PASSWORDS, apple_passwords_offered, stored_choice};
use serde_json::{Value, json};

use crate::AppCoordinator;

pub mod helper;
pub mod logins;
pub mod session;

pub const PANEL_OPENED: &str = "apple_passwords_panel_opened";
pub const PANEL_REFUSED: &str = "apple_passwords_panel_refused";
pub const CLICK_DROPPED: &str = "apple_passwords_click_dropped";
pub const MENU_OPENED: &str = "apple_autofill_menu_opened";
pub const MENU_FELL_BACK: &str = "apple_autofill_menu_fell_back";

fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let origin = parsed.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

const FRAMES_PER_TAB: usize = 64;

#[derive(Default)]
pub struct ScriptFrames(HashMap<EngineTabId, Vec<String>>);

impl ScriptFrames {
    pub fn note(&mut self, tab: EngineTabId, message: &PageMessage, same_site: bool) {
        if message.main_frame {
            if message.kind == "hello" {
                self.0.remove(&tab);
            }
            return;
        }
        if message.frame_id.is_empty() {
            return;
        }
        let frames = self.0.entry(tab).or_default();
        frames.retain(|frame| *frame != message.frame_id);
        if same_site {
            frames.push(message.frame_id.clone());
        }
        if frames.len() > FRAMES_PER_TAB {
            frames.remove(0);
        }
    }

    pub fn of(&self, tab: EngineTabId) -> Vec<String> {
        self.0.get(&tab).cloned().unwrap_or_default()
    }

    pub fn forget(&mut self, tab: EngineTabId) {
        self.0.remove(&tab);
    }

    pub fn keep_only(&mut self, live: &[EngineTabId]) {
        self.0
            .retain(|tab, frames| !frames.is_empty() && live.contains(tab));
    }
}

pub fn same_site_frame(message: &PageMessage, top_url: &str) -> bool {
    if message.main_frame {
        return true;
    }
    match (message.origin.as_deref(), origin_of(top_url)) {
        (Some(sender), Some(top)) => sender != "null" && sender == top,
        _ => false,
    }
}

pub fn field_provider_config(on: bool, logins: bool, generation: u64) -> String {
    if on {
        json!({ "login": true, "oneTimeCode": true, "codeSetup": false, "logins": logins, "generation": generation })
    } else {
        json!(null)
    }
    .to_string()
}

pub fn clicked_field(data: &Value, generation: u64) -> Option<&str> {
    let field = data.get("field")?.as_str()?;
    let sent = data.get("generation")?.as_u64()?;
    (sent == generation && matches!(field, "password" | "username" | "code")).then_some(field)
}

impl AppCoordinator {
    fn uses_apple_passwords(&self, state: &BrowserState, profile: &ProfileId) -> bool {
        apple_passwords_offered()
            && stored_choice(state, profile).as_deref() == Some(APPLE_PASSWORDS)
    }

    fn tab_uses_apple_passwords(&self, state: &BrowserState, tab: &TabId) -> Option<String> {
        let listed = state.tab(tab.as_str())?;
        self.uses_apple_passwords(state, &listed.profile_id)
            .then(|| listed.url.clone())
    }

    pub(crate) fn apple_passwords_page_message(
        &self,
        engine_tab: EngineTabId,
        message: &PageMessage,
    ) -> bool {
        match message.kind.as_str() {
            "hello" | "peekHello" => {
                self.tell_frame_field_providers(engine_tab, message);
                false
            }
            "fieldProvider" => {
                self.open_apple_passwords_from_key(engine_tab, message);
                true
            }
            "fieldLogins" => {
                self.apple_logins_page_message(engine_tab, message);
                true
            }
            "fieldFocus" | "verificationCode" => true,
            _ => false,
        }
    }

    fn tell_frame_field_providers(&self, engine_tab: EngineTabId, message: &PageMessage) {
        let (Some(tab), Some(engine)) = (self.state_tab(engine_tab), self.engine()) else {
            return;
        };
        let state = self.store.snapshot();
        let top = self.tab_uses_apple_passwords(&state, &tab);
        let same_site = top
            .as_deref()
            .or_else(|| state.tab(tab.as_str()).map(|listed| listed.url.as_str()))
            .is_some_and(|top| same_site_frame(message, top));
        self.field_provider_frames
            .lock()
            .note(engine_tab, message, same_site);
        if top.is_none() || !same_site {
            return;
        }
        let config = field_provider_config(
            true,
            self.apple_logins_listed(),
            self.field_provider_generation.load(Ordering::Relaxed),
        );
        let sent = if message.main_frame {
            engine.call_page(engine_tab, "fieldProvider", &config)
        } else {
            engine.call_frame(engine_tab, &message.frame_id, "fieldProvider", &config)
        };
        if let Err(problem) = sent {
            log::debug!("field provider config didn't reach the page: {problem}");
        }
    }

    pub(crate) fn tell_pages_field_providers(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
        let generation = self
            .field_provider_generation
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let state = self.store.snapshot();
        let listed_logins = self.apple_logins_listed();
        let mut profiles = HashMap::new();
        let mut live = Vec::new();
        for listed in state.tabs.values() {
            let Some(engine_tab) = self.engine_tab(&listed.id) else {
                continue;
            };
            live.push(engine_tab);
            let on = *profiles
                .entry(listed.profile_id.clone())
                .or_insert_with(|| self.uses_apple_passwords(&state, &listed.profile_id));
            let config = field_provider_config(on, listed_logins, generation);
            if let Err(problem) = engine.call_page(engine_tab, "fieldProvider", &config) {
                log::debug!(
                    "field provider config didn't reach {}: {problem}",
                    listed.id
                );
            }
            let frames = self.field_provider_frames.lock().of(engine_tab);
            for frame in frames {
                if let Err(problem) =
                    engine.call_frame(engine_tab, &frame, "fieldProvider", &config)
                {
                    log::debug!("field provider config didn't reach a frame: {problem}");
                }
            }
        }
        self.field_provider_frames.lock().keep_only(&live);
        for tab in state.tabs.keys() {
            self.leave_apple_logins(tab);
        }
    }

    fn open_apple_passwords_from_key(&self, engine_tab: EngineTabId, message: &PageMessage) {
        let state = self.store.snapshot();
        let allowed = self
            .state_tab(engine_tab)
            .and_then(|tab| self.tab_uses_apple_passwords(&state, &tab))
            .is_some_and(|top| same_site_frame(message, &top))
            && message.data().is_some_and(|data| {
                clicked_field(
                    &data,
                    self.field_provider_generation.load(Ordering::Relaxed),
                )
                .is_some()
            });
        if !allowed {
            ardia_telemetry::counts::count(CLICK_DROPPED);
            return;
        }
        self.show_passwords_panel(engine_tab);
    }

    fn apple_logins_page_message(&self, engine_tab: EngineTabId, message: &PageMessage) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let state = self.store.snapshot();
        let allowed = self
            .tab_uses_apple_passwords(&state, &tab)
            .is_some_and(|top| same_site_frame(message, &top));
        let generation = self.field_provider_generation.load(Ordering::Relaxed);
        let data = message
            .data()
            .filter(|data| data.get("generation").and_then(Value::as_u64) == Some(generation));
        if let Some(data) = data.filter(|_| allowed) {
            self.apple_login_message(&tab, engine_tab, message, &data);
        }
    }

    fn show_passwords_panel(&self, engine_tab: EngineTabId) {
        let Some(engine) = self.engine() else {
            return;
        };
        let shown = engine
            .tab_action(
                engine_tab,
                TabAction::ShowSystemAutoFill {
                    kind: SystemAutoFill::Passwords,
                },
            )
            .unwrap_or(false);
        ardia_telemetry::counts::count(if shown { PANEL_OPENED } else { PANEL_REFUSED });
    }

    pub(crate) fn show_system_autofill(&self, tab: &TabId, kind: SystemAutoFill) -> bool {
        let state = self.store.snapshot();
        if self.tab_uses_apple_passwords(&state, tab).is_none() {
            return false;
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return false;
        };
        let shown = engine
            .tab_action(engine_tab, TabAction::ShowSystemAutoFill { kind })
            .unwrap_or(false);
        ardia_telemetry::counts::count(if shown { MENU_OPENED } else { MENU_FELL_BACK });
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::password_saving_tests::{LOGIN_ORIGIN, bench, choose_manager, settle};
    use ardia_engine::EngineEvent;
    use ardia_engine::mock::MockCall;
    use ardia_ui::settings::extras::apple_passwords_offered;

    fn page_message(kind: &str, json: Value, main_frame: bool, origin: &str) -> PageMessage {
        PageMessage {
            kind: kind.into(),
            json: json.to_string(),
            frame_id: if main_frame {
                String::new()
            } else {
                "sub".into()
            },
            main_frame,
            origin: Some(origin.into()),
        }
    }

    fn configs(calls: &[(String, String, String)]) -> Vec<(String, Value)> {
        calls
            .iter()
            .filter(|(kind, _, _)| kind == "fieldProvider")
            .map(|(_, frame, json)| (frame.clone(), serde_json::from_str(json).unwrap()))
            .collect()
    }

    fn opened(calls: &[MockCall]) -> usize {
        calls
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    MockCall::TabAction(
                        _,
                        TabAction::ShowSystemAutoFill {
                            kind: SystemAutoFill::Passwords
                        }
                    )
                )
            })
            .count()
    }

    #[test]
    fn pages_in_an_apple_passwords_profile_get_the_key_and_its_clicks_open_the_panel() {
        let b = bench(Some(APPLE_PASSWORDS));
        let live = b.app.engine_tab(&b.tab).expect("engine tab");
        let offered = apple_passwords_offered();
        b.engine.emit(EngineEvent::PageMessage {
            tab: live,
            message: page_message("hello", json!({}), true, LOGIN_ORIGIN),
        });
        b.engine.emit(EngineEvent::PageMessage {
            tab: live,
            message: page_message("peekHello", json!({}), false, "https://ads.example"),
        });
        settle(&b.app);
        let sent = configs(&b.engine.page_calls(live));
        assert_eq!(
            sent.len(),
            usize::from(offered),
            "only the main frame, never the cross-origin frame"
        );
        let generation = sent.first().map_or(0, |(_, config)| {
            assert_eq!(config["login"], true);
            config["generation"].as_u64().unwrap()
        });

        b.engine.take_calls();
        for (json, main_frame, origin) in [
            (
                json!({"field": "password", "generation": generation}),
                true,
                LOGIN_ORIGIN,
            ),
            (
                json!({"field": "password", "generation": generation}),
                false,
                "https://ads.example",
            ),
            (
                json!({"field": "password", "generation": generation + 1}),
                true,
                LOGIN_ORIGIN,
            ),
        ] {
            b.engine.emit(EngineEvent::PageMessage {
                tab: live,
                message: page_message("fieldProvider", json, main_frame, origin),
            });
        }
        settle(&b.app);
        assert_eq!(opened(&b.engine.take_calls()), usize::from(offered));
    }

    #[test]
    fn switching_away_from_apple_passwords_turns_the_key_off_and_ignores_clicks() {
        let b = bench(Some(APPLE_PASSWORDS));
        let live = b.app.engine_tab(&b.tab).expect("engine tab");
        choose_manager(&b.app, &b.profile, Some("ardia"));
        b.app.tell_pages_field_providers();
        let sent = configs(&b.engine.page_calls(live));
        assert_eq!(
            sent.last().map(|(_, config)| config.clone()),
            Some(Value::Null)
        );
        let generation = b.app.field_provider_generation.load(Ordering::Relaxed);
        b.engine.take_calls();
        b.engine.emit(EngineEvent::PageMessage {
            tab: live,
            message: page_message(
                "fieldProvider",
                json!({"field": "password", "generation": generation}),
                true,
                LOGIN_ORIGIN,
            ),
        });
        settle(&b.app);
        assert_eq!(opened(&b.engine.take_calls()), 0);
        assert!(
            !b.app
                .show_system_autofill(&b.tab, SystemAutoFill::Passwords)
        );
    }

    fn frame_hello(frame: &str, origin: &str) -> PageMessage {
        PageMessage {
            kind: "peekHello".into(),
            json: "{}".into(),
            frame_id: frame.into(),
            main_frame: false,
            origin: Some(origin.into()),
        }
    }

    #[test]
    fn a_live_switch_reaches_the_page_and_its_same_origin_frames_only() {
        let b = bench(Some("ardia"));
        let live = b.app.engine_tab(&b.tab).expect("engine tab");
        for message in [
            page_message("hello", json!({}), true, LOGIN_ORIGIN),
            frame_hello("same", LOGIN_ORIGIN),
            frame_hello("ads", "https://ads.example"),
            frame_hello("gone", LOGIN_ORIGIN),
            frame_hello("gone", "https://ads.example"),
        ] {
            b.engine
                .emit(EngineEvent::PageMessage { tab: live, message });
        }
        settle(&b.app);
        assert!(
            configs(&b.engine.page_calls(live)).is_empty(),
            "nothing is sent while Ardia keeps passwords"
        );

        choose_manager(&b.app, &b.profile, Some(APPLE_PASSWORDS));
        b.app.tell_pages_field_providers();
        let on = configs(&b.engine.page_calls(live));
        let frames: Vec<&str> = on.iter().map(|(frame, _)| frame.as_str()).collect();
        assert_eq!(frames, vec!["", "same"]);
        let offered = apple_passwords_offered();
        assert!(on.iter().all(|(_, config)| if offered {
            config["login"] == true
        } else {
            config.is_null()
        }));

        choose_manager(&b.app, &b.profile, Some("ardia"));
        b.app.tell_pages_field_providers();
        let off = configs(&b.engine.page_calls(live));
        assert!(off[on.len()..].iter().all(|(_, config)| config.is_null()));
        assert_eq!(off.len(), on.len() * 2);

        b.engine.emit(EngineEvent::PageMessage {
            tab: live,
            message: page_message("hello", json!({}), true, LOGIN_ORIGIN),
        });
        settle(&b.app);
        assert!(
            b.app.field_provider_frames.lock().of(live).is_empty(),
            "a new document forgets the old frames"
        );
    }

    #[test]
    fn the_quick_check_agrees_with_the_settings_choice() {
        let b = bench(None);
        for choice in [
            None,
            Some("ardia"),
            Some("none"),
            Some("plugin:vault"),
            Some(APPLE_PASSWORDS),
        ] {
            choose_manager(&b.app, &b.profile, choice);
            let state = b.app.store().snapshot();
            assert_eq!(
                b.app.uses_apple_passwords(&state, &b.profile),
                ardia_ui::settings::extras::effective_manager(b.app.as_ref(), &state, &b.profile)
                    == APPLE_PASSWORDS,
                "{choice:?}"
            );
        }
    }

    #[test]
    fn script_frames_stay_bounded_and_drop_frames_that_leave_the_site() {
        let mut frames = ScriptFrames::default();
        let tab = EngineTabId::from_raw(1).unwrap();
        for i in 0..(FRAMES_PER_TAB + 10) {
            frames.note(tab, &frame_hello(&format!("f{i}"), LOGIN_ORIGIN), true);
        }
        assert_eq!(frames.of(tab).len(), FRAMES_PER_TAB);
        assert_eq!(frames.of(tab).first().map(String::as_str), Some("f10"));
        frames.note(tab, &frame_hello("f20", "https://ads.example"), false);
        assert!(!frames.of(tab).contains(&"f20".to_owned()));
        frames.forget(tab);
        assert!(frames.of(tab).is_empty());
        frames.note(tab, &frame_hello("f1", LOGIN_ORIGIN), true);
        frames.keep_only(&[]);
        assert!(frames.of(tab).is_empty());
    }

    fn message(main_frame: bool, origin: Option<&str>) -> PageMessage {
        PageMessage {
            kind: "fieldProvider".into(),
            json: "{}".into(),
            frame_id: "f".into(),
            main_frame,
            origin: origin.map(str::to_owned),
        }
    }

    #[test]
    fn only_the_page_and_its_same_origin_frames_get_the_key() {
        let top = "https://login.example/sign-in?next=/";
        assert!(same_site_frame(&message(true, None), top));
        assert!(same_site_frame(
            &message(false, Some("https://login.example")),
            top
        ));
        assert!(!same_site_frame(
            &message(false, Some("https://ads.example")),
            top
        ));
        assert!(!same_site_frame(
            &message(false, Some("https://login.example:8443")),
            top
        ));
        assert!(!same_site_frame(&message(false, Some("null")), top));
        assert!(!same_site_frame(&message(false, None), top));
        assert!(!same_site_frame(
            &message(false, Some("null")),
            "about:blank"
        ));
    }

    #[test]
    fn a_click_counts_only_for_a_login_field_and_the_current_generation() {
        assert_eq!(
            clicked_field(&json!({"field": "password", "generation": 4}), 4),
            Some("password")
        );
        assert_eq!(
            clicked_field(&json!({"field": "code", "generation": 4}), 4),
            Some("code")
        );
        assert_eq!(
            clicked_field(&json!({"field": "password", "generation": 3}), 4),
            None
        );
        assert_eq!(
            clicked_field(&json!({"field": "search", "generation": 4}), 4),
            None
        );
        assert_eq!(clicked_field(&json!({"field": "password"}), 4), None);
    }

    #[test]
    fn the_page_config_turns_the_key_on_or_off() {
        let on: Value = serde_json::from_str(&field_provider_config(true, true, 7)).unwrap();
        assert_eq!(on["login"], true);
        assert_eq!(on["oneTimeCode"], true);
        assert_eq!(on["codeSetup"], false);
        assert_eq!(on["generation"], 7);
        assert_eq!(field_provider_config(false, true, 7), "null");
    }
}
