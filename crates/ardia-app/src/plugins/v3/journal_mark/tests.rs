use std::sync::mpsc;

use ardia_state::Action;
use ardia_state::windows::WindowKind;
use serde_json::json;

use super::*;
use crate::plugins::v3::event_journal::{EventJournal, JOURNAL_FILE, MAX_JOURNAL_EVENTS};
use crate::plugins::v3::host::storage::STORAGE_FOLDER;
use crate::plugins::v3::test_support::{open_tab, open_window, profile_store};

const OWN: &str = "p1";
const OTHER: &str = "p2";
const GIVE_UP: Duration = Duration::from_secs(20);

type Change = fn(&Session);
type Limit = fn(&Path) -> ardia_fs::durable::Refusal;

struct Session {
    store: BrowserStore,
    mark: Arc<JournalMark>,
    journal: Arc<EventJournal>,
    _watches: (Subscription, Subscription),
}

fn address(profile: &str) -> String {
    format!("https://{profile}.example")
}

fn folder(data: &Path) -> PathBuf {
    data.join(GRANTS_FOLDER)
}

fn journal_file(data: &Path) -> PathBuf {
    folder(data).join(JOURNAL_FILE)
}

fn on_disk(data: &Path, profile: &str) -> bool {
    std::fs::read_to_string(journal_file(data))
        .unwrap_or_default()
        .contains(&address(profile))
}

fn marks(data: &Path) -> Vec<Mark> {
    std::fs::read_dir(folder(data))
        .expect("folder")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_mark(path))
        .map(|path| serde_json::from_slice(&std::fs::read(path).expect("a mark")).expect("json"))
        .collect()
}

fn owes_emptying(data: &Path) -> bool {
    marks(data).iter().any(|mark| mark.empty_journal)
}

fn next_journal(data: &Path, state: Option<&BrowserState>) -> EventJournal {
    let journal = EventJournal::open_at_launch(data, true, None, state);
    journal.flush();
    journal
}

fn shows(journal: &EventJournal, profile: &str) -> bool {
    journal
        .since(0, 2_000, None)
        .to_string()
        .contains(&address(profile))
}

impl Session {
    fn new(launch: &str, data: &Path) -> Session {
        let store = profile_store(launch, &ProfileId::new(OWN));
        store
            .dispatch(Action::CreateProfileAs {
                id: ProfileId::new(OTHER),
                name: "Other".into(),
                color: None,
                icon: None,
            })
            .expect("a second profile");
        let (mark, marking) = JournalMark::watch(&store, data);
        let journal = Arc::new(EventJournal::open_marked(
            data,
            true,
            Some(Arc::clone(&mark)),
        ));
        journal.prime(&store.snapshot());
        let seen = Arc::clone(&journal);
        let data_dir = data.to_path_buf();
        let observing = store.subscribe(Interest::Topics(Topics::ALL), move |update| {
            let deleted =
                seen.observe_update(&update.state, &update.changes.history_deleted_profiles);
            for profile in deleted {
                seen.enqueue_wipe_profile(data_dir.clone(), profile);
            }
            seen.settle_mark(&data_dir, &update.state);
        });
        for profile in [OWN, OTHER] {
            let window = open_window(&store, WindowKind::Main, Some(ProfileId::new(profile)));
            open_tab(&store, window, &address(profile));
        }
        journal.flush();
        assert!(on_disk(data, OWN) && on_disk(data, OTHER));
        Session {
            store,
            mark,
            journal,
            _watches: (marking, observing),
        }
    }

    fn clear(&self, profile: &str) {
        self.store
            .dispatch(Action::ClearHistory {
                profile: ProfileId::new(profile),
                since: None,
                until: i64::MAX,
            })
            .expect("history clears");
    }

    fn delete(&self, profile: &str) {
        self.store
            .dispatch(Action::DeleteProfile {
                profile: ProfileId::new(profile),
            })
            .expect("the profile goes");
    }

    fn settle(&self) {
        self.journal.flush();
        assert!(self.mark.saved_within(GIVE_UP));
    }
}

#[test]
fn a_clear_with_running_plugins_removes_what_was_cleared_and_takes_its_mark_back() {
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-usual", data.path());
    session.clear(OWN);
    session.settle();
    assert!(!on_disk(data.path(), OWN) && on_disk(data.path(), OTHER));
    assert_eq!(session.mark.owed(), None);
    assert!(!owes_emptying(data.path()));
    let state = session.store.snapshot();
    drop(session);
    let next = next_journal(data.path(), Some(&state));
    assert!(shows(&next, OTHER), "a later launch empties nothing");
    assert!(marks(data.path()).is_empty());
}

#[test]
fn the_mark_stays_until_the_journal_is_on_disk() {
    let refusals: [(&str, Limit); 2] = [
        ("mark-write", ardia_fs::durable::refuse_writes_to),
        (
            "mark-sync",
            ardia_fs::durable::refuse_folder_sync_after_writing,
        ),
    ];
    for (launch, refuse) in refusals {
        let data = tempfile::tempdir().expect("data");
        let session = Session::new(launch, data.path());
        let refused = refuse(&journal_file(data.path()));
        session.clear(OWN);
        session.settle();
        assert!(session.mark.owed().is_some(), "{launch}");
        assert!(owes_emptying(data.path()), "{launch}");
        drop(refused);
        let window = open_window(
            &session.store,
            WindowKind::Main,
            Some(ProfileId::new(OTHER)),
        );
        open_tab(&session.store, window, "https://later.example");
        session.settle();
        assert_eq!(session.mark.owed(), None, "{launch}");
        assert!(!owes_emptying(data.path()), "{launch}");
        assert!(!on_disk(data.path(), OWN), "{launch}");
        assert!(on_disk(data.path(), OTHER), "{launch}");
    }
}

#[test]
fn a_crash_at_any_step_of_a_clear_leaves_nothing_after_the_next_launch() {
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-steps", data.path());
    let before = std::fs::read(journal_file(data.path())).expect("a journal");
    let refused = ardia_fs::durable::refuse_writes_to(&journal_file(data.path()));
    session.clear(OWN);
    session.settle();
    drop(refused);
    let marked = std::fs::read(session.mark.file()).expect("a mark");
    let state = session.store.snapshot();
    let cleaned = String::from_utf8(before.clone())
        .expect("text")
        .lines()
        .filter(|line| !line.contains(&address(OWN)))
        .fold(String::new(), |text, line| text + line + "\n");
    let own_mark = session.mark.file().to_path_buf();
    drop(session);
    let steps: [(&str, &[u8]); 3] = [
        ("marked, old journal", &before),
        ("marked, journal gone", b""),
        ("marked, clean journal", cleaned.as_bytes()),
    ];
    for (step, journal) in steps {
        std::fs::write(journal_file(data.path()), journal).expect("a journal");
        std::fs::write(&own_mark, &marked).expect("a mark");
        for again in 0..2 {
            let next = next_journal(data.path(), Some(&state));
            assert!(!shows(&next, OWN), "{step} {again}");
            drop(next);
            assert!(!on_disk(data.path(), OWN), "{step} {again}");
        }
        assert!(marks(data.path()).is_empty(), "{step}");
    }
}

#[test]
fn a_crash_while_emptying_empties_again() {
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-again", data.path());
    let refused = ardia_fs::durable::refuse_writes_to(&journal_file(data.path()));
    session.clear(OWN);
    session.settle();
    let state = session.store.snapshot();
    drop(session);
    drop(next_journal(data.path(), Some(&state)));
    assert!(
        owes_emptying(data.path()),
        "the emptied journal wasn't saved"
    );
    drop(refused);
    drop(next_journal(data.path(), Some(&state)));
    assert!(marks(data.path()).is_empty());
}

#[test]
fn an_address_older_than_the_events_that_load_leaves_the_file_too() {
    let data = tempfile::tempdir().expect("data");
    std::fs::create_dir_all(folder(data.path())).expect("folder");
    let event = |seq: usize, url: &str| {
        json!({"seq": seq, "atMs": seq, "type": "navigation", "payload": {"url": url, "profileId": OWN}})
            .to_string()
            + "\n"
    };
    let lines: String = std::iter::once(event(1, &address(OWN)))
        .chain((2..MAX_JOURNAL_EVENTS + 50).map(|seq| event(seq, "https://newer.example")))
        .collect();
    std::fs::write(journal_file(data.path()), lines).expect("a long journal");
    let mark = Mark {
        empty_journal: true,
        ..Mark::default()
    };
    let file = folder(data.path()).join("journal-mark-earlier.json");
    std::fs::write(file, serde_json::to_vec(&mark).expect("json")).expect("a mark");
    let store = profile_store("mark-oldest", &ProfileId::new(OWN));
    next_journal(data.path(), Some(&store.snapshot()));
    let text = std::fs::read_to_string(journal_file(data.path())).expect("a journal");
    assert!(!text.contains("https://"));
    assert!(marks(data.path()).is_empty());
}

#[test]
fn a_deletion_without_running_plugins_empties_their_journal_at_the_next_launch() {
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-alone", data.path());
    let Session {
        store,
        mark,
        journal,
        _watches: (_marking, observing),
    } = session;
    drop((observing, journal));
    let stored = |profile: &str| {
        let plugin = data.path().join(STORAGE_FOLDER).join("plugin");
        plugin.join("profiles").join(profile)
    };
    for profile in [OWN, OTHER] {
        std::fs::create_dir_all(stored(profile)).expect("storage");
    }
    store
        .dispatch(Action::DeleteProfile {
            profile: ProfileId::new(OTHER),
        })
        .expect("the profile goes");
    assert!(mark.saved_within(GIVE_UP));
    assert_eq!(
        marks(data.path()),
        [Mark {
            empty_journal: true,
            deleted_profiles: BTreeSet::from([OTHER.to_owned()]),
        }]
    );
    let next = next_journal(data.path(), Some(&store.snapshot()));
    assert!(!shows(&next, OWN) && !shows(&next, OTHER));
    assert!(stored(OWN).exists() && !stored(OTHER).exists());
    assert!(marks(data.path()).is_empty());
}

#[test]
fn a_profile_that_is_still_there_keeps_its_plugin_storage() {
    let data = tempfile::tempdir().expect("data");
    let plugin = data.path().join(STORAGE_FOLDER).join("plugin");
    let stored = plugin.join("profiles").join(OWN);
    std::fs::create_dir_all(&stored).expect("storage");
    std::fs::create_dir_all(folder(data.path())).expect("folder");
    let mark = Mark {
        empty_journal: true,
        deleted_profiles: BTreeSet::from([OWN.to_owned()]),
    };
    let file = folder(data.path()).join("journal-mark-earlier.json");
    std::fs::write(file, serde_json::to_vec(&mark).expect("json")).expect("a mark");
    let store = profile_store("mark-undone", &ProfileId::new(OWN));
    next_journal(data.path(), Some(&store.snapshot()));
    assert!(stored.exists());
    assert!(marks(data.path()).is_empty());
}

#[test]
fn everything_the_journal_purges_is_marked_and_nothing_else() {
    let changes: [(&str, bool, Change); 5] = [
        ("clear", true, |session| session.clear(OWN)),
        ("delete a profile", true, |session| session.delete(OTHER)),
        ("a time range", true, |session| {
            session
                .store
                .dispatch(Action::ClearHistory {
                    profile: ProfileId::new(OWN),
                    since: Some(1),
                    until: i64::MAX,
                })
                .expect("a range clears");
        }),
        ("a new tab", false, |session| {
            let window = open_window(&session.store, WindowKind::Main, Some(ProfileId::new(OWN)));
            open_tab(&session.store, window, "https://new.example");
        }),
        ("a private window", false, |session| {
            let window = open_window(
                &session.store,
                WindowKind::Incognito,
                Some(ProfileId::new(OWN)),
            );
            open_tab(&session.store, window.clone(), "https://private.example");
            let _ = session.store.dispatch(Action::ClearHistory {
                profile: ProfileId::incognito(&window, &ProfileId::new(OWN)),
                since: None,
                until: i64::MAX,
            });
            session
                .store
                .dispatch(Action::CloseWindow { window })
                .expect("the window closes");
        }),
    ];
    for (name, deletes, change) in changes {
        let data = tempfile::tempdir().expect("data");
        let session = Session::new("mark-same", data.path());
        change(&session);
        session.settle();
        assert_eq!(session.mark.file().exists(), deletes, "{name}");
        assert_eq!(session.mark.owed(), None, "{name}");
        let purged = !on_disk(data.path(), OWN) || !on_disk(data.path(), OTHER);
        assert_eq!(purged, deletes, "{name}");
    }
}

#[test]
fn a_deletion_the_journal_did_not_see_is_never_taken_as_done() {
    for primed_first in [false, true] {
        let data = tempfile::tempdir().expect("data");
        let earlier = Session::new("mark-missed", data.path());
        let Session {
            store,
            mark,
            journal,
            _watches: (_marking, observing),
        } = earlier;
        drop((observing, journal));
        let clear = |profile: &str| {
            store
                .dispatch(Action::ClearHistory {
                    profile: ProfileId::new(profile),
                    since: None,
                    until: i64::MAX,
                })
                .expect("history clears");
        };
        let next = Arc::new(EventJournal::open_marked(
            data.path(),
            true,
            Some(Arc::clone(&mark)),
        ));
        if primed_first {
            next.prime(&store.snapshot());
            clear(OWN);
        } else {
            clear(OWN);
            next.prime(&store.snapshot());
        }
        let seen = Arc::clone(&next);
        let data_dir = data.path().to_path_buf();
        let _watching = store.subscribe(Interest::Topics(Topics::ALL), move |update| {
            seen.observe_update(&update.state, &update.changes.history_deleted_profiles);
            seen.settle_mark(&data_dir, &update.state);
        });
        clear(OTHER);
        next.flush();
        assert!(mark.saved_within(GIVE_UP));
        assert_eq!(mark.owed(), None, "{primed_first}");
        for profile in [OWN, OTHER] {
            assert!(!shows(&next, profile), "{primed_first} {profile}");
            assert!(!on_disk(data.path(), profile), "{primed_first} {profile}");
        }
    }
}

#[test]
fn a_deleted_profile_the_journal_did_not_see_loses_its_plugin_storage() {
    let data = tempfile::tempdir().expect("data");
    let plugin = data.path().join(STORAGE_FOLDER).join("plugin");
    let stored = plugin.join("profiles").join(OTHER);
    std::fs::create_dir_all(&stored).expect("storage");
    let Session {
        store,
        mark,
        journal,
        _watches: (_marking, observing),
    } = Session::new("mark-missed-profile", data.path());
    drop((observing, journal));
    store
        .dispatch(Action::DeleteProfile {
            profile: ProfileId::new(OTHER),
        })
        .expect("the profile goes");
    let next = EventJournal::open_marked(data.path(), true, Some(Arc::clone(&mark)));
    next.prime(&store.snapshot());
    next.settle_mark(data.path(), &store.snapshot());
    next.flush();
    assert!(!stored.exists());
    assert_eq!(mark.owed(), None);
}

#[test]
fn a_mark_that_cannot_be_read_empties_the_journal() {
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-broken", data.path());
    let state = session.store.snapshot();
    drop(session);
    let file = folder(data.path()).join("journal-mark-earlier.json");
    std::fs::write(file, "{").expect("a broken mark");
    let next = next_journal(data.path(), Some(&state));
    assert!(!shows(&next, OWN) && !on_disk(data.path(), OTHER));
    assert!(marks(data.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_a_mark() {
    use std::os::unix::fs::PermissionsExt as _;
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-mode", data.path());
    session.clear(OWN);
    session.settle();
    let mode = std::fs::metadata(session.mark.file()).expect("a mark");
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
}

#[test]
fn an_older_write_never_lands_after_a_clear() {
    let data = tempfile::tempdir().expect("data");
    let session = Session::new("mark-order", data.path());
    let refused = ardia_fs::durable::refuse_writes_to(&journal_file(data.path()));
    session.clear(OTHER);
    session.settle();
    drop(refused);
    let (cleared, paused) = mpsc::channel();
    let (ended, end) = mpsc::channel();
    let store = session.store;
    session.journal.pause_before_queueing(move || {
        std::thread::spawn(move || {
            let done = store.dispatch(Action::ClearHistory {
                profile: ProfileId::new(OWN),
                since: None,
                until: i64::MAX,
            });
            let _ = cleared.send(());
            let _ = ended.send(done.is_ok());
        });
        let _ = paused.recv_timeout(Duration::from_millis(300));
    });
    session.journal.record("changed", json!({}));
    assert_eq!(end.recv_timeout(GIVE_UP), Ok(true));
    session.journal.flush();
    assert!(!shows(&session.journal, OWN));
    assert!(!on_disk(data.path(), OWN), "an older write came last");
}

fn clears_with(launch: &str, disk: Limit) -> [bool; 2] {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let (app, _) = crate::coordinator::tests::unstarted_app_with(
        launch,
        crate::coordinator::CoordinatorConfig {
            data_dir: Some(data.path().to_path_buf()),
            scratch: true,
            background: true,
            ..Default::default()
        },
    );
    let mark = app.mark_deletions_for_plugins(data.path());
    let limited = disk(mark.file());
    app.store()
        .dispatch(Action::ClearHistory {
            profile: ProfileId::new(ardia_state::ids::DEFAULT_PROFILE_ID),
            since: None,
            until: i64::MAX,
        })
        .expect("history clears");
    let marked =
        |wait| futures::executor::block_on(app.deletion_marked_within(wait)).expect("an answer");
    let first = marked(Duration::from_secs(1));
    drop(limited);
    let later = marked(GIVE_UP);
    assert!(owes_emptying(data.path()), "{launch}");
    [first, later]
}

#[test]
fn a_clear_is_called_done_only_once_its_mark_is_saved_as_well_as_the_disk_can() {
    use ardia_fs::durable;
    assert_eq!(
        clears_with("mark-refused", durable::refuse_writes_to),
        [false, true]
    );
    assert_eq!(
        clears_with("mark-unsynced", durable::refuse_folder_sync_after_writing),
        [false, true]
    );
    assert_eq!(
        clears_with(
            "mark-no-folder-sync",
            durable::leave_folder_sync_unsupported_for
        ),
        [true, true]
    );
}
