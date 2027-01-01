use std::path::Path;
use std::sync::Arc;

use state::sync_api::{SyncState, google_drive_location, s3_location_id};

use super::tests::{form, serve};
use super::{S3Settings, secret_account};
use crate::SyncEngine;
use crate::keys::{FileKeyStore, KeyStore};
use crate::settings_commit_tests::{CappedReads, engine, pend_a_bulk_scope_change};
use crate::tests::tmp;

fn stuck_on_a_state_too_big_to_load(data: &Path) -> (Arc<SyncEngine>, Arc<CappedReads>) {
    let folder = tmp();
    let fs = CappedReads::uncapped();
    let on = engine(data, fs.clone());
    on.turn_on(folder.path().to_str().unwrap()).unwrap();
    pend_a_bulk_scope_change(&on);
    on.save();
    {
        let mut inner = on.inner.lock();
        let made = inner.writer.with_store(|store, at| store.compact(at));
        inner.writer.regenerated(made).unwrap();
    }
    drop(on);
    fs.lower_to(64 * 1024);
    let stuck = engine(data, fs.clone());
    assert_eq!(stuck.status().state, SyncState::Stalled);
    (stuck, fs)
}

fn keys_left(data: &Path, location: &str) -> bool {
    let id = s3_location_id(location).unwrap();
    let secret = FileKeyStore::new(data).load(&secret_account(id)).is_some();
    let settings = S3Settings::load(data, id).unwrap().is_some();
    assert_eq!(secret, settings, "the settings and the secret go together");
    secret
}

#[test]
fn sync_can_be_set_up_on_s3_over_a_state_too_big_to_load() {
    let _quiet = telemetry::test_client::quiet_unless_counting();
    let (_bucket, endpoint) = serve();
    let data = tmp();
    let (stuck, fs) = stuck_on_a_state_too_big_to_load(data.path());
    let first = stuck.choose_s3(&form(&endpoint)).unwrap();
    let second = stuck.choose_s3(&form(&endpoint)).unwrap();
    assert!(!keys_left(data.path(), &first) && keys_left(data.path(), &second));
    drop(stuck);
    let stuck = engine(data.path(), fs.clone());
    assert_eq!(stuck.doc.lock().folder.as_ref(), Some(&second));
    stuck.turn_on(&second).unwrap();
    stuck.run_cycle_now(false, false);
    assert_eq!(stuck.status().state, SyncState::Updated);
    drop(stuck);

    let again = engine(data.path(), fs);
    assert!(again.enabled());
    assert_eq!(again.doc.lock().folder.as_ref(), Some(&second));
    assert!(keys_left(data.path(), &second));
}

#[test]
fn another_location_replaces_s3_over_a_state_too_big_to_load() {
    let _quiet = telemetry::test_client::quiet_unless_counting();
    let (_bucket, endpoint) = serve();
    let data = tmp();
    let (stuck, _fs) = stuck_on_a_state_too_big_to_load(data.path());
    for next in [
        "/somewhere/else".to_owned(),
        google_drive_location("someone"),
    ] {
        let chosen = stuck.choose_s3(&form(&endpoint)).unwrap();
        stuck.set_folder(&next);
        assert_eq!(stuck.doc.lock().folder.as_ref(), Some(&next));
        assert!(!keys_left(data.path(), &chosen));
    }
}
