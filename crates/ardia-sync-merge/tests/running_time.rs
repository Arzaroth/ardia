use ardia_sync_merge::scope::{log_payload, snapshot_payload};
use ardia_sync_merge::{
    Clock, FileKind, FileMeta, IndexMap, Listing, LogFile, Millis, Op, ScopeOptions, ScopeState,
    SnapshotFile, SyncRecord, Transport, TransportError, compact, flush, pull,
};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const NOW: Millis = 1_790_000_000_000;
const SECOND: Millis = 1_000;
const MINUTE: Millis = 60 * SECOND;
const HOUR: Millis = 60 * MINUTE;
const CYCLE: Millis = 15 * SECOND;
const SCOPE: &str = "profile";
const MAC: &str = "mac";

thread_local! {
    static WALL: Cell<Millis> = const { Cell::new(NOW) };
    static RUNNING: Cell<Millis> = const { Cell::new(0) };
}

fn wall() -> Millis {
    WALL.with(Cell::get)
}

fn running() -> f64 {
    RUNNING.with(Cell::get) as f64
}

fn pass(ms: Millis) {
    WALL.with(|clock| clock.set(clock.get() + ms));
    RUNNING.with(|clock| clock.set(clock.get() + ms));
}

#[derive(Default)]
struct Folder {
    files: RefCell<IndexMap<String, String>>,
    written: Cell<usize>,
    write_takes: Cell<Millis>,
}

impl Folder {
    fn holding(files: &[(&str, String)]) -> Folder {
        let folder = Folder::default();
        let files = files
            .iter()
            .map(|(id, file)| ((*id).to_owned(), file.clone()));
        folder.files.borrow_mut().extend(files);
        folder
    }

    fn count(&self) -> (usize, usize) {
        let files = self.files.borrow();
        let snapshots = files.values().filter(|file| file.contains("\"snapshot\""));
        let snapshots = snapshots.count();
        (snapshots, files.len() - snapshots)
    }

    fn has(&self, id: &str) -> bool {
        self.files.borrow().contains_key(id)
    }
}

impl Transport for Folder {
    fn write(&self, _: &str, payload: &str) -> Result<String, TransportError> {
        pass(self.write_takes.get());
        self.written.set(self.written.get() + 1);
        let id = format!("written{}", self.written.get());
        self.files
            .borrow_mut()
            .insert(id.clone(), payload.to_owned());
        Ok(id)
    }

    fn read(&self, _: &str, known: &[String]) -> Result<Listing, TransportError> {
        let files = self.files.borrow();
        Ok(Listing {
            files: files
                .iter()
                .filter(|(id, _)| !known.contains(id))
                .map(|(id, file)| (id.clone(), file.clone()))
                .collect(),
            present: files.keys().cloned().collect(),
            ..Default::default()
        })
    }

    fn remove(&self, _: &str, ids: &[String]) -> Result<(), TransportError> {
        self.files.borrow_mut().retain(|id, _| !ids.contains(id));
        Ok(())
    }
}

fn options() -> ScopeOptions<'static> {
    ScopeOptions {
        monotonic: running,
        ..Default::default()
    }
}

fn tidy(state: &mut ScopeState, folder: &Folder, force: bool) {
    let wrote = compact(state, folder, SCOPE, MAC, wall(), &mut options(), force);
    wrote.unwrap();
}

fn read(state: &mut ScopeState, folder: &Folder) {
    let mut clock = Clock::with_now("reader", None, wall);
    pull(state, folder, SCOPE, &mut clock, wall(), &options()).unwrap();
}

fn run(state: &mut ScopeState, folder: &Folder, time: Millis) {
    for _ in 0..time / CYCLE {
        pass(CYCLE);
        tidy(state, folder, false);
    }
}

fn log() -> String {
    log_payload(&LogFile {
        v: 1,
        kind: "log".into(),
        device: "other".into(),
        seq: 1,
        at: NOW,
        ops: vec![Op {
            k: "k".into(),
            h: Clock::with_now("other", None, wall).tick(),
            v: json!("one"),
        }],
    })
}

fn relaunched(state: &ScopeState) -> ScopeState {
    ScopeState::from_value(&state.to_value()).unwrap()
}

fn snapshotted() -> (Folder, ScopeState) {
    let folder = Folder::holding(&[("log", log())]);
    let mut state = ScopeState::default();
    read(&mut state, &folder);
    tidy(&mut state, &folder, true);
    assert_eq!(folder.count(), (1, 1));
    (folder, state)
}

#[test]
fn a_log_goes_only_after_its_snapshot_had_an_hour_of_running_time() {
    let (folder, mut state) = snapshotted();
    run(&mut state, &folder, HOUR - CYCLE);
    assert!(folder.has("log"));
    pass(9 * HOUR);
    tidy(&mut state, &folder, false);
    assert!(folder.has("log"), "sleep counted as running time");
    run(&mut state, &folder, CYCLE);
    assert_eq!(folder.count(), (1, 0));
}

#[test]
fn the_time_a_snapshot_takes_to_write_does_not_count() {
    let folder = Folder::holding(&[("log", log())]);
    let mut state = ScopeState::default();
    read(&mut state, &folder);
    folder.write_takes.set(30 * SECOND);
    let mut options = ScopeOptions {
        prune_grace: 45 * SECOND,
        ..options()
    };
    let mut cycle = |force| compact(&mut state, &folder, SCOPE, MAC, wall(), &mut options, force);
    cycle(true).unwrap();
    pass(30 * SECOND);
    cycle(false).unwrap();
    assert!(folder.has("log"));
    pass(15 * SECOND);
    cycle(false).unwrap();
    assert!(!folder.has("log"));
}

#[test]
fn another_devices_snapshot_never_removes_anything_here() {
    let snapshot = SnapshotFile {
        v: 1,
        kind: "snapshot".into(),
        device: "other".into(),
        at: NOW,
        vv: BTreeMap::from([("other".into(), 1)]),
        seen: BTreeMap::new(),
        records: IndexMap::new(),
    };
    let theirs = snapshot_payload(&snapshot);
    let folder = Folder::holding(&[("log", log()), ("theirs", theirs)]);
    let mut state = ScopeState::default();
    read(&mut state, &folder);
    run(&mut state, &folder, 3 * HOUR);
    assert_eq!(folder.count(), (1, 1));
}

#[test]
fn a_cycle_that_only_counts_time_leaves_nothing_to_save() {
    let (folder, mut state) = snapshotted();
    let saved = relaunched(&state);
    run(&mut state, &folder, 10 * MINUTE);
    assert!(state.same_rest(&saved));
    state.keep_running_time();
    assert!(!state.same_rest(&saved));
    let mut again = relaunched(&state);
    assert!(state.same_rest(&again));
    tidy(&mut again, &folder, false);
    run(&mut again, &folder, 50 * MINUTE - CYCLE);
    assert!(folder.has("log"));
    run(&mut again, &folder, CYCLE);
    assert!(!folder.has("log"));
}

#[test]
fn an_unreadable_running_time_counts_as_none_and_the_scope_still_loads() {
    let (folder, state) = snapshotted();
    let mine = state
        .files
        .iter()
        .find(|(_, file): &(&String, &FileMeta)| file.k == FileKind::Snapshot);
    let mine = mine.unwrap().0.clone();
    let hour = json!(HOUR);
    for (ran, removes) in [
        (None, false),
        (Some(Value::Null), false),
        (Some(json!("an hour")), false),
        (Some(json!(hour.to_string())), false),
        (Some(json!(-HOUR)), false),
        (Some(json!(1.5)), false),
        (Some(json!(1e300)), false),
        (Some(json!([HOUR])), false),
        (Some(json!({ "ms": HOUR })), false),
        (Some(json!(true)), false),
        (Some(hour), true),
    ] {
        let mut saved = state.to_value();
        if let Some(ran) = &ran {
            saved["files"][&mine]["ran"] = ran.clone();
        }
        let mut loaded = ScopeState::from_value(&saved).expect("the scope loads");
        assert_eq!(loaded.records, state.records, "{ran:?}");
        assert_eq!(loaded.files.len(), 2, "{ran:?}");
        let copy = Folder::default();
        copy.files.replace(folder.files.borrow().clone());
        tidy(&mut loaded, &copy, false);
        assert_eq!(copy.has("log"), !removes, "{ran:?}");
    }
}

fn most_files(sessions: usize, session: Millis, between: Millis, cycle: Millis) -> (usize, usize) {
    let folder = Folder::default();
    let mut state = ScopeState::default();
    let mut clock = Clock::with_now(MAC, None, wall);
    let (mut snapshots, mut logs, mut change) = (0, 0, 0);
    for _ in 0..sessions {
        for _ in 0..session / cycle {
            change += 1;
            let k = format!("k{}", change % 20);
            let (h, v) = (clock.tick(), json!(change));
            let o = (MAC.to_owned(), state.seq + 1);
            state.outbox.push(Op {
                k: k.clone(),
                h: h.clone(),
                v: v.clone(),
            });
            state.put_record(&k, SyncRecord { h, v, o });
            flush(&mut state, &folder, SCOPE, MAC, &wall, &mut options()).unwrap();
            tidy(&mut state, &folder, false);
            let now = folder.count();
            (snapshots, logs) = (snapshots.max(now.0), logs.max(now.1));
            pass(cycle);
        }
        state.keep_running_time();
        state = relaunched(&state);
        pass(between);
    }
    let mut joined = ScopeState::default();
    read(&mut joined, &folder);
    joined.records.sort_keys();
    state.records.sort_keys();
    assert_eq!(joined.records, state.records);
    let (minutes, seconds) = (session / MINUTE, cycle / SECOND);
    eprintln!(
        "{sessions} sessions of {minutes} min, a cycle every {seconds} s: at most {snapshots} snapshots, {logs} logs"
    );
    (snapshots, logs)
}

#[test]
fn the_folder_stays_small_with_short_sessions_and_slow_cycles() {
    const MOST_SNAPSHOTS: usize = 10;
    const MOST_LOGS: usize = 340;
    let after_50_seconds = CYCLE + 50 * SECOND;
    let after_4_minutes = CYCLE + 4 * MINUTE;
    for (sessions, session, between, cycle) in [
        (120, 5 * MINUTE, 6 * HOUR, CYCLE),
        (60, 10 * MINUTE, 12 * HOUR, CYCLE),
        (30, 30 * MINUTE, 24 * HOUR, CYCLE),
        (1, 72 * HOUR, 0, CYCLE),
        (120, 30 * MINUTE, 6 * HOUR, after_50_seconds),
        (1, 72 * HOUR, 0, after_50_seconds),
        (240, 30 * MINUTE, 6 * HOUR, after_4_minutes),
        (1, 30 * 24 * HOUR, 0, after_4_minutes),
    ] {
        let (snapshots, logs) = most_files(sessions, session, between, cycle);
        assert!(snapshots <= MOST_SNAPSHOTS && logs <= MOST_LOGS);
    }
}
