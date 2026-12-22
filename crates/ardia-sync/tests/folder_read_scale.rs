use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::sync_engine::scope::{log_payload, snapshot_payload};
use ardia_state::sync_engine::sync_core::SyncKeys;
use ardia_state::sync_engine::{
    Clock, IndexMap, LogFile, Op, ScopeOptions, ScopeState, SnapshotFile, SyncRecord, Transport,
    format_hlc, pull,
};
use ardia_sync::vault::{PlainFolders, Vault};
use serde_json::{Value, json};

const NOW: i64 = 1_790_000_000_000;
const SCOPE: &str = "p:default";
const DEVICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
const RECORDS: u64 = 160;
const ROUNDS: usize = 40;

fn now() -> i64 {
    NOW
}

fn tab(seq: u64) -> (String, String, Value) {
    let value = json!({
        "u": format!("https://example.org/articles/{seq}/a-page-with-a-usual-address"),
        "t": format!("A page title of a usual length, number {seq}"),
        "pos": "V",
        "g": null,
        "a": NOW,
    });
    let stamp = format_hlc(NOW - 1_000_000 + seq as i64, 0, DEVICE);
    (format!("otab:t:{}", seq % RECORDS), stamp, value)
}

fn log(seq: u64) -> String {
    let (k, h, v) = tab(seq);
    log_payload(&LogFile {
        v: 1,
        kind: "log".into(),
        device: DEVICE.into(),
        seq,
        at: NOW,
        ops: vec![Op { k, h, v }],
    })
}

fn snapshot(seq: u64) -> String {
    let records = (seq.saturating_sub(RECORDS) + 1..=seq).map(|n| {
        let (k, h, v) = tab(n);
        let o = (DEVICE.to_owned(), n);
        (k, SyncRecord { h, v, o })
    });
    snapshot_payload(&SnapshotFile {
        v: 1,
        kind: "snapshot".into(),
        device: DEVICE.into(),
        at: NOW,
        vv: BTreeMap::from([(DEVICE.to_owned(), seq)]),
        seen: BTreeMap::new(),
        records: records.collect::<IndexMap<_, _>>(),
    })
}

struct Folder {
    _dir: tempfile::TempDir,
    vault: Vault,
    known: ScopeState,
    first: Vec<Duration>,
    again: Vec<Duration>,
}

impl Folder {
    fn new(logs: u64, snapshots: u64) -> Folder {
        let dir = tempfile::tempdir().unwrap();
        let keys = Arc::new(SyncKeys::new(&[7; 32]));
        let vault = Vault::new(dir.path(), keys, Arc::new(PlainFolders));
        vault.create_chain().unwrap();
        for n in 1..=logs {
            vault.write(SCOPE, &log(RECORDS + n)).unwrap();
        }
        for n in 0..snapshots {
            vault.write(SCOPE, &snapshot(RECORDS + n)).unwrap();
        }
        let mut known = ScopeState::default();
        read(&vault, &mut known);
        assert_eq!(known.files.len() as u64, logs + snapshots);
        Folder {
            _dir: dir,
            vault,
            known,
            first: Vec::new(),
            again: Vec::new(),
        }
    }

    fn measure(&mut self) {
        self.first
            .push(read(&self.vault, &mut ScopeState::default()));
        let saved = self.known.to_value();
        let start = Instant::now();
        let mut state = ScopeState::from_value(&saved).unwrap();
        let loading = start.elapsed();
        self.again.push(loading + read(&self.vault, &mut state));
    }
}

fn read(vault: &Vault, state: &mut ScopeState) -> Duration {
    let mut clock = Clock::with_now("reader", None, now);
    let start = Instant::now();
    pull(
        state,
        vault,
        SCOPE,
        &mut clock,
        NOW,
        &ScopeOptions::default(),
    )
    .unwrap();
    start.elapsed()
}

fn median(times: &mut [Duration]) -> Duration {
    times.sort_unstable();
    times[times.len() / 2]
}

#[test]
#[ignore = "@mantrakp04 until 2027-06-30: opt-in timing, cargo test -p ardia-sync --test folder_read_scale -- --ignored --nocapture, #13534"]
fn bench_reading_the_sync_folder_at_launch() {
    let mut folders = [(40, 1), (293, 8)].map(|(logs, snapshots)| {
        (
            format!("{logs} logs, {snapshots} snapshots"),
            Folder::new(logs, snapshots),
        )
    });
    for _ in 0..ROUNDS {
        for (_, folder) in &mut folders {
            folder.measure();
        }
    }
    for (name, folder) in &mut folders {
        let list = folder.known.rest_value().to_string().len();
        let (first, again) = (median(&mut folder.first), median(&mut folder.again));
        println!("{name}: first read {first:?}, at launch {again:?}, saved list {list} bytes");
    }
}
