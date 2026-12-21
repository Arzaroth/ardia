use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use ardia_state::DataDir;
use ardia_state::air_traffic::{LinkSource, SourceApp};
use ardia_state::link_routing::source_app_key;
use ardia_state::persistence::documents::{MAX_RECENT_APPS, load_recent_apps, save_recent_apps};
use parking_lot::Mutex;

use crate::control_scope::{ControlScope, PerScope};

pub use crate::platform::link_sources::current_sender;

const REMEMBERED: usize = 64;

static UNSAVED: PerScope<VecDeque<(PathBuf, LinkSource)>> = PerScope::new();
static SAVING: PerScope<()> = PerScope::new();
static SENDERS: Mutex<VecDeque<(String, LinkSource)>> = Mutex::new(VecDeque::new());

pub fn remember(urls: &[String], source: &LinkSource) {
    if source.bundle_id.is_none() && source.app_name.is_none() {
        return;
    }
    let mut senders = SENDERS.lock();
    for url in urls.iter().filter(|u| !u.is_empty()) {
        senders.retain(|(known, _)| known != url);
        senders.push_back((url.clone(), source.clone()));
    }
    while senders.len() > REMEMBERED {
        senders.pop_front();
    }
}

pub fn take(url: &str) -> LinkSource {
    let mut senders = SENDERS.lock();
    let at = senders
        .iter()
        .position(|(known, _)| known == url || known.trim() == url);
    at.and_then(|i| senders.remove(i))
        .map(|(_, source)| source)
        .unwrap_or_default()
}

pub fn source_app_of(source: &LinkSource) -> Option<SourceApp> {
    let bundle_id = source
        .bundle_id
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_owned);
    let name = source
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .or_else(|| bundle_id.clone())?;
    Some(SourceApp { bundle_id, name })
}

pub fn with_recent_app(recent: &[SourceApp], source: &LinkSource) -> Option<Vec<SourceApp>> {
    let app = source_app_of(source)?;
    let key = source_app_key(&app);
    if recent
        .first()
        .is_some_and(|first| source_app_key(first) == key && first.name == app.name)
    {
        return None;
    }
    let mut next = vec![app];
    next.extend(recent.iter().filter(|a| source_app_key(a) != key).cloned());
    next.truncate(MAX_RECENT_APPS);
    Some(next)
}

pub fn note(data_dir: &Path, source: &LinkSource) {
    if source_app_of(source).is_none() {
        return;
    }
    UNSAVED.with(|unsaved| unsaved.push_back((data_dir.to_path_buf(), source.clone())));
    let scope = ControlScope::current();
    let spawned =
        crate::counted::utility_under("link-sources", crate::counted::token(), move || {
            scope.run(save_noted)
        });
    if let Err(problem) = spawned {
        log::warn!("[airTraffic] couldn't start saving link-sources.json: {problem}");
    }
}

fn save_noted() {
    SAVING.with(|()| {
        while let Some((data_dir, source)) = UNSAVED.with(VecDeque::pop_front) {
            save(&data_dir, &source);
        }
    });
}

fn save(data_dir: &Path, source: &LinkSource) {
    let dir = DataDir::new(data_dir.to_path_buf());
    let recent = load_recent_apps(&dir);
    if let Some(next) = with_recent_app(&recent, source)
        && let Err(problem) = save_recent_apps(&dir, &next)
    {
        log::warn!("[airTraffic] couldn't save link-sources.json: {problem}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(bundle: Option<&str>, name: Option<&str>) -> LinkSource {
        LinkSource {
            bundle_id: bundle.map(str::to_owned),
            app_name: name.map(str::to_owned),
        }
    }

    #[test]
    fn senders_are_kept_per_url_and_taken_once() {
        let slack = source(Some("com.tinyspeck.slackmacgap"), Some("Slack"));
        remember(&["https://a.test/one".into()], &slack);
        remember(&["https://a.test/two".into()], &LinkSource::default());
        assert_eq!(take("https://a.test/one"), slack);
        assert_eq!(take("https://a.test/one"), LinkSource::default());
        assert_eq!(take("https://a.test/two"), LinkSource::default());
    }

    #[test]
    fn recent_apps_move_to_the_front_like_the_old_store() {
        let slack = source(Some("com.tinyspeck.slackmacgap"), Some("Slack"));
        let first = with_recent_app(&[], &slack).expect("added");
        assert_eq!(first[0].name, "Slack");
        assert!(with_recent_app(&first, &slack).is_none());
        let mail = source(Some("com.apple.mail"), None);
        let next = with_recent_app(&first, &mail).expect("added");
        assert_eq!(next[0].name, "com.apple.mail");
        assert_eq!(next[1].name, "Slack");
        assert!(with_recent_app(&next, &LinkSource::default()).is_none());
    }

    #[test]
    fn noting_a_source_writes_link_sources_json() {
        let dir = tempfile::tempdir().expect("dir");
        let _scope = ControlScope::isolated();
        let saved = || load_recent_apps(&DataDir::new(dir.path().to_path_buf()));
        SAVING.with(|()| {
            for (bundle, name) in [("com.hnc.Discord", "Discord"), ("com.apple.mail", "Mail")] {
                note(dir.path(), &source(Some(bundle), Some(name)));
            }
            assert!(saved().is_empty(), "a link never waits for the save");
        });
        save_noted();
        let names: Vec<String> = saved().into_iter().map(|app| app.name).collect();
        assert_eq!(names, ["Mail", "Discord"], "the newest source comes first");
    }
}
