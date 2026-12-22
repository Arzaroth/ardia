use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore};
use serde_json::json;

use super::super::JournalEvent;
use super::*;
use crate::plugins::v3::host::storage::STORAGE_FOLDER;
use crate::plugins::v3::launch_gap::LaunchGap;
use crate::plugins::v3::test_support::{open_tab, open_window, profile_store};

struct Browser {
    data: tempfile::TempDir,
    store: BrowserStore,
}

const OWN: &str = "p1";
const OTHER: &str = "p2";

impl Browser {
    fn new(launch: &str) -> Browser {
        let store = profile_store(launch, &ProfileId::new(OWN));
        store
            .dispatch(Action::CreateProfileAs {
                id: ProfileId::new(OTHER),
                name: "Other".into(),
                color: None,
                icon: None,
            })
            .expect("a second profile");
        let browser = Browser {
            data: tempfile::tempdir().expect("data"),
            store,
        };
        let journal = browser.journal();
        journal.prime(&browser.store.snapshot());
        for profile in [OWN, OTHER] {
            let window = open_window(
                &browser.store,
                WindowKind::Main,
                Some(ProfileId::new(profile)),
            );
            open_tab(&browser.store, window, &address(profile));
            journal.observe(&browser.store.snapshot());
        }
        journal.flush();
        browser
    }

    fn journal(&self) -> EventJournal {
        EventJournal::open(self.data.path(), true)
    }

    fn next_launch(&self) -> EventJournal {
        let (journal, owed) = (self.journal(), Owed::read(self.data.path(), None));
        journal.hide_addresses(&owed);
        journal.settle(owed, self.data.path(), &self.store.snapshot(), None);
        journal.flush();
        journal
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

    fn quit_before_the_plugins_arrive(&self, change: impl FnOnce(&Browser)) {
        let gap = LaunchGap::open(&self.store, self.data.path());
        change(self);
        assert!(on_disk_within(gap.purge_path(), Duration::from_secs(20)));
    }

    fn purge_paths(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.data.path().join(GRANTS_FOLDER))
            .expect("folder")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_purge(path))
            .collect()
    }

    fn purge_files(&self) -> usize {
        self.purge_paths().len()
    }

    fn journal_file(&self) -> PathBuf {
        self.data
            .path()
            .join(GRANTS_FOLDER)
            .join(super::super::JOURNAL_FILE)
    }

    fn on_disk(&self, profile: &str) -> bool {
        std::fs::read_to_string(self.journal_file())
            .unwrap_or_default()
            .contains(&address(profile))
    }
}

fn address(profile: &str) -> String {
    format!("https://{profile}.example")
}

fn shows(journal: &EventJournal, profile: &str) -> bool {
    journal
        .since(0, 200, None)
        .to_string()
        .contains(&address(profile))
}

fn visit(journal: &EventJournal, profile: &str) {
    journal.record(
        "navigation",
        json!({"url": address(profile), "profileId": profile, "engineProfile": profile}),
    );
    journal.flush();
}

#[test]
fn history_cleared_before_the_plugins_arrive_empties_their_journal_after_a_quit() {
    let browser = Browser::new("purge-clear");
    assert!(browser.on_disk(OWN) && browser.on_disk(OTHER));
    let visits = |profile: &str| {
        let state = browser.store.snapshot();
        state
            .history
            .get(profile)
            .map_or(0, |history| history.len())
    };
    browser
        .store
        .dispatch(Action::RecordVisit {
            profile: ProfileId::new(OTHER),
            url: address(OTHER),
            title: "Other".into(),
            favicon: None,
        })
        .expect("a visit");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let next = browser.next_launch();
    for profile in [OWN, OTHER] {
        assert!(!shows(&next, profile) && !browser.on_disk(profile));
    }
    assert!(next.since(0, 200, None).to_string().contains("changed"));
    assert_eq!(visits(OTHER), 1, "the person's own history stays");
    assert_eq!(browser.purge_files(), 0);
    visit(&next, OWN);
    drop(next);
    assert!(shows(&browser.next_launch(), OWN), "later visits stay");
}

#[test]
fn an_address_older_than_the_events_that_load_leaves_the_file_too() {
    let browser = Browser::new("purge-oldest");
    let event = |seq: u64, url: &str| {
        let event = JournalEvent {
            seq,
            at_ms: seq,
            kind: "navigation".into(),
            payload: json!({"url": url, "profileId": OWN, "engineProfile": OWN}),
        };
        serde_json::to_string(&event).expect("a line") + "\n"
    };
    let count = super::super::MAX_JOURNAL_EVENTS as u64 + 50;
    let lines: String = std::iter::once(event(1, &address(OWN)))
        .chain((2..=count).map(|seq| event(seq, "https://newer.example")))
        .collect();
    std::fs::write(browser.journal_file(), lines).expect("a long journal");
    assert!(!shows(&browser.journal(), OWN) && browser.on_disk(OWN));
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    browser.next_launch();
    assert!(!browser.on_disk(OWN));
    let text = std::fs::read_to_string(browser.journal_file()).expect("a journal");
    assert!(!text.contains("https://"));
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn plugins_that_arrive_in_the_same_session_keep_everything_else() {
    let browser = Browser::new("purge-same-session");
    let gap = LaunchGap::open(&browser.store, browser.data.path());
    browser.clear(OWN);
    assert!(on_disk_within(gap.purge_path(), Duration::from_secs(20)));
    assert_eq!(browser.purge_files(), 1);
    let journal = Arc::new(browser.journal());
    let owed = Owed::read(browser.data.path(), Some(gap.purge_path()));
    journal.hide_addresses(&owed);
    journal.prime(gap.opened_at());
    let seen = Arc::clone(&journal);
    let observe: crate::plugins::v3::launch_gap::Observe = Arc::new(move |update| {
        seen.observe_update(&update.state, &update.history_deleted_profiles);
    });
    let (_watch, own) = gap.hand_over(&observe);
    journal.settle(owed, browser.data.path(), &browser.store.snapshot(), own);
    journal.flush();
    assert!(!shows(&journal, OWN) && !browser.on_disk(OWN));
    assert!(shows(&journal, OTHER) && browser.on_disk(OTHER));
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_crash_before_the_purge_is_removed_empties_the_journal_again() {
    let browser = Browser::new("purge-crash");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let file = browser.purge_paths().remove(0);
    let purge = std::fs::read(&file).expect("a purge");
    let next = browser.next_launch();
    assert_eq!(browser.purge_files(), 0);
    std::fs::write(&file, purge).expect("as if it was never removed");
    visit(&next, OTHER);
    drop(next);
    assert!(browser.on_disk(OTHER));
    assert!(!shows(&browser.next_launch(), OTHER));
    assert!(!browser.on_disk(OTHER));
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_purge_stays_until_the_emptied_journal_is_saved() {
    let browser = Browser::new("purge-refused");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let refused = ardia_fs::durable::refuse_writes_to(&browser.journal_file());
    let next = browser.next_launch();
    assert!(!shows(&next, OWN) && !browser.on_disk(OWN));
    assert_eq!(browser.purge_files(), 1);
    drop((next, refused));
    browser.next_launch();
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_profile_deleted_before_the_plugins_arrive_loses_its_plugin_storage_too() {
    let browser = Browser::new("purge-delete");
    let stored = |profile: &str| {
        browser
            .data
            .path()
            .join(STORAGE_FOLDER)
            .join("plugin/profiles")
            .join(profile)
    };
    for profile in [OWN, OTHER] {
        std::fs::create_dir_all(stored(profile)).expect("storage");
    }
    browser.quit_before_the_plugins_arrive(|browser| browser.delete(OTHER));
    assert!(!shows(&browser.next_launch(), OTHER));
    assert!(stored(OWN).exists() && !stored(OTHER).exists());
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_profile_whose_deletion_was_never_saved_keeps_its_plugin_storage() {
    let browser = Browser::new("purge-undone");
    let stored = browser
        .data
        .path()
        .join(STORAGE_FOLDER)
        .join("plugin/profiles")
        .join(OTHER);
    std::fs::create_dir_all(&stored).expect("storage");
    let purge = Purge {
        empty_journal: true,
        deleted_profiles: BTreeSet::from([OTHER.to_owned()]),
    };
    let file = new_file(browser.data.path());
    std::fs::write(file, serde_json::to_vec(&purge).expect("json")).expect("a purge");
    browser.next_launch();
    assert!(stored.exists());
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_purge_names_deleted_profiles_only_and_only_its_owner_reads_it() {
    let browser = Browser::new("purge-content");
    browser.quit_before_the_plugins_arrive(|browser| {
        browser.clear(OWN);
        browser.delete(OTHER);
    });
    let file = browser.purge_paths().remove(0);
    let text = std::fs::read_to_string(&file).expect("a purge");
    let content: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        content,
        json!({ "emptyJournal": true, "deletedProfiles": [OTHER] })
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&file).expect("a file").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
}

#[test]
fn private_windows_leave_no_purge() {
    let browser = Browser::new("purge-private");
    browser.quit_before_the_plugins_arrive(|browser| {
        let window = open_window(
            &browser.store,
            WindowKind::Incognito,
            Some(ProfileId::new(OWN)),
        );
        open_tab(&browser.store, window.clone(), "https://private.example");
        let private = ProfileId::incognito(&window, &ProfileId::new(OWN));
        let _ = browser.store.dispatch(Action::ClearHistory {
            profile: private,
            since: None,
            until: i64::MAX,
        });
        browser
            .store
            .dispatch(Action::CloseWindow { window })
            .expect("the window closes");
    });
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_purge_that_cannot_be_read_empties_the_journal() {
    let browser = Browser::new("purge-broken");
    std::fs::write(new_file(browser.data.path()), "{").expect("a broken purge");
    let next = browser.next_launch();
    for profile in [OWN, OTHER] {
        assert!(!shows(&next, profile) && !browser.on_disk(profile));
    }
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_forgotten_purge_whose_save_lands_late_empties_nothing() {
    let browser = Browser::new("purge-late");
    let gap = LaunchGap::open(&browser.store, browser.data.path());
    let file = gap.purge_path().to_path_buf();
    let refused = ardia_fs::durable::refuse_writes_to(&file);
    browser.clear(OWN);
    drop(gap);
    forget(std::slice::from_ref(&file));
    drop(refused);
    assert!(on_disk_within(&file, Duration::from_secs(20)));
    assert_eq!(browser.purge_files(), 1);
    assert!(shows(&browser.next_launch(), OTHER));
    assert_eq!(browser.purge_files(), 0);
}

#[cfg(unix)]
fn with_folder_mode(browser: &Browser, mode: u32, run: impl FnOnce()) {
    use std::os::unix::fs::PermissionsExt as _;
    let folder = browser.data.path().join(GRANTS_FOLDER);
    let set = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode))
            .expect("folder permissions");
    };
    set(mode);
    run();
    set(0o700);
}

#[cfg(unix)]
#[test]
fn a_finished_purge_that_cannot_be_deleted_empties_nothing() {
    let browser = Browser::new("purge-undeletable");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let file = browser.purge_paths().remove(0);
    with_folder_mode(&browser, 0o500, || forget(std::slice::from_ref(&file)));
    assert!(on_disk_within(&file, Duration::from_secs(20)));
    assert!(shows(&browser.next_launch(), OTHER));
    assert_eq!(browser.purge_files(), 0);
}

#[cfg(unix)]
#[test]
fn a_plugin_folder_that_cannot_be_listed_empties_the_journal() {
    let browser = Browser::new("purge-unlisted");
    with_folder_mode(&browser, 0o300, || {
        if std::fs::read_dir(browser.data.path().join(GRANTS_FOLDER)).is_ok() {
            return;
        }
        let next = browser.next_launch();
        for profile in [OWN, OTHER] {
            assert!(!shows(&next, profile) && !browser.on_disk(profile));
        }
    });
}
