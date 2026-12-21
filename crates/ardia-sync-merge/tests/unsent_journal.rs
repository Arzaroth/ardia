use std::collections::BTreeMap;

use ardia_sync_merge::scope::{
    Listing, ScopeOptions, ScopeState, SyncRecord, Transport, TransportError, snapshot_payload,
};
use ardia_sync_merge::{Clock, IndexMap, LogFile, Op, SnapshotFile, pull};
use serde_json::json;

#[test]
fn a_snapshot_never_drops_an_edit_still_waiting_in_the_journal() {
    let mut state = ScopeState {
        seq: 5,
        joined: true,
        ..ScopeState::default()
    };
    state.vv.insert("SELF".into(), 4);
    state.put_record(
        "kv:offline",
        SyncRecord {
            h: "0mwwsalit.0000.SELF".into(),
            v: json!({"n": "offline-edit"}),
            o: ("SELF".into(), 5),
        },
    );
    state.journal = Some(vec![LogFile {
        v: 1,
        kind: "log".into(),
        device: "SELF".into(),
        seq: 5,
        at: 100,
        ops: vec![Op {
            k: "kv:offline".into(),
            h: "0mwwsalit.0000.SELF".into(),
            v: json!({"n": "offline-edit"}),
        }],
    }]);

    let snap = SnapshotFile {
        v: 1,
        kind: "snapshot".into(),
        device: "OTHER".into(),
        at: 200,
        vv: BTreeMap::from([("SELF".into(), 12), ("OTHER".into(), 3)]),
        seen: BTreeMap::new(),
        records: IndexMap::new(),
    };
    let snap_payload = snapshot_payload(&snap);
    struct OneSnap(String);
    impl Transport for OneSnap {
        fn write(&self, _scope: &str, _payload: &str) -> Result<String, TransportError> {
            Ok("f1".into())
        }
        fn read(&self, _scope: &str, _known: &[String]) -> Result<Listing, TransportError> {
            Ok(Listing {
                files: vec![("snap1".into(), self.0.clone())],
                present: vec!["snap1".into()],
                ..Listing::default()
            })
        }
        fn remove(&self, _scope: &str, _ids: &[String]) -> Result<(), TransportError> {
            Ok(())
        }
    }
    let mut clock = Clock::new("SELF", None);
    let options = ScopeOptions::default();
    let _ = pull(
        &mut state,
        &OneSnap(snap_payload),
        "app",
        &mut clock,
        1000,
        &options,
    )
    .unwrap();
    assert!(state.records.contains_key("kv:offline"));
    assert_eq!(state.records["kv:offline"].v, json!({"n": "offline-edit"}));
}
