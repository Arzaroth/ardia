use super::crash_tests::{
    NOW, Opened, RECOVERY, backup, edited, launch, launch_locked, saved_session, with_window,
};
use super::*;
use crate::ids::ProfileId;
use crate::persistence::lock_tests::{locks, without_waiting};
use crate::persistence::session::{SESSION, SessionSource};
use crate::persistence::test_support::{Folder, Refused, Trace, read_folder, record, show};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;

const LAUNCHES: usize = 3;
const BACKUP: &str = "session-backup-1.json";
const RECOVERY_ASIDE: &str = "session-recovery-unreadable-";

#[derive(Clone, Copy, Debug)]
enum Lock {
    None,
    AtLaunch,
    AtLaunchWithRecovery,
    TheWholeRun,
}

type Tabs = BTreeSet<String>;
type Shape = Vec<(String, Vec<u8>)>;

fn address(tab: &str) -> String {
    format!("https://{tab}.example/")
}

struct Run {
    opened: Opened,
    guard: PinGuard,
}

impl Run {
    fn new(opened: Opened) -> Self {
        let guard = PinGuard::new(Arc::clone(&opened.state));
        Run { opened, guard }
    }

    fn add_and_save(&mut self, root: &Path, tab: &str) -> (bool, Trace) {
        let next = with_window(&self.opened.state, &address(tab), tab).0;
        self.opened.state = Arc::new(next);
        let dirty = Dirty {
            session: true,
            ..Dirty::default()
        };
        let data = self.opened.files.dir().clone();
        let (saved, trace) = record(root, Refused::Nothing, || {
            save_dirty(
                &data,
                &mut self.opened.files,
                &mut self.guard,
                None,
                &self.opened.state,
                dirty,
                NOW,
            )
        });
        (!saved.failed.any(), trace)
    }
}

fn published(folder: &Folder) -> Folder {
    let files = folder.iter().filter(|(name, _)| !name.starts_with('.'));
    files
        .map(|(name, text)| (name.clone(), text.clone()))
        .collect()
}

fn missing(folder: &Folder, tabs: &Tabs) -> Vec<String> {
    let whole: Vec<String> = folder
        .values()
        .filter_map(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .map(|doc| doc.to_string())
        .collect();
    tabs.iter()
        .filter(|tab| !whole.iter().any(|doc| doc.contains(&address(tab))))
        .cloned()
        .collect()
}

fn shape(folder: &Folder) -> Shape {
    let mut files: Vec<_> = folder
        .iter()
        .map(|(name, text)| {
            let kind = name
                .split_once("-unreadable-")
                .map_or(name.as_str(), |(kind, _)| kind);
            (kind.to_owned(), text.clone())
        })
        .collect();
    files.sort();
    files
}

struct Walk {
    root: tempfile::TempDir,
    shown: Folder,
    seen: HashSet<(usize, Shape, Tabs)>,
    launches: usize,
}

impl Walk {
    fn go(&mut self, launch_number: usize, folder: &Folder, saved: &Tabs, path: &str) {
        let lost = missing(folder, saved);
        assert!(lost.is_empty(), "{path}: {lost:?} are in no whole file");
        if launch_number > LAUNCHES
            || !self
                .seen
                .insert((launch_number, shape(folder), saved.clone()))
        {
            return;
        }
        for lock in [
            Lock::None,
            Lock::AtLaunch,
            Lock::AtLaunchWithRecovery,
            Lock::TheWholeRun,
        ] {
            let both = matches!(lock, Lock::AtLaunchWithRecovery);
            if both && !folder.contains_key(RECOVERY) {
                continue;
            }
            self.launches += 1;
            let path = format!("{path} > {lock:?}");
            show(self.root.path(), &mut self.shown, folder);
            let root = self.root.path().to_owned();
            let mut run = Run::new(match lock {
                Lock::None => launch(&root),
                Lock::AtLaunch | Lock::TheWholeRun => launch_locked(&root, &[SESSION]),
                Lock::AtLaunchWithRecovery => launch_locked(&root, &[SESSION, RECOVERY]),
            });
            let newest = run.opened.source == SessionSource::Primary;
            assert_eq!(newest, matches!(lock, Lock::None), "{path}");
            if matches!(lock, Lock::TheWholeRun) {
                let release = (locks()[0].0)(&root.join(SESSION));
                let next = with_window(&run.opened.state, &address("unsaved"), "unsaved").0;
                assert!(
                    run.opened.files.save(&next.session_json(), NOW).is_err(),
                    "{path}"
                );
                release();
                assert_eq!(
                    &read_folder(&root),
                    folder,
                    "{path}: a failed save changed a file"
                );
                continue;
            }
            let mut saved = saved.clone();
            let saves = if launch_number < LAUNCHES { 2 } else { 1 };
            for save in 1..=saves {
                let tab = format!("launch-{launch_number}-save-{save}");
                let (ok, trace) = run.add_and_save(&root, &tab);
                assert!(ok, "{path}: save {save} failed");
                self.shown = read_folder(&root);
                let done = self.shown.clone();
                let untouched = trace
                    .iter()
                    .all(|(_, at)| at.get(SESSION) == folder.get(SESSION));
                assert_eq!(untouched, !newest, "{path}: save {save}");
                for (step, (_, died)) in trace.iter().enumerate() {
                    let path = format!("{path}, died at step {step} of save {save}");
                    self.go(launch_number + 1, &published(died), &saved, &path);
                }
                saved.insert(tab);
                let path = format!("{path}, saved {save}");
                self.go(launch_number + 1, &done, &saved, &path);
                show(&root, &mut self.shown, &done);
            }
        }
    }
}

fn walk(files: &[(&str, &str)], tabs: &[&str]) {
    if locks().is_empty() {
        return;
    }
    let folder: Folder = files
        .iter()
        .map(|(name, text)| ((*name).to_owned(), text.as_bytes().to_vec()))
        .collect();
    let tabs = tabs.iter().map(|tab| (*tab).to_owned()).collect();
    let mut walk = Walk {
        root: tempfile::tempdir().unwrap(),
        shown: Folder::new(),
        seen: Default::default(),
        launches: 0,
    };
    walk.go(1, &folder, &tabs, "start");
    println!("{} launches walked", walk.launches);
}

#[test]
fn no_sequence_of_locked_launches_loses_a_whole_session() {
    walk(&[(SESSION, &saved_session("old"))], &["old"]);
}

#[test]
fn no_sequence_of_locked_launches_loses_a_session_beside_its_backup() {
    let older = backup(0, &saved_session("older"));
    walk(
        &[(SESSION, &saved_session("old")), (BACKUP, &older)],
        &["old"],
    );
}

#[test]
fn no_sequence_of_locked_launches_loses_a_partly_readable_recovery_file() {
    let partial = edited(&saved_session("recovered"), |doc| {
        doc["tabs"].as_array_mut().unwrap().push(json!({"id": 5}));
    });
    walk(
        &[(SESSION, &saved_session("old")), (RECOVERY, &partial)],
        &["old", "recovered"],
    );
}

#[test]
fn the_launch_after_a_locked_one_opens_the_newer_tabs_and_keeps_the_others() {
    if locks().is_empty() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let files = [
        (SESSION, saved_session("newest")),
        (BACKUP, backup(0, &saved_session("older"))),
    ];
    let folder = files.map(|(name, text)| (name.to_owned(), text.into_bytes()));
    show(root, &mut Folder::new(), &folder.into());
    let shows = |opened: &Opened, tab: &str| opened.json.contains(&address(tab));

    let mut first = Run::new(launch_locked(root, &[SESSION]));
    assert!(shows(&first.opened, "older") && !shows(&first.opened, "newest"));
    assert!(first.add_and_save(root, "first").0);

    let mut second = Run::new(launch_locked(root, &[SESSION]));
    assert!(shows(&second.opened, "older") && shows(&second.opened, "first"));
    assert!(second.add_and_save(root, "second").0);

    let mut third = Run::new(launch(root));
    assert!(shows(&third.opened, "newest"));
    assert!(!shows(&third.opened, "older") && !shows(&third.opened, "second"));
    assert!(third.add_and_save(root, "third").0);

    let data = without_waiting(root);
    assert!(!data.exists(RECOVERY));
    let aside = data.list(RECOVERY_ASIDE);
    assert_eq!(aside.len(), 1);
    let kept = std::fs::read_to_string(root.join(&aside[0])).unwrap();
    for tab in ["older", "first", "second"] {
        assert!(kept.contains(&address(tab)), "{tab}");
    }
}

#[test]
fn only_a_deletion_is_taken_from_the_recovery_file_and_only_for_an_older_profile() {
    let wait = Duration::from_secs(20);
    for made in ["before the file", "after the file", "nobody knows when"] {
        let made_after_the_file = made == "after the file";
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(SESSION), saved_session("newest")).unwrap();
        let (store, _) = BrowserStore::open(DataDir::new(root), Default::default()).unwrap();
        for id in ["work", "later"] {
            store
                .dispatch(Action::CreateProfileAs {
                    id: ProfileId::new(id),
                    name: "Work".into(),
                    color: None,
                    icon: None,
                })
                .unwrap();
        }
        assert!(store.flush(wait));
        drop(store);
        if made == "nobody knows when" {
            let saved = std::fs::read_to_string(root.join(SESSION)).unwrap();
            let without = edited(&saved, |doc| {
                let work = doc["profiles"]["work"].as_object_mut().unwrap();
                work.shift_remove("createdAt").unwrap();
            });
            std::fs::write(root.join(SESSION), without).unwrap();
        }
        let beside = edited(&saved_session("beside"), |doc| {
            doc["profileDataToDelete"] =
                json!([{"profile": "work", "data": "work", "name": "Work", "wholeFolder": true}]);
        });
        std::fs::write(root.join(RECOVERY), beside).unwrap();
        let hour = Duration::from_secs(3600);
        let written = if made_after_the_file {
            std::time::SystemTime::now() - hour
        } else {
            std::time::SystemTime::now() + hour
        };
        let file = std::fs::File::options()
            .write(true)
            .open(root.join(RECOVERY));
        file.unwrap().set_modified(written).unwrap();

        let (store, _) = BrowserStore::open(DataDir::new(root), Default::default()).unwrap();
        let state = store.snapshot();
        let work = ProfileId::new("work");
        assert_eq!(state.profiles.contains_key(&work), made_after_the_file);
        assert!(state.profiles.contains_key(&ProfileId::new("later")));
        let json = state.session_json();
        assert!(json.contains(&address("newest")) && !json.contains(&address("beside")));
        let retired = state.sync_retired().contains(&"work".to_owned());
        assert_eq!(retired, !made_after_the_file);
        let notes = usize::from(!made_after_the_file);
        assert_eq!(state.persisted.data_to_delete.len(), notes);
        assert!(store.flush(wait));
        let on_disk = std::fs::read_to_string(root.join(SESSION)).unwrap();
        let on_disk: Value = serde_json::from_str(&on_disk).unwrap();
        let listed = on_disk["profiles"].get("work").is_some();
        assert_eq!(listed, made_after_the_file);
        assert_eq!(root.join(RECOVERY).exists(), made_after_the_file);
    }
}

#[test]
fn nothing_changes_when_a_profile_was_made() {
    let wait = Duration::from_secs(20);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let open = || {
        BrowserStore::open(DataDir::new(root), Default::default())
            .unwrap()
            .0
    };
    let [work, side] = ["work", "side"].map(ProfileId::new);
    let store = open();
    for id in [&work, &side] {
        store
            .dispatch(Action::CreateProfileAs {
                id: id.clone(),
                name: id.to_string(),
                color: None,
                icon: None,
            })
            .unwrap();
    }
    let made = |store: &BrowserStore| store.snapshot().profiles[&work].created_at;
    let first = made(&store);
    assert!(first > 0);
    std::thread::sleep(Duration::from_millis(5));
    let color = store.snapshot().profiles[&work].color.clone();
    for action in [
        Action::UpdateProfile {
            profile: work.clone(),
            patch: crate::actions::ProfilePatch {
                name: Some("Renamed".into()),
                color: Some(ardia_theme::ProfileColor::Green),
                icon: Some(Some("symbol:star.fill".into())),
                theme: Some(None),
                pinned_collapsed: Some(true),
                share_top_apps: Some(true),
                sync_tabs: Some(true),
                password_manager: Some(None),
            },
        },
        Action::ShareProfileData {
            profile: work.clone(),
            with: side.clone(),
        },
        Action::CreateContainer {
            profile: work.clone(),
            name: "Bank".into(),
            color,
            icon: None,
        },
        Action::ReorderProfiles {
            order: vec![side, work.clone()],
        },
    ] {
        store.dispatch(action).unwrap();
        assert_eq!(made(&store), first);
    }
    assert!(store.flush(wait));
    drop(store);
    assert_eq!(made(&open()), first, "after a start");
    let session = std::fs::read_to_string(root.join(SESSION)).unwrap();
    let backup = format!("{{\"backupAt\":{},\"session\":{session}}}", now_ms());
    std::fs::write(root.join("session-backup-99.json"), backup).unwrap();
    std::fs::write(root.join(SESSION), "{ cut").unwrap();
    assert_eq!(made(&open()), first, "from a backup");
}
