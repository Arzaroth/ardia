use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use state::sync_api::{SyncState, s3_location, s3_location_id};

use super::tests::{Bucket, form, serve};
use super::{Problem, S3Settings, secret_account};
use crate::SyncEngine;
use crate::crash_tests::LockableKeys;
use crate::keys::{FileKeyStore, KeyStore};
use crate::rebase_tests::cycles;
use crate::store::{self, Effect, RealFs, Txn};
use crate::tests::{engine_on, fresh_store, tmp};

fn open(dir: &Path, tag: &str, locked: &Arc<AtomicBool>) -> Arc<SyncEngine> {
    let keys = LockableKeys {
        keys: FileKeyStore::new(dir),
        locked: locked.clone(),
        says_nothing: false,
        prompts: Arc::default(),
    };
    engine_on(
        dir,
        fresh_store(tag),
        Arc::new(RealFs),
        Box::new(keys),
        "Laptop",
    )
}

fn sync_to(engine: &SyncEngine, endpoint: &str) -> String {
    let location = engine.choose_s3(&form(endpoint)).unwrap();
    engine.turn_on(&location).unwrap();
    cycles(engine, 2);
    s3_location_id(&location).unwrap().to_owned()
}

fn keys_left(dir: &Path, id: &str) -> bool {
    let secret = FileKeyStore::new(dir).load(&secret_account(id)).is_some();
    let settings = S3Settings::load(dir, id).unwrap().is_some();
    assert_eq!(secret, settings, "the settings and the secret go together");
    secret
}

fn block_settings(dir: &Path, id: &str) -> impl FnOnce() + use<> {
    let path = dir.join(format!("sync-s3-{id}.json"));
    let aside = path.with_extension("aside");
    std::fs::rename(&path, &aside).unwrap();
    std::fs::create_dir(&path).unwrap();
    move || {
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&aside, &path).unwrap();
    }
}

fn emptied(bucket: &Bucket) -> bool {
    bucket.objects.lock().is_empty()
}

#[test]
fn removing_sync_data_empties_the_bucket_and_forgets_its_keys() {
    for delete_data in [false, true] {
        let (bucket, endpoint) = serve();
        let dir = tmp();
        let engine = open(dir.path(), "s3-off", &Arc::default());
        let id = sync_to(&engine, &endpoint);
        assert!(!emptied(&bucket) && keys_left(dir.path(), &id));
        assert_eq!(engine.stop_checked(delete_data), Ok(()));
        assert_eq!(emptied(&bucket), delete_data);
        assert!(!keys_left(dir.path(), &id));
        assert_eq!(engine.published().folder, None);
    }
}

#[test]
fn a_missing_sync_key_leaves_the_bucket_and_connection_intact() {
    let (bucket, endpoint) = serve();
    let dir = tmp();
    let engine = open(dir.path(), "s3-missing-key", &Arc::default());
    let id = sync_to(&engine, &endpoint);
    let device = engine.doc.lock().device_id.clone().unwrap();
    FileKeyStore::new(dir.path()).delete(&device);
    let before = bucket.objects.lock().clone();
    assert!(!before.is_empty());
    let error = engine.stop_checked(true).unwrap_err();
    assert!(engine.enabled() && keys_left(dir.path(), &id));
    assert_eq!(*bucket.objects.lock(), before);
    assert!(
        error.contains("S3 bucket") && error.contains("recovery phrase"),
        "{error}"
    );
}

#[test]
fn a_removal_the_bucket_refuses_keeps_the_keys_and_finishes_at_the_next_launch() {
    let (bucket, endpoint) = serve();
    let (dir, locked) = (tmp(), Arc::default());
    let engine = open(dir.path(), "s3-refused-1", &locked);
    let id = sync_to(&engine, &endpoint);
    bucket.failing_lists.store(true, Ordering::SeqCst);
    assert!(engine.stop_checked(true).unwrap_err().contains("pending"));
    assert!(!engine.enabled() && !emptied(&bucket) && keys_left(dir.path(), &id));
    engine.shutdown();
    bucket.failing_lists.store(false, Ordering::SeqCst);
    let again = open(dir.path(), "s3-refused-2", &locked);
    assert!(!again.enabled() && emptied(&bucket));
    assert!(!keys_left(dir.path(), &id));
}

#[test]
fn a_locked_keyring_pauses_s3_sync_and_its_removal() {
    let (bucket, endpoint) = serve();
    let (dir, locked) = (tmp(), Arc::new(AtomicBool::new(false)));
    let engine = open(dir.path(), "s3-locked-1", &locked);
    let id = sync_to(&engine, &endpoint);
    locked.store(true, Ordering::SeqCst);
    cycles(&engine, 1);
    let status = engine.published().status;
    assert_eq!(status.state, SyncState::Offline);
    assert_eq!(status.error, Some(Problem::NoKeys.to_string()));
    assert!(!status.data_missing);
    assert!(engine.stop_checked(true).unwrap_err().contains("pending"));
    assert!(!emptied(&bucket) && keys_left(dir.path(), &id));
    engine.shutdown();
    locked.store(false, Ordering::SeqCst);
    let again = open(dir.path(), "s3-locked-2", &locked);
    assert!(!again.enabled() && emptied(&bucket));
    assert!(!keys_left(dir.path(), &id));
}

#[test]
fn a_pending_removal_never_deletes_data_that_sync_uses_again() {
    let (bucket, endpoint) = serve();
    let (dir, locked) = (tmp(), Arc::default());
    let engine = open(dir.path(), "s3-again-1", &locked);
    let first = sync_to(&engine, &endpoint);
    let phrase = engine.recovery_words().unwrap().join(" ");
    bucket.refusing_deletes.store(true, Ordering::SeqCst);
    assert!(engine.stop_checked(true).is_err());
    let location = engine.choose_s3(&form(&endpoint)).unwrap();
    engine.enter_phrase(&location, &phrase).unwrap();
    cycles(&engine, 1);
    engine.shutdown();
    bucket.refusing_deletes.store(false, Ordering::SeqCst);
    let again = open(dir.path(), "s3-again-2", &locked);
    assert!(again.enabled() && !emptied(&bucket));
    assert!(!keys_left(dir.path(), &first));
    assert!(keys_left(dir.path(), s3_location_id(&location).unwrap()));
}

#[test]
fn a_listing_with_other_files_in_it_deletes_nothing() {
    let (bucket, endpoint) = serve();
    let dir = tmp();
    let engine = open(dir.path(), "s3-others", &Arc::default());
    sync_to(&engine, &endpoint);
    let photo = "holiday/beach.jpg".to_owned();
    bucket.objects.lock().insert(photo, b"sand".to_vec());
    let before = bucket.objects.lock().clone();
    bucket.ignoring_prefixes.store(true, Ordering::SeqCst);
    assert!(engine.stop_checked(true).unwrap_err().contains("pending"));
    assert!(
        before
            .keys()
            .all(|key| bucket.objects.lock().contains_key(key))
    );
}

#[test]
fn unreadable_settings_pause_a_removal_instead_of_finishing_it() {
    for delete_data in [false, true] {
        let (bucket, endpoint) = serve();
        let (dir, locked) = (tmp(), Arc::default());
        let engine = open(dir.path(), "s3-unreadable-1", &locked);
        let id = sync_to(&engine, &endpoint);
        let restore = block_settings(dir.path(), &id);
        let answer = engine.stop_checked(delete_data);
        assert!(answer.unwrap_err().contains("pending"));
        assert!(!emptied(&bucket));
        engine.shutdown();
        restore();
        let again = open(dir.path(), "s3-unreadable-2", &locked);
        assert!(!again.enabled());
        assert_eq!(emptied(&bucket), delete_data);
        assert!(!keys_left(dir.path(), &id));
    }
}

#[test]
fn a_pending_removal_waits_until_it_can_read_the_location_in_use() {
    check_active_settings("unreadable");
}

#[test]
fn a_missing_active_settings_file_delays_removal() {
    check_active_settings("missing");
}

#[test]
fn a_bucket_rejoined_through_an_alias_keeps_its_data() {
    check_active_settings("alias");
}

fn check_active_settings(case: &str) {
    let (bucket, endpoint) = serve();
    let (dir, locked) = (tmp(), Arc::default());
    let engine = open(dir.path(), "s3-active-1", &locked);
    let active = sync_to(&engine, &endpoint);
    let device = engine.doc.lock().device_id.clone().unwrap();
    engine.shutdown();
    let earlier = state::sync_engine::sync_core::new_file_id().unwrap();
    let keys = FileKeyStore::new(dir.path());
    let secret = keys.load(&secret_account(&active)).unwrap();
    assert!(keys.save(&secret, &secret_account(&earlier)));
    let settings = S3Settings::load(dir.path(), &active).unwrap().unwrap();
    settings.save(dir.path(), &earlier).unwrap();
    let removal = Effect::DeleteChain {
        folder: s3_location(&earlier),
        device,
    };
    let handle = store::shared(dir.path(), Arc::new(RealFs)).unwrap();
    let mut saved = handle.lock();
    let (base, setup) = (saved.head().id, saved.head().setup.clone());
    let txn = Txn {
        setup,
        effects: vec![removal],
        ..Txn::default()
    };
    saved.commit(base, txn).unwrap();
    saved.close();
    drop(saved);
    let before = bucket.objects.lock().clone();
    match case {
        "missing" => S3Settings::forget(dir.path(), &active).unwrap(),
        "alias" => {
            let mut alias = settings;
            alias.endpoint = alias.endpoint.replace("127.0.0.1", "localhost");
            alias.save(dir.path(), &active).unwrap();
        }
        _ => drop(block_settings(dir.path(), &active)),
    }
    let again = open(dir.path(), "s3-active-2", &locked);
    again.shutdown();
    assert_eq!(*bucket.objects.lock(), before);
    if case != "alias" {
        assert!(keys_left(dir.path(), &earlier));
    }
}

#[test]
fn a_listed_key_that_climbs_out_of_the_sync_folder_deletes_nothing() {
    let (bucket, endpoint) = serve();
    let dir = tmp();
    let engine = open(dir.path(), "s3-climb", &Arc::default());
    sync_to(&engine, &endpoint);
    let marker = {
        let objects = bucket.objects.lock();
        objects.keys().find(|key| key.ends_with("/chain")).cloned()
    };
    let chain = marker.unwrap().trim_end_matches("chain").to_owned();
    let up = "../".repeat(chain.matches('/').count() + 1);
    bucket.objects.lock().extend([
        (format!("{chain}a/{up}photo.jpg"), b"bait".to_vec()),
        ("photo.jpg".to_owned(), b"sand".to_vec()),
    ]);
    let before = bucket.objects.lock().clone();
    assert!(engine.stop_checked(true).unwrap_err().contains("pending"));
    let after = bucket.objects.lock();
    assert!(before.keys().all(|key| after.contains_key(key)));
}

#[test]
fn a_record_uploaded_during_a_removal_is_removed_too() {
    let (bucket, endpoint) = serve();
    let dir = tmp();
    let engine = open(dir.path(), "s3-late", &Arc::default());
    sync_to(&engine, &endpoint);
    bucket.uploading_late.store(true, Ordering::SeqCst);
    assert_eq!(engine.stop_checked(true), Ok(()));
    assert!(!bucket.uploading_late.load(Ordering::SeqCst));
    assert!(emptied(&bucket));
}

#[test]
fn a_secret_the_keyring_keeps_after_a_move_goes_at_the_next_launch() {
    let (_bucket, endpoint) = serve();
    let (dir, locked) = (tmp(), Arc::new(AtomicBool::new(false)));
    let engine = open(dir.path(), "s3-move-1", &locked);
    let location = engine.choose_s3(&form(&endpoint)).unwrap();
    let id = s3_location_id(&location).unwrap();
    locked.store(true, Ordering::SeqCst);
    engine.set_folder("/somewhere/else");
    assert_eq!(
        engine.published().folder.as_deref(),
        Some("/somewhere/else")
    );
    assert!(keys_left(dir.path(), id));
    engine.shutdown();
    locked.store(false, Ordering::SeqCst);
    let _again = open(dir.path(), "s3-move-2", &locked);
    assert!(!keys_left(dir.path(), id));
}

#[test]
fn failed_discard_keeps_ownership_until_the_keyring_unlocks() {
    let (_, endpoint) = serve();
    let (dir, locked) = (tmp(), Arc::new(AtomicBool::new(false)));
    let engine = open(dir.path(), "discard", &locked);
    let id = state::sync_engine::sync_core::new_file_id().unwrap();
    let settings = S3Settings::from_form(&form(&endpoint)).unwrap();
    settings.save(dir.path(), &id).unwrap();
    let keys = FileKeyStore::new(dir.path());
    assert!(keys.save(b"temporary", &secret_account(&id)));
    locked.store(true, Ordering::SeqCst);
    engine.discard_s3(&id);
    assert!(keys_left(dir.path(), &id));
    engine.shutdown();
    locked.store(false, Ordering::SeqCst);
    let again = open(dir.path(), "retry", &locked);
    assert!(!keys_left(dir.path(), &id));
    again.shutdown();
}
