use ardia_telemetry::wire::Level;
use serde_json::{Map, Value, json};

pub const MESSAGE: &str = "main-frame load finished blank";

const BLANK: &str = "about:blank";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebTarget {
    scheme: &'static str,
    restricted_port: Option<u16>,
}

impl WebTarget {
    pub fn of(url: &str) -> Option<Self> {
        let scheme = match url::Url::parse(url).ok()?.scheme() {
            "http" => "http",
            "https" => "https",
            _ => return None,
        };
        Some(Self {
            scheme,
            restricted_port: crate::restricted_port::restricted_port(url),
        })
    }
}

pub fn finished_blank(finished_url: &str) -> bool {
    finished_url.eq_ignore_ascii_case(BLANK)
}

pub fn attributes(target: WebTarget, tab: &str, os_version: Option<&str>) -> Map<String, Value> {
    let mut attributes = Map::new();
    attributes.insert("scheme".into(), json!(target.scheme));
    attributes.insert(
        "restricted_port".into(),
        json!(target.restricted_port.is_some()),
    );
    if let Some(port) = target.restricted_port {
        attributes.insert("port".into(), json!(port));
    }
    attributes.insert("tab_id".into(), json!(tab));
    if let Some(version) = os_version {
        attributes.insert("os_version".into(), json!(version));
    }
    attributes
}

pub fn report_blank_finish(target: WebTarget, finished_url: &str, tab: &str) -> bool {
    if !finished_blank(finished_url) {
        return false;
    }
    let Some(client) = ardia_telemetry::client() else {
        return false;
    };
    let attributes = attributes(target, tab, client.info().os_version.as_deref());
    client.log(
        Level::Warn,
        MESSAGE,
        &attributes,
        ardia_telemetry::counts::consent_in_scope().as_ref(),
    );
    true
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ardia_telemetry::test_client;

    use super::*;

    const SETTLE: Duration = Duration::from_secs(30);

    fn target(url: &str) -> WebTarget {
        WebTarget::of(url).expect("an http or https address")
    }

    fn local_lines(started: &test_client::Started) -> Vec<Value> {
        assert!(started.client.persist_now(SETTLE));
        std::fs::read_dir(started.client.data_dir().join("Telemetry/local"))
            .map(|entries| {
                entries
                    .flatten()
                    .flat_map(|entry| {
                        std::fs::read_to_string(entry.path())
                            .unwrap_or_default()
                            .lines()
                            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                            .collect::<Vec<_>>()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn blank_logs(started: &test_client::Started) -> Vec<Value> {
        local_lines(started)
            .into_iter()
            .filter(|line| line["kind"] == "log" && line["message"] == MESSAGE)
            .collect()
    }

    fn settled_blank_logs(started: &test_client::Started) -> Vec<Value> {
        let until = std::time::Instant::now() + SETTLE;
        loop {
            let logs = blank_logs(started);
            if !logs.is_empty() || std::time::Instant::now() >= until {
                return logs;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn only_http_and_https_loads_are_remembered() {
        assert!(WebTarget::of("http://127.0.0.1:1/").is_some());
        assert!(WebTarget::of("https://example.com/").is_some());
        assert!(WebTarget::of("about:blank").is_none());
        assert!(WebTarget::of("file:///tmp/a.html").is_none());
        assert!(WebTarget::of("data:text/html,hi").is_none());
        assert!(WebTarget::of("ardia://settings").is_none());
        assert!(WebTarget::of("not a url").is_none());
    }

    #[test]
    fn only_about_blank_counts_as_a_blank_finish() {
        assert!(finished_blank("about:blank"));
        assert!(finished_blank("ABOUT:BLANK"));
        assert!(!finished_blank(""));
        assert!(!finished_blank("about:blank#x"));
        assert!(!finished_blank("http://host.example:1/"));
    }

    #[test]
    fn the_record_names_the_scheme_the_port_check_and_the_tab_but_never_the_address() {
        let restricted = attributes(
            target("http://secret-host.example:1/private/path?q=token#frag"),
            "tab-7",
            Some("26.0.1"),
        );
        assert_eq!(restricted["scheme"], json!("http"));
        assert_eq!(restricted["restricted_port"], json!(true));
        assert_eq!(restricted["port"], json!(1));
        assert_eq!(restricted["tab_id"], json!("tab-7"));
        assert_eq!(restricted["os_version"], json!("26.0.1"));
        let text = Value::Object(restricted).to_string();
        for leaked in ["secret-host", "private", "token", "frag", "http://"] {
            assert!(!text.contains(leaked), "{leaked} must not be recorded");
        }

        let open = attributes(target("https://example.com:8443/a"), "tab-8", None);
        assert_eq!(open["scheme"], json!("https"));
        assert_eq!(open["restricted_port"], json!(false));
        assert!(!open.contains_key("port"));
        assert!(!open.contains_key("os_version"));
        let default_port = attributes(target("https://example.com/"), "tab-9", None);
        assert_eq!(default_port["restricted_port"], json!(false));
    }

    #[test]
    fn a_restricted_port_load_that_finished_blank_is_logged_once_as_a_warning() {
        let started = test_client::start(true);
        assert!(report_blank_finish(
            target("http://host.example:1/"),
            "about:blank",
            "tab-1"
        ));

        let logs = settled_blank_logs(&started);
        assert_eq!(logs.len(), 1);
        let log = &logs[0];
        assert_eq!(log["level"], json!("warn"));
        assert_eq!(log["sent"], json!(true));
        let attributes = &log["attributes"];
        assert_eq!(attributes["scheme"], json!("http"));
        assert_eq!(attributes["restricted_port"], json!(true));
        assert_eq!(attributes["port"], json!(1));
        assert_eq!(attributes["tab_id"], json!("tab-1"));
        assert!(!log.to_string().contains("host.example"));
    }

    #[test]
    fn a_load_that_finished_on_a_real_page_is_not_logged() {
        let started = test_client::start(true);
        assert!(!report_blank_finish(
            target("http://host.example:1/"),
            "http://host.example:1/",
            "tab-2"
        ));
        assert!(!report_blank_finish(
            target("https://example.com/"),
            "",
            "tab-2"
        ));
        assert!(blank_logs(&started).is_empty());
    }

    #[test]
    fn a_blank_finish_while_sharing_is_off_stays_on_this_device_only() {
        let started = test_client::start(false);
        assert!(report_blank_finish(
            target("https://host.example:1/"),
            "about:blank",
            "tab-3"
        ));

        let logs = settled_blank_logs(&started);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0]["sent"], json!(false));
    }

    #[test]
    fn without_a_telemetry_client_nothing_is_logged() {
        let _serial = test_client::serial();
        let _scope = ardia_telemetry::scope::isolated();
        ardia_telemetry::client::stop();
        assert!(!report_blank_finish(
            target("http://host.example:1/"),
            "about:blank",
            "tab-4"
        ));
    }
}
