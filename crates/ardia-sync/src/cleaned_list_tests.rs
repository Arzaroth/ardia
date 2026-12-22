use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_state::actions::{Action, NewTab, ProfilePatch, Topics};
use ardia_state::sync::SyncDoc;
use ardia_state::{BrowserState, BrowserStore, Interest, ProfileId, Subscription, TabId};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::adapters::pinned::open_tabs::closed_open_tabs;
use crate::choices::{SyncChoice, write_choices_on};
use crate::crash_tests::stored_doc;
use crate::keys::FileKeyStore;
use crate::rebase_tests::{create_profile, default_profile, del_profile};
use crate::store::{RealFs, migrate};
use crate::tab_lists;
use crate::tests::{Mac, fresh_store, mac, open_engine, open_win, pstr, tmp};

const LIST: &str = "tabsCleaned";
const PAGE: &str = "https://cleaned.example/";

fn watch_closes(m: &Mac) -> Subscription {
    let before = Mutex::new(m.store.read(BrowserState::tab_diff_snapshot));
    let engine = Arc::downgrade(&m.engine);
    let topics = Topics::TABS | Topics::PROFILES | Topics::GROUPS | Topics::WINDOWS;
    m.store.subscribe(Interest::Topics(topics), move |update| {
        let next = update.state.tab_diff_snapshot();
        let prev = std::mem::replace(&mut *before.lock(), next);
        if let Some(engine) = engine.upgrade() {
            engine.record_open_tab_closes(&closed_open_tabs(&prev, &update.state, false));
            engine.note_cleaned_tabs(&prev, &update.state);
        }
    })
}

fn sync_open_tabs(m: &Mac, profile: &ProfileId, on: bool) {
    let patch = ProfilePatch {
        sync_tabs: Some(on),
        ..ProfilePatch::default()
    };
    let profile = profile.clone();
    let update = Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    };
    m.store.dispatch(update).unwrap();
    assert!(m.engine.set_open_tabs_synced(&profile, on));
}

struct Pair {
    folder: TempDir,
    here: Mac,
    there: Mac,
    words: String,
    _watches: [Subscription; 2],
}

impl Pair {
    fn new() -> Pair {
        let (folder, here, there) = (tmp(), mac("cleaned-here"), mac("cleaned-there"));
        for m in [&here, &there] {
            open_win(&m.store, &default_profile(), Some("file:///home.html"));
        }
        let path = here.turn_on_dir(folder.path());
        sync_open_tabs(&here, &default_profile(), true);
        here.cycles(2);
        let words = here.words();
        there.engine.enter_phrase(&path, &words).unwrap();
        let _watches = [watch_closes(&here), watch_closes(&there)];
        let pair = Pair {
            folder,
            here,
            there,
            words,
            _watches,
        };
        pair.settle();
        pair
    }

    fn settle(&self) {
        for _ in 0..4 {
            self.there.cycles(1);
            self.here.cycles(1);
        }
    }

    fn open_everywhere(&self) -> TabId {
        let tab = open_behind(&self.here, &default_profile());
        self.settle();
        assert!(holds(&self.there, &tab), "the tab reached the other device");
        tab
    }

    fn assert_only_there(&self, tab: &TabId, when: &str) {
        assert!(holds(&self.there, tab), "{when}: still open there");
        assert!(!holds(&self.here, tab), "{when}: open again here");
    }
}

fn open_behind(m: &Mac, profile: &ProfileId) -> TabId {
    let window = m.store.snapshot().main_window_for(Some(profile)).cloned();
    let tab = NewTab {
        url: Some(PAGE.into()),
        background: true,
        ..NewTab::default()
    };
    let window = window.unwrap();
    let opened = m.store.dispatch(Action::NewTab { window, tab });
    opened.unwrap().tab.unwrap()
}

fn holds(m: &Mac, tab: &TabId) -> bool {
    let state = m.store.snapshot();
    state.tabs.values().any(|t| t.pin_key() == tab.as_str())
}

fn clean(store: &BrowserStore, tab: &TabId) {
    let tabs = vec![tab.clone()];
    store.dispatch(Action::CleanUpTabs { tabs }).unwrap();
    assert!(!store.snapshot().tabs.contains_key(tab));
}

fn empty_recently_cleaned(store: &BrowserStore) {
    let mut next = (*store.snapshot()).clone();
    Arc::make_mut(&mut next.closed).cleaned_tabs.clear();
    store.replace(next);
}

fn listed(m: &Mac, tab: &TabId) -> bool {
    let doc = m.engine.doc.lock();
    let list = doc.extra.get(LIST).map(Value::to_string);
    list.is_some_and(|list| list.contains(&format!("\"{tab}\"")))
}

fn sync_id_of(m: &Mac, profile: &ProfileId) -> String {
    let doc = m.engine.doc.lock();
    doc.profiles[profile.as_str()].sync_id.clone()
}

#[test]
fn a_clean_up_while_a_sync_is_running_is_remembered() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    let (store, cleaned) = (pair.here.store.clone(), tab.clone());
    let done = AtomicBool::new(false);
    pair.here.engine.hooks.lock().snapshot_taken = Some(Arc::new(move || {
        if !done.swap(true, Ordering::SeqCst) {
            clean(&store, &cleaned);
            empty_recently_cleaned(&store);
        }
    }));
    pair.settle();
    pair.assert_only_there(&tab, "cleaned during a sync");
}

#[test]
fn the_saved_list_is_enough_after_a_relaunch() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    empty_recently_cleaned(&pair.here.store);
    let deadline = Instant::now() + Duration::from_secs(20);
    let closed = pair.here.engine.shutdown_by(deadline);
    assert!(closed.finished && closed.succeeded);
    let (data, store) = (pair.here.data.path(), pair.here.store.clone());
    let again = open_engine(data, store, &pair.here.name);
    for _ in 0..4 {
        again.run_cycle_now(false, false);
    }
    pair.assert_only_there(&tab, "relaunched");
}

fn rename(m: &Mac, profile: &ProfileId, name: &str) {
    let patch = ProfilePatch {
        name: Some(name.into()),
        ..ProfilePatch::default()
    };
    let profile = profile.clone();
    let update = Action::UpdateProfile { profile, patch };
    m.store.dispatch(update).unwrap();
}

#[test]
fn a_profile_renamed_while_sync_was_off_keeps_its_cleaned_tab_away() {
    let pair = Pair::new();
    let work = create_profile(&pair.here.store, "Work");
    open_win(&pair.here.store, &work, Some("file:///work.html"));
    pair.settle();
    sync_open_tabs(&pair.here, &work, true);
    let tab = open_behind(&pair.here, &work);
    pair.settle();
    let first = sync_id_of(&pair.here, &work);
    clean(&pair.here.store, &tab);
    pair.settle();
    let path = pstr(pair.folder.path());
    for name in ["Office", "Work"] {
        pair.here.engine.stop(false);
        rename(&pair.here, &work, name);
        empty_recently_cleaned(&pair.here.store);
        pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
        pair.settle();
        assert!(!holds(&pair.here, &tab), "renamed to {name}");
    }
    assert_eq!(sync_id_of(&pair.here, &work), first, "its old data again");
}

#[test]
fn a_tab_brought_back_while_a_sync_is_running_leaves_the_list_for_good() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    let store = pair.here.store.clone();
    let done = AtomicBool::new(false);
    pair.here.engine.hooks.lock().snapshot_taken = Some(Arc::new(move || {
        if !done.swap(true, Ordering::SeqCst) {
            let id = store.snapshot().closed.cleaned_tabs[0].id.clone();
            let restore = Action::RestoreClosed { id, window: None };
            store.dispatch(restore).unwrap();
        }
    }));
    pair.settle();
    assert!(holds(&pair.here, &tab) && holds(&pair.there, &tab));
    assert!(!listed(&pair.here, &tab), "an open tab isn't kept away");
}

#[test]
fn all_of_sync_off_and_on_keeps_a_cleaned_tab_away() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    pair.here.engine.stop(false);
    empty_recently_cleaned(&pair.here.store);
    let path = pstr(pair.folder.path());
    pair.here.engine.enter_phrase(&path, &pair.words).unwrap();
    pair.settle();
    pair.assert_only_there(&tab, "sync off and on");
}

#[test]
fn all_open_tabs_off_and_on_keeps_a_cleaned_tab_away() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    sync_open_tabs(&pair.here, &default_profile(), false);
    pair.settle();
    let state = pair.there.store.snapshot();
    let off = !state.profiles[&default_profile()].sync_tabs;
    assert!(off, "the switch reached the other device");
    empty_recently_cleaned(&pair.here.store);
    sync_open_tabs(&pair.here, &default_profile(), true);
    pair.settle();
    pair.assert_only_there(&tab, "All Open Tabs off and on");
}

#[test]
fn the_switch_arriving_from_another_computer_opens_nothing_cleaned_here() {
    let pair = Pair::new();
    let known = pair.open_everywhere();
    sync_open_tabs(&pair.here, &default_profile(), false);
    pair.settle();
    let never_synced = open_behind(&pair.here, &default_profile());
    for tab in [&known, &never_synced] {
        clean(&pair.here.store, tab);
    }
    pair.settle();
    empty_recently_cleaned(&pair.here.store);
    sync_open_tabs(&pair.there, &default_profile(), true);
    pair.settle();
    let state = pair.here.store.snapshot();
    let on = state.profiles[&default_profile()].sync_tabs;
    assert!(on, "the switch arrived from the other computer");
    pair.assert_only_there(&known, "the switch arrived");
    assert!(!holds(&pair.here, &never_synced) && !holds(&pair.there, &never_synced));
}

#[test]
fn a_profile_off_and_on_keeps_a_cleaned_tab_away() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(
        pair.here
            .engine
            .set_profile_synced(&default_profile(), false)
    );
    pair.settle();
    empty_recently_cleaned(&pair.here.store);
    assert!(
        pair.here
            .engine
            .set_profile_synced(&default_profile(), true)
    );
    pair.settle();
    pair.assert_only_there(&tab, "the profile's sync off and on");
}

#[test]
fn a_tab_deleted_elsewhere_stays_listed_for_now() {
    let pair = Pair::new();
    let tab = pair.open_everywhere();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    let close = Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window: false,
    };
    pair.there.store.dispatch(close).unwrap();
    pair.settle();
    assert!(!holds(&pair.there, &tab) && !holds(&pair.here, &tab));
    empty_recently_cleaned(&pair.here.store);
    pair.settle();
    assert!(listed(&pair.here, &tab), "Undo there could bring it back");
}

#[test]
fn a_deleted_profile_takes_its_list_along() {
    let pair = Pair::new();
    let work = create_profile(&pair.here.store, "Work");
    open_win(&pair.here.store, &work, Some("file:///work.html"));
    pair.settle();
    sync_open_tabs(&pair.here, &work, true);
    let tab = open_behind(&pair.here, &work);
    pair.settle();
    clean(&pair.here.store, &tab);
    pair.settle();
    assert!(listed(&pair.here, &tab), "the clean-up is remembered");
    del_profile(&pair.here.store, &work);
    pair.settle();
    assert!(!listed(&pair.here, &tab), "the profile is gone");
}

fn with_list(list: Value) -> SyncDoc {
    let mut doc = SyncDoc::default();
    doc.extra.insert(LIST.into(), list);
    doc
}

#[test]
fn merging_a_finished_cycle_keeps_what_was_cleaned_meanwhile() {
    let list = json!({ "p:1": ["cleaned meanwhile"] });
    let mut live = with_list(list.clone());
    crate::merge_back(&mut live, SyncDoc::default());
    assert_eq!(live.extra.get(LIST), Some(&list));
}

#[test]
fn merging_a_finished_cycle_does_not_bring_an_emptied_list_back() {
    let mut live = with_list(json!({}));
    let older = with_list(json!({ "default": ["restored meanwhile"] }));
    crate::merge_back(&mut live, older);
    assert_eq!(live.extra.get(LIST), Some(&json!({})));
}

#[test]
fn a_list_waiting_in_the_old_file_merges_with_another_writers() {
    let dir = tmp();
    let theirs = with_list(json!({ "p:1": ["known", "theirs"] }));
    let bytes = serde_json::to_vec(&theirs.to_value()).unwrap();
    std::fs::write(dir.path().join(migrate::LEGACY_DOC), bytes).unwrap();
    let before = with_list(json!({ "p:1": ["known"] }));
    let after = with_list(json!({ "p:1": ["known", "mine"] }));
    migrate::patch_legacy_doc(&RealFs, dir.path(), &before, &after).unwrap();
    let saved = migrate::waiting_legacy_doc(&RealFs, dir.path()).unwrap();
    let expected = json!({ "p:1": ["known", "theirs", "mine"] });
    assert_eq!(saved.extra.get(LIST), Some(&expected));
}

#[test]
fn both_lists_survive_the_move_out_of_the_old_file() {
    let lists = |closes: &[&str], cleaned: &[&str]| {
        let mut doc = with_list(json!({ "default": cleaned }));
        let closes = json!({ "p:1": closes });
        doc.extra.insert(tab_lists::CLOSES.into(), closes);
        doc
    };
    let baseline = lists(&["sent"], &["old", "restored"]);
    let mut live = lists(&["mine"], &["old", "cleaned"]);
    let saved = lists(&["sent", "theirs"], &["old", "restored", "theirs"]);
    tab_lists::carry_deferred(&baseline, &mut live, &saved).unwrap();
    let expected = lists(&["theirs", "mine"], &["old", "theirs", "cleaned"]);
    assert_eq!(live, expected);
}

#[test]
fn opening_and_closing_a_tab_never_waits_for_a_running_sync() {
    let m = mac("not-waiting");
    let window = open_win(&m.store, &default_profile(), None);
    let before = m.store.read(BrowserState::tab_diff_snapshot);
    let tab = NewTab {
        url: Some(PAGE.into()),
        ..NewTab::default()
    };
    let tab = m
        .store
        .dispatch(Action::NewTab { window, tab })
        .unwrap()
        .tab;
    let opened = m.store.read(BrowserState::tab_diff_snapshot);
    let close = Action::CloseTabs {
        tabs: vec![tab.unwrap()],
        last_closes_window: false,
    };
    m.store.dispatch(close).unwrap();
    let closed = m.store.read(BrowserState::tab_diff_snapshot);
    assert_eq!(closed.closed.tabs.len(), 1, "a close by hand is listed");
    let engine = m.engine.clone();
    let (done, finished) = std::sync::mpsc::channel();
    let running_sync = m.engine.doc.lock();
    let watcher = std::thread::spawn(move || {
        for (prev, next) in [(&before, &opened), (&opened, &closed)] {
            engine.record_open_tab_closes(&closed_open_tabs(prev, next, false));
            engine.note_cleaned_tabs(prev, next);
        }
        done.send(()).unwrap();
    });
    let in_time = finished.recv_timeout(Duration::from_secs(5)).is_ok();
    drop(running_sync);
    watcher.join().unwrap();
    assert!(in_time, "the store watcher waited for the sync document");
}

#[test]
fn switching_sync_off_before_the_old_file_has_moved_keeps_the_list() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/store/fixtures/with-device"
    );
    let dir = tmp();
    for file in std::fs::read_dir(fixtures).unwrap().map(Result::unwrap) {
        std::fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
    }
    let old = dir.path().join(migrate::LEGACY_DOC);
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&old).unwrap()).unwrap();
    let list = json!({ "default": ["cleaned"] });
    doc[LIST] = list.clone();
    std::fs::write(&old, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(migrate::deferred(&RealFs, dir.path()), "waiting to move");
    let keys = Arc::new(FileKeyStore::new(dir.path()));
    let stop = [SyncChoice::Stop];
    let browser = fresh_store("stopping");
    let fs = Arc::new(RealFs);
    assert!(write_choices_on(
        &browser,
        keys,
        fs,
        dir.path(),
        &stop,
        false
    ));
    let saved = stored_doc(dir.path());
    assert_eq!(saved["enabled"], json!(false));
    assert_eq!(saved[LIST], list);
}
