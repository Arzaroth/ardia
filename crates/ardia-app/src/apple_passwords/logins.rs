use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ardia_engine::{EngineTabId, PageMessage};
use ardia_state::TabId;
use ardia_webkit::dropdown::{PASSWORDS_ICON, Row};
use futures::channel::oneshot;
use parking_lot::Mutex;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::helper::{self, Answer, Ask, Entry, Helper, Problem};
use crate::AppCoordinator;
use crate::webkit::suggestions;

pub const LIST_SHOWN: &str = "apple_passwords_list_shown";
pub const CONNECT_SHOWN: &str = "apple_passwords_connect_shown";
pub const LOGIN_PICKED: &str = "apple_passwords_login_picked";
pub const LOGIN_FILLED: &str = "apple_passwords_login_filled";
pub const FILL_FAILED: &str = "apple_passwords_fill_failed";
pub const PAIRED: &str = "apple_passwords_paired";
pub const PAIRING_FAILED: &str = "apple_passwords_pairing_failed";

const TEST_HELPER_ENV: &str = "ARDIA_TEST_APPLE_PASSWORDS_HELPER";
const LISTING_LIFETIME: Duration = Duration::from_secs(30);
const PICK_GUARD: Duration = Duration::from_millis(250);
const CODE_DIGITS: usize = 6;
const CODE_FOCUS_CHECKS: [Duration; 2] = [Duration::from_millis(300), Duration::from_secs(1)];
const PAIRING_TRIES: usize = 5;

const CONNECT_ROW: &str = "connect";
const OTHER_ROW: &str = "other";
const LOGIN_ROW: &str = "login:";
const ABOUT_ROW: &str = "about";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageField {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub view_width: f64,
}

impl PageField {
    pub fn in_view(self, width: f64, height: f64, flipped: bool) -> (f64, f64, f64, f64) {
        let scale = width / self.view_width;
        let tall = self.height * scale;
        let top = self.y * scale;
        let y = if flipped { top } else { height - top - tall };
        (self.x * scale, y, self.width * scale, tall)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    tab: TabId,
    engine_tab: EngineTabId,
    frame: Option<String>,
    origin: String,
    host: String,
    insecure: bool,
    typed: String,
    from_key: bool,
    has_password: bool,
    place: PageField,
}

struct Listing {
    host: String,
    at: Instant,
    entries: Vec<Entry>,
}

#[derive(Default)]
struct Book {
    field: Option<Field>,
    listing: Option<Listing>,
    shown_at: Option<Instant>,
    snoozed: HashSet<String>,
    ticket: u64,
    pairing: Option<TabId>,
}

#[derive(Default)]
pub struct AppleLogins {
    helper: Helper,
    book: Mutex<Book>,
}

fn number(data: &Value, name: &str) -> Option<f64> {
    data.get(name)?.as_f64().filter(|value| value.is_finite())
}

fn field_of(
    tab: &TabId,
    engine_tab: EngineTabId,
    message: &PageMessage,
    data: &Value,
) -> Option<Field> {
    let origin = message.origin.clone().filter(|origin| origin != "null")?;
    let parsed = url::Url::parse(&origin).ok()?;
    let insecure = match parsed.scheme() {
        "https" => false,
        "http" => true,
        _ => return None,
    };
    let flag = |name: &str| data.get(name).and_then(Value::as_bool) == Some(true);
    let place = PageField {
        x: number(data, "x")?,
        y: number(data, "y")?,
        width: number(data, "width").filter(|width| *width > 0.0)?,
        height: number(data, "height").filter(|height| *height > 0.0)?,
        view_width: number(data, "viewWidth").filter(|width| *width > 0.0)?,
    };
    Some(Field {
        tab: tab.clone(),
        engine_tab,
        frame: (!message.main_frame).then(|| message.frame_id.clone()),
        host: parsed.host_str()?.to_lowercase(),
        origin,
        insecure,
        typed: data
            .get("typed")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase(),
        from_key: flag("key"),
        has_password: flag("hasPassword"),
        place,
    })
}

fn users_for(entries: &[Entry], insecure: bool, typed: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut users: Vec<String> = entries
        .iter()
        .filter(|entry| {
            let plain = |site: &String| site.to_lowercase().starts_with("http://");
            if insecure {
                entry.sites.iter().any(plain)
            } else {
                entry.sites.is_empty() || entry.sites.iter().any(|site| !plain(site))
            }
        })
        .filter(|entry| entry.user.to_lowercase().starts_with(typed))
        .filter(|entry| seen.insert(entry.user.clone()))
        .map(|entry| entry.user.clone())
        .collect();
    users.sort_by_key(|user| user.to_lowercase());
    users
}

fn login_rows(users: &[String], host: &str) -> Vec<Row> {
    let site = host.strip_prefix("www.").unwrap_or(host);
    users
        .iter()
        .map(|user| {
            let title = if user.is_empty() { "No username" } else { user };
            let mut row = Row::new(&format!("{LOGIN_ROW}{user}"), title, site, PASSWORDS_ICON);
            row.muted = user.is_empty();
            row
        })
        .collect()
}

fn connect_rows() -> Vec<Row> {
    let mut about = Row::new(
        ABOUT_ROW,
        "Show this site's logins here. Your Mac gives you a six-digit code to type, and Ardia stays connected until you quit it.",
        "",
        "",
    );
    about.enabled = false;
    vec![
        Row::new(CONNECT_ROW, "Connect Apple Passwords", "", PASSWORDS_ICON),
        Row::new(OTHER_ROW, "Other Passwords…", "", PASSWORDS_ICON),
        about,
    ]
}

fn code_of(typed: &str) -> Option<Zeroizing<String>> {
    let digits: Zeroizing<String> =
        Zeroizing::new(typed.chars().filter(|c| !c.is_whitespace()).collect());
    (digits.len() == CODE_DIGITS && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(digits)
}

impl AppCoordinator {
    fn apple_helper(&self) -> Option<PathBuf> {
        if self.config.scratch
            && let Some(fake) = std::env::var_os(TEST_HELPER_ENV)
        {
            return Some(fake.into());
        }
        if !ardia_webkit::passkeys::entitled() || self.apple_logins.helper.refused() {
            return None;
        }
        helper::system_program()
    }

    pub(crate) fn apple_logins_listed(&self) -> bool {
        self.apple_helper().is_some()
    }

    async fn ask_apple(&self, ask: Ask) -> Result<Answer, Problem> {
        let program = self.apple_helper().ok_or(Problem::Missing)?;
        self.apple_logins.helper.ask(program, ask).await
    }

    pub(super) fn apple_login_message(
        &self,
        tab: &TabId,
        engine_tab: EngineTabId,
        message: &PageMessage,
        data: &Value,
    ) {
        match data.get("event").and_then(Value::as_str) {
            Some("show") => {
                let Some(field) = field_of(tab, engine_tab, message, data) else {
                    return;
                };
                if field.from_key && self.apple_logins.helper.connected() {
                    self.close_apple_logins(tab);
                    return self.show_passwords_panel(engine_tab);
                }
                self.show_apple_logins(field);
            }
            Some("move") => {
                let key = data.get("move").and_then(Value::as_str).unwrap_or_default();
                if self.apple_field_in(tab).is_none() {
                    return;
                }
                if key == "escape"
                    && !self.apple_logins.helper.connected()
                    && let Some(field) = self.apple_field_in(tab)
                {
                    self.apple_logins.book.lock().snoozed.insert(field.host);
                }
                suggestions::key(
                    key,
                    |row| self.apple_row_picked(&row.id),
                    || self.close_apple_logins(tab),
                );
            }
            Some("filled") => ardia_telemetry::counts::count(LOGIN_FILLED),
            Some("missed") => ardia_telemetry::counts::count(FILL_FAILED),
            _ => self.close_apple_logins(tab),
        }
    }

    fn apple_field_in(&self, tab: &TabId) -> Option<Field> {
        self.apple_logins
            .book
            .lock()
            .field
            .clone()
            .filter(|field| &field.tab == tab)
    }

    fn show_apple_logins(&self, field: Field) {
        let connected = self.apple_logins.helper.connected();
        let (ticket, cached) = {
            let mut book = self.apple_logins.book.lock();
            if field.from_key {
                book.snoozed.remove(&field.host);
            }
            if book.pairing.is_some() || (!connected && book.snoozed.contains(&field.host)) {
                return;
            }
            book.ticket += 1;
            book.field = Some(field.clone());
            let cached = book
                .listing
                .as_ref()
                .filter(|listing| {
                    connected
                        && listing.host == field.host
                        && listing.at.elapsed() < LISTING_LIFETIME
                })
                .map(|listing| listing.entries.clone());
            (book.ticket, cached)
        };
        if !connected {
            if field.typed.is_empty() {
                self.present_apple_rows(&field, connect_rows(), false, CONNECT_SHOWN);
            } else {
                self.close_apple_logins(&field.tab);
            }
            return;
        }
        if let Some(entries) = cached {
            return self.present_apple_logins(&field, &entries);
        }
        let me = self.weak();
        self.spawn(async move {
            let Some(app) = me.upgrade() else {
                return;
            };
            let host = field.host.clone();
            let entries = match app.ask_apple(Ask::Logins { host: host.clone() }).await {
                Ok(Answer::Logins(entries)) => entries,
                Ok(_) | Err(Problem::Replaced) => return,
                Err(problem) => {
                    log::info!("Apple Passwords didn't list logins: {problem:?}");
                    if app.apple_logins.book.lock().ticket == ticket {
                        if problem == Problem::NotConnected {
                            app.show_apple_logins(field);
                        } else {
                            app.close_apple_logins(&field.tab);
                        }
                    }
                    return;
                }
            };
            let current = {
                let mut book = app.apple_logins.book.lock();
                book.listing = Some(Listing {
                    host,
                    at: Instant::now(),
                    entries: entries.clone(),
                });
                book.ticket == ticket
            };
            if current {
                app.present_apple_logins(&field, &entries);
            }
        });
    }

    fn present_apple_logins(&self, field: &Field, entries: &[Entry]) {
        let users = users_for(entries, field.insecure, &field.typed);
        let nothing_to_add =
            !field.has_password && users.len() == 1 && users[0].to_lowercase() == field.typed;
        if !users.is_empty() && !nothing_to_add {
            let rows = login_rows(&users, &field.host);
            return self.present_apple_rows(field, rows, true, LIST_SHOWN);
        }
        self.close_apple_logins(&field.tab);
        if field.from_key {
            self.show_passwords_panel(field.engine_tab);
        }
    }

    fn present_apple_rows(
        &self,
        field: &Field,
        rows: Vec<Row>,
        first_chosen: bool,
        counted: &'static str,
    ) {
        let shown = suggestions::show_on_page(
            self,
            &field.tab,
            field.engine_tab,
            rows,
            first_chosen,
            field.place,
            |app, _, row| app.apple_row_picked(&row.id),
            |app, tab| app.tell_page_apple_list(tab),
            |app, tab| {
                app.tell_page_apple_list(tab);
                app.forget_apple_field(tab);
            },
        );
        if shown.is_err() {
            return self.close_apple_logins(&field.tab);
        }
        let first = {
            let mut book = self.apple_logins.book.lock();
            let first = book.shown_at.is_none();
            book.shown_at.get_or_insert_with(Instant::now);
            first
        };
        if first {
            ardia_telemetry::counts::count(counted);
        }
    }

    fn forget_apple_field(&self, tab: &TabId) -> Option<Field> {
        let mut book = self.apple_logins.book.lock();
        if book.field.as_ref().is_none_or(|field| &field.tab != tab) {
            return None;
        }
        book.ticket += 1;
        book.shown_at = None;
        book.field.take()
    }

    pub(crate) fn leave_apple_logins(&self, tab: &TabId) {
        self.close_apple_logins(tab);
        let pairing = self.apple_logins.book.lock().pairing.clone();
        if pairing.as_ref() == Some(tab) {
            suggestions::close_code();
        }
    }

    pub(crate) fn close_apple_logins(&self, tab: &TabId) {
        let Some(field) = self.forget_apple_field(tab) else {
            return;
        };
        suggestions::close();
        self.tell_field(&field, &json!({ "open": false, "picking": false }));
    }

    fn tell_page_apple_list(&self, tab: &TabId) {
        if let Some(field) = self.apple_field_in(tab) {
            let (open, picking) = suggestions::state();
            self.tell_field(&field, &json!({ "open": open, "picking": picking }));
        }
    }

    fn tell_field(&self, field: &Field, message: &Value) {
        let Some(engine) = self.engine() else {
            return;
        };
        let message = Zeroizing::new(message.to_string());
        let sent = match &field.frame {
            Some(frame) => {
                engine.call_frame(field.engine_tab, frame, "fieldLogins", message.as_str())
            }
            None => engine.call_page(field.engine_tab, "fieldLogins", message.as_str()),
        };
        if sent.is_err() {
            log::debug!("the login list's state didn't reach the page");
        }
    }

    fn apple_row_picked(&self, row: &str) {
        let field = {
            let book = self.apple_logins.book.lock();
            if book.shown_at.is_none_or(|at| at.elapsed() < PICK_GUARD) {
                return;
            }
            book.field.clone()
        };
        let Some(field) = field else {
            return;
        };
        self.close_apple_logins(&field.tab);
        match row {
            CONNECT_ROW => self.connect_apple_passwords(field),
            OTHER_ROW => self.show_passwords_panel(field.engine_tab),
            row => {
                if let Some(user) = row.strip_prefix(LOGIN_ROW) {
                    self.fill_apple_login(field, user.to_owned());
                }
            }
        }
    }

    fn fill_apple_login(&self, field: Field, user: String) {
        ardia_telemetry::counts::count(LOGIN_PICKED);
        if !field.has_password {
            return self.send_apple_login(&field, &user, None);
        }
        let me = self.weak();
        self.spawn(async move {
            let Some(app) = me.upgrade() else {
                return;
            };
            let ask = Ask::Password {
                host: field.host.clone(),
                user: user.clone(),
            };
            match app.ask_apple(ask).await {
                Ok(Answer::Password(password)) => {
                    app.send_apple_login(&field, &user, Some(&password));
                }
                Ok(_) | Err(Problem::Replaced) => {}
                Err(problem) => {
                    log::info!("Apple Passwords didn't hand over a login: {problem:?}");
                    ardia_telemetry::counts::count(FILL_FAILED);
                }
            }
        });
    }

    fn send_apple_login(&self, field: &Field, user: &str, password: Option<&str>) {
        let state = self.store.snapshot();
        if self.engine_tab(&field.tab) != Some(field.engine_tab)
            || self.tab_uses_apple_passwords(&state, &field.tab).is_none()
        {
            return;
        }
        self.tell_field(
            field,
            &json!({
                "fill": { "origin": field.origin, "username": user, "password": password },
            }),
        );
    }

    fn connect_apple_passwords(&self, field: Field) {
        {
            let mut book = self.apple_logins.book.lock();
            if book.pairing.is_some() {
                return;
            }
            book.pairing = Some(field.tab.clone());
        }
        let me = self.weak();
        self.spawn(async move {
            let Some(app) = me.upgrade() else {
                return;
            };
            let outcome = app.pair_apple_passwords(&field).await;
            suggestions::close_code();
            {
                let mut book = app.apple_logins.book.lock();
                book.pairing = None;
                book.listing = None;
            }
            match outcome {
                Ok(true) => {
                    ardia_telemetry::counts::count(PAIRED);
                    app.show_apple_logins(field);
                }
                Ok(false) => {}
                Err(problem) => {
                    log::warn!("Apple Passwords didn't connect: {problem:?}");
                    ardia_telemetry::counts::count(PAIRING_FAILED);
                    if app.apple_logins.helper.refused() {
                        app.tell_pages_field_providers();
                    }
                    app.show_passwords_panel(field.engine_tab);
                }
            }
        });
    }

    fn ask_apple_code(&self, field: &Field, message: &str) -> oneshot::Receiver<Option<String>> {
        let prompt = ardia_ui::TextPrompt {
            title: "Connect Apple Passwords".into(),
            message: message.into(),
            ..Default::default()
        };
        if let Some(reply) = self.tested_prompt(&prompt) {
            return reply;
        }
        if !self.a_person_can_see_questions() {
            return oneshot::channel().1;
        }
        let reply = suggestions::ask_code(self, field.engine_tab, field.place, message);
        for delay in CODE_FOCUS_CHECKS {
            self.later_under(
                "apple passwords code focus",
                crate::counted::token(),
                delay,
                |_| suggestions::keep_code_focused(),
            );
        }
        reply
    }

    async fn pair_apple_passwords(&self, field: &Field) -> Result<bool, Problem> {
        let mut message = "Type the code your Mac is showing.";
        for _ in 0..PAIRING_TRIES {
            self.ask_apple(Ask::ShowCode).await?;
            let typed = self
                .ask_apple_code(field, message)
                .await
                .ok()
                .flatten()
                .map(Zeroizing::new);
            let Some(typed) = typed else {
                self.ask_apple(Ask::CancelCode).await?;
                return Ok(false);
            };
            message = "That didn't match. Type the new code.";
            let Some(code) = code_of(&typed) else {
                self.ask_apple(Ask::CancelCode).await?;
                continue;
            };
            match self.ask_apple(Ask::CheckCode(code)).await {
                Ok(_) => return Ok(true),
                Err(Problem::WrongCode) => {}
                Err(problem) => return Err(problem),
            }
        }
        Err(Problem::WrongCode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(user: &str, sites: &[&str]) -> Entry {
        Entry {
            user: user.into(),
            sites: sites.iter().map(|site| (*site).to_owned()).collect(),
        }
    }

    #[test]
    fn an_http_page_is_only_offered_logins_saved_for_http() {
        let entries = [
            entry("Zed", &["a.example"]),
            entry("ann", &["https://a.example"]),
            entry("old", &["http://a.example"]),
            entry("ann", &["b.a.example"]),
        ];
        assert_eq!(users_for(&entries, false, ""), ["ann", "Zed"]);
        assert_eq!(users_for(&entries, true, ""), ["old"]);
        assert_eq!(users_for(&entries, false, "z"), ["Zed"]);
        assert!(users_for(&entries, false, "nobody").is_empty());
    }

    #[test]
    fn the_list_holds_only_this_sites_logins_under_its_name() {
        let rows = login_rows(&["ann".into(), String::new()], "www.a.example");
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].id.as_str(), rows[0].title.as_str()),
            ("login:ann", "ann")
        );
        assert_eq!(
            (rows[1].title.as_str(), rows[1].muted),
            ("No username", true)
        );
        assert!(
            rows.iter()
                .all(|row| row.detail == "a.example" && row.enabled)
        );
    }

    #[test]
    fn a_field_lands_in_the_same_spot_in_flipped_and_unflipped_views_at_any_zoom() {
        let field = PageField {
            x: 100.0,
            y: 50.0,
            width: 200.0,
            height: 30.0,
            view_width: 500.0,
        };
        assert_eq!(
            field.in_view(1000.0, 800.0, true),
            (200.0, 100.0, 400.0, 60.0)
        );
        assert_eq!(
            field.in_view(1000.0, 800.0, false),
            (200.0, 640.0, 400.0, 60.0)
        );
    }

    #[test]
    fn only_six_digits_count_as_a_code() {
        assert_eq!(
            code_of(" 123 456 ").as_deref().map(String::as_str),
            Some("123456")
        );
        for typed in ["", "12345", "1234567", "12345a", "١٢٣"] {
            assert!(code_of(typed).is_none(), "{typed}");
        }
    }

    #[test]
    fn a_field_takes_its_site_from_the_engine_and_needs_a_real_place() {
        let message = |origin: Option<&str>| PageMessage {
            kind: "fieldLogins".into(),
            json: String::new(),
            frame_id: String::new(),
            main_frame: true,
            origin: origin.map(str::to_owned),
        };
        let place = json!({
            "x": 1, "y": 2, "width": 200, "height": 30, "viewWidth": 900,
            "origin": "https://bank.example", "typed": "AN",
        });
        let of = |origin, data: &Value| {
            field_of(
                &TabId::new("t"),
                EngineTabId::from_raw(1).unwrap(),
                &message(origin),
                data,
            )
        };
        let field = of(Some("https://X.example"), &place).unwrap();
        assert_eq!((field.host.as_str(), field.insecure), ("x.example", false));
        assert_eq!(field.typed, "an");
        assert!(of(Some("http://x.example"), &place).unwrap().insecure);
        assert!(of(Some("null"), &place).is_none());
        assert!(of(Some("file://"), &place).is_none());
        assert!(of(None, &place).is_none());
        let mut flat = place;
        flat["width"] = json!(0);
        assert!(of(Some("https://x.example"), &flat).is_none());
    }
}
