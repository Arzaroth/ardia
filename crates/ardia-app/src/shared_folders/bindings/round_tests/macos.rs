use crate::shared_folders::{
    DOC, SharedFolders, create,
    round_tests::{mac, shared_group},
};
use ardia_state::{ProfileId, shared_folders as sf};
use std::path::Path;
use std::sync::Weak;
use std::time::{Duration, Instant};

#[test]
fn an_unbind_saved_during_a_rounds_save_stays_unbound_after_a_restart() {
    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let (store, window) = mac("w");
    let group = shared_group(&store, &window, &[]);
    let folders = SharedFolders::new(data.path(), true, store.clone(), Weak::new());
    let made = create(&shared.path().to_string_lossy(), None, "Team Links").unwrap();
    let profile = ProfileId::new("default");
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    assert!(folders.bind(&profile, &key, &made.path, Some(made.identity)));
    let (reached, at_snapshot) = std::sync::mpsc::channel();
    let (resume, resumed) = std::sync::mpsc::channel::<()>();
    *folders.after_save_snapshot.lock() = Some(Box::new(move || {
        let _ = reached.send(());
        resumed.recv_timeout(Duration::from_secs(5)).unwrap();
    }));
    let rounding = folders.clone();
    let round = std::thread::spawn(move || rounding.save());
    at_snapshot.recv_timeout(Duration::from_secs(5)).unwrap();
    let unbinding = folders.clone();
    let (unbind_profile, unbind_key) = (profile.clone(), key.clone());
    let unbind = std::thread::spawn(move || unbinding.unbind(&unbind_profile, &unbind_key));
    while folders.bound(&profile, &key).is_some() {
        assert!(!round.is_finished() && !unbind.is_finished());
        std::thread::yield_now();
    }
    resume.send(()).unwrap();
    assert!(round.join().unwrap());
    assert!(unbind.join().unwrap());
    drop(folders);
    let restarted = SharedFolders::new(data.path(), true, store, Weak::new());
    assert!(
        restarted.bound(&profile, &key).is_none(),
        "the round's older snapshot brought the unbound folder back"
    );
}

#[test]
fn once_the_drain_stops_shared_folders_a_bind_is_refused_and_writes_nothing() {
    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let (store, window) = mac("w");
    let group = shared_group(&store, &window, &[]);
    let folders = SharedFolders::new(data.path(), true, store.clone(), Weak::new());
    let made = create(&shared.path().to_string_lossy(), None, "Team Links").unwrap();
    let profile = ProfileId::new("default");
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    assert!(
        folders
            .stop_by(Instant::now() + Duration::from_secs(2))
            .succeeded
    );
    assert!(!folders.bind(&profile, &key, &made.path, Some(made.identity)));
    assert!(!folders.unbind(&profile, &key));
    assert!(
        !data.path().join(DOC).exists(),
        "a bind after the drain reached the profile"
    );
}

#[test]
fn a_stop_whose_save_fails_reports_the_failure_and_so_does_the_drain() {
    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let (store, window) = mac("w");
    let group = shared_group(&store, &window, &[]);
    let folders = SharedFolders::new(data.path(), true, store.clone(), Weak::new());
    let made = create(&shared.path().to_string_lossy(), None, "Team Links").unwrap();
    let profile = ProfileId::new("default");
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    assert!(folders.bind(&profile, &key, &made.path, Some(made.identity)));
    std::fs::remove_file(data.path().join(DOC)).unwrap();
    std::fs::create_dir_all(data.path().join(DOC).join("in-the-way")).unwrap();
    assert!(
        !folders.unbind(&profile, &key),
        "Stop Syncing Folder reported a save that failed"
    );
    let stopped = folders.stop_by(Instant::now() + Duration::from_secs(2));
    assert!(stopped.finished && !stopped.succeeded);
}

#[test]
fn a_file_another_mac_writes_schedules_a_round_without_polling() {
    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let (store, window) = mac("w");
    let group = shared_group(&store, &window, &[]);
    let folders = SharedFolders::new(data.path(), true, store.clone(), Weak::new());
    let made = create(&shared.path().to_string_lossy(), None, "Team Links").unwrap();
    let profile = ProfileId::new("default");
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    folders.bind(&profile, &key, &made.path, Some(made.identity));
    folders.watch_current_folders();
    assert!(folders.watcher.watching());
    folders.plan.lock().due.clear();
    let r = (profile.as_str().to_owned(), key.clone());
    crate::folder_watch::write_until_seen(
        |_| {
            std::fs::write(
                Path::new(&made.path).join("New.webloc"),
                sf::webloc_text("https://new.example/", None),
            )
            .unwrap()
        },
        || {
            folders.check_pending_remote();
            folders.plan.lock().due.contains_key(&r)
        },
        "a round scheduled by the folder watcher",
    );
    folders.unbind(&profile, &key);
    folders.watch_current_folders();
    assert!(!folders.watcher.watching());
}

#[test]
fn the_worker_watches_what_is_bound_and_stops_watching_when_it_ends() {
    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let (store, window) = mac("w");
    let group = shared_group(&store, &window, &[]);
    let folders = SharedFolders::new(data.path(), true, store.clone(), Weak::new());
    let made = create(&shared.path().to_string_lossy(), None, "Team Links").unwrap();
    let profile = ProfileId::new("default");
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    folders.start();
    assert!(folders.bind(&profile, &key, &made.path, Some(made.identity)));
    let deadline = Instant::now() + Duration::from_secs(20);
    while !folders.watcher.watching() {
        assert!(Instant::now() < deadline, "the bound folder is watched");
        std::thread::yield_now();
    }
    assert!(
        folders
            .stop_by(Instant::now() + Duration::from_secs(20))
            .finished
    );
    assert!(
        !folders.watcher.watching(),
        "nothing watches after the stop"
    );
    folders.rewatch();
    assert!(!folders.watcher.watching(), "a late change starts no watch");
}

#[test]
fn a_stop_before_the_worker_runs_leaves_nothing_watching() {
    let data = tempfile::tempdir().unwrap();
    let (store, _) = mac("w");
    let folders = SharedFolders::new(data.path(), true, store, Weak::new());
    folders.stop();
    folders.start();
    assert!(
        folders
            .stop_by(Instant::now() + Duration::from_secs(20))
            .finished
    );
    assert!(!folders.watcher.watching());
}

#[test]
fn stale_creation_and_write_flags_only_schedule_rounds_for_changed_entries() {
    const MUST_SCAN_SUB_DIRS: u32 = 1;
    const ITEM_CREATED: u32 = 0x0000_0100;
    const ITEM_MODIFIED: u32 = 0x0000_1000;
    const ITEM_XATTR_MOD: u32 = 0x0000_8000;
    const ITEM_IS_FILE: u32 = 0x0001_0000;
    const ITEM_IS_DIR: u32 = 0x0002_0000;
    const STALE: u32 = ITEM_CREATED | ITEM_MODIFIED | ITEM_XATTR_MOD;

    let data = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let (store, window) = mac("stale");
    let group = shared_group(&store, &window, &[("Docs", "https://docs.example/")]);
    let folders = SharedFolders::new(data.path(), true, store.clone(), Weak::new());
    let made = create(&shared.path().to_string_lossy(), None, "Team Links").unwrap();
    let profile = ProfileId::new("default");
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    assert!(folders.bind(&profile, &key, &made.path, Some(made.identity)));
    folders.round(&profile, &key);
    folders.round(&profile, &key);
    folders.watch_current_folders();
    assert!(folders.watcher.watching());
    folders.watcher.detach_stream();
    let root = std::fs::canonicalize(&made.path).unwrap();
    let docs = root.join("Docs.webloc");
    let r = (profile.as_str().to_owned(), key.clone());
    let scheduled = |path: &Path, flags| {
        folders.plan.lock().due.clear();
        folders
            .watcher
            .deliver_on_its_queue(vec![(path.to_owned(), flags)], || {});
        folders.watcher.flush();
        assert!(folders.plan.lock().due.is_empty());
        folders.check_pending_remote();
        folders.plan.lock().due.contains_key(&r)
    };
    assert!(!scheduled(&docs, STALE | ITEM_IS_FILE));
    assert!(!scheduled(&root, STALE | ITEM_IS_DIR));
    assert!(scheduled(&root, MUST_SCAN_SUB_DIRS));
    let replacement = docs.with_extension("replacement");
    std::fs::copy(&docs, &replacement).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(docs.metadata().unwrap().modified().unwrap())
        .unwrap();
    std::fs::rename(replacement, &docs).unwrap();
    assert!(scheduled(&docs, STALE | ITEM_IS_FILE));
    folders.round(&profile, &key);
    assert!(!scheduled(&docs, STALE | ITEM_IS_FILE));
    std::fs::write(&docs, sf::webloc_text("https://changed.example/", None)).unwrap();
    assert!(scheduled(&docs, ITEM_XATTR_MOD | ITEM_IS_FILE));
}
