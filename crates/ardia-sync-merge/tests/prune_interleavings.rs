use ardia_sync_merge::scope::{covered, is_applied};
use ardia_sync_merge::{
    Clock, FileMeta, IndexMap, Listing, Millis, Op, ScopeOptions, ScopeState, SnapshotFile,
    SyncFile, SyncRecord, Transport, TransportError, compact, flush, hlc_wall, parse_sync_file,
    pull,
};
use serde::Serialize;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

const NOW: Millis = 1_790_000_000_000;
const HOUR: Millis = 3_600_000;
const DELETION_LIMIT: Millis = 45 * 24 * HOUR;
const PAST_DELETION_LIMIT: u16 = 46 * 24;
const CLOCK_JUMP: u16 = 48;
const LOG_AGE: Millis = 2 * HOUR;
const MINUTE: Millis = 60_000;
const UPLOAD_MINUTES: u8 = 2;
const RUN_MINUTES: u8 = 1;
const SCOPE: &str = "profile";
const JOINER: &str = "late joiner";
const MOST_SNAPSHOTS: usize = 2;
const MOST_STATES: usize = 1_000_000;

type FileId = u16;
type PeerId = usize;
type Label = (&'static str, &'static str);
type Done = (PeerId, Option<FileId>);

thread_local! {
    static RUNNING_MS: Cell<f64> = const { Cell::new(0.0) };
}

fn running_ms() -> f64 {
    RUNNING_MS.with(Cell::get)
}

fn pass(ms: Millis) {
    RUNNING_MS.with(|clock| clock.set(clock.get() + ms as f64));
}

#[derive(PartialEq, PartialOrd)]
enum Listings {
    Whole,
    Partial,
    WithRemoved,
}

struct Bounds {
    devices: &'static [&'static str],
    older: &'static [&'static str],
    writes: &'static [(&'static str, Option<&'static str>)],
    crashes: u8,
    listings: Listings,
    deletions_expire: bool,
    clock_jumps: bool,
}

struct File {
    payload: String,
    write: Option<(String, SyncRecord)>,
    snapshot: Option<SnapshotFile>,
}

impl File {
    fn new(payload: &str) -> Rc<File> {
        let (write, snapshot) = match parse_sync_file(payload).unwrap() {
            SyncFile::Snapshot(file) => (None, Some(file)),
            SyncFile::Log(mut log) => {
                let Op { k, h, v } = log.ops.pop().unwrap();
                assert!(log.ops.is_empty());
                let o = (log.device, log.seq);
                (Some((k, SyncRecord { h, v, o })), None)
            }
        };
        let payload = payload.to_owned();
        Rc::new(File {
            payload,
            write,
            snapshot,
        })
    }
}

#[derive(Default)]
struct Folder {
    files: RefCell<IndexMap<(String, usize), Rc<File>>>,
    copy: Cell<usize>,
    listed: RefCell<Vec<FileId>>,
    wrote: Cell<Option<FileId>>,
    removed: RefCell<Vec<FileId>>,
}

impl Folder {
    fn get(&self, id: FileId) -> Rc<File> {
        Rc::clone(&self.files.borrow()[usize::from(id)])
    }
}

fn name(id: FileId) -> String {
    format!("{id:05}")
}

impl Transport for Folder {
    fn write(&self, _: &str, payload: &str) -> Result<String, TransportError> {
        let mut files = self.files.borrow_mut();
        let entry = files.entry((payload.to_owned(), self.copy.get()));
        let id = FileId::try_from(entry.index()).unwrap();
        entry.or_insert_with(|| File::new(payload));
        self.wrote.set(Some(id));
        Ok(name(id))
    }

    fn read(&self, _: &str, known: &[String]) -> Result<Listing, TransportError> {
        let listed = self.listed.borrow();
        let files = listed.iter().map(|id| (name(*id), self.get(*id)));
        Ok(Listing {
            files: files
                .filter(|(id, _)| !known.contains(id))
                .map(|(id, file)| (id, file.payload.clone()))
                .collect(),
            present: listed.iter().map(|id| name(*id)).collect(),
            ..Default::default()
        })
    }

    fn remove(&self, _: &str, ids: &[String]) -> Result<(), TransportError> {
        let ids = ids.iter().map(|id| id.parse::<FileId>().unwrap());
        self.removed.borrow_mut().extend(ids);
        Ok(())
    }
}

#[derive(Clone, Default, Serialize)]
struct Peer {
    device: &'static str,
    state: ScopeState,
    clock: String,
    removing: Vec<FileId>,
    before: Option<PeerId>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Step {
    Write(usize),
    Read(Vec<FileId>),
    Snapshot(usize),
    Run,
    Sleep,
    RemoveOne,
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct World {
    peers: Vec<PeerId>,
    live: Vec<FileId>,
    gone: Vec<FileId>,
    uploading: Vec<(usize, FileId, u8)>,
    snapshots: usize,
    time: u16,
    crashes: u8,
}

impl World {
    fn with(&self, i: usize, peer: PeerId) -> World {
        let mut next = self.clone();
        next.peers[i] = peer;
        next
    }

    fn uploading(&self, i: usize) -> impl Iterator<Item = FileId> {
        let own = self.uploading.iter().filter(move |file| file.0 == i);
        own.map(|file| file.1)
    }

    fn uploaded(&mut self, i: usize, done: impl Fn(FileId, u8) -> bool) {
        for (owner, id, ran) in std::mem::take(&mut self.uploading) {
            if owner == i && done(id, ran) {
                add(&mut self.live, id);
            } else {
                self.uploading.push((owner, id, ran));
            }
        }
    }
}

fn add(ids: &mut Vec<FileId>, id: FileId) {
    if let Err(at) = ids.binary_search(&id) {
        ids.insert(at, id);
    }
}

fn at(time: u16) -> Millis {
    NOW + Millis::from(time) * HOUR
}

fn forgettable(record: &SyncRecord, now: Millis) -> bool {
    record.v.is_null() && now - hlc_wall(&record.h) > DELETION_LIMIT
}

fn writes(files: &[Rc<File>]) -> impl Iterator<Item = &(String, SyncRecord)> {
    files.iter().filter_map(|file| file.write.as_ref())
}

fn applied(state: &ScopeState, files: &[Rc<File>]) -> bool {
    writes(files).all(|(_, record)| is_applied(state, (&record.o.0, record.o.1)))
}

fn check_reader(peer: &Peer, files: &[Rc<File>], now: Millis) -> Result<(), String> {
    for (key, _) in writes(files) {
        let newest = writes(files)
            .filter(|(k, _)| k == key)
            .max_by(|(_, a), (_, b)| a.h.cmp(&b.h));
        let (_, newest) = newest.unwrap();
        let held = peer.state.records.get(key);
        if !held.map_or(forgettable(newest, now), |held| held == newest) {
            return Err(format!("it holds {held:?} instead of {newest:?}"));
        }
    }
    if !applied(&peer.state, files) {
        return Err("it doesn't know that it has every write".to_owned());
    }
    Ok(())
}

fn check_folder(live: &[Rc<File>], all: &[Rc<File>]) -> Result<(), String> {
    let forgotten = |key: &String, record: &SyncRecord, now: Millis| {
        writes(all).any(|(k, later)| k == key && later.h >= record.h && forgettable(later, now))
    };
    for write in writes(all) {
        let (key, record) = write;
        let held = live.iter().any(|file| match &file.snapshot {
            None => file.write.as_ref() == Some(write),
            Some(snapshot) => {
                covered(&snapshot.vv, (&record.o.0, record.o.1))
                    && snapshot.records.get(key).map_or_else(
                        || forgotten(key, record, snapshot.at),
                        |held| held.h >= record.h,
                    )
            }
        });
        if !held {
            return Err(format!(
                "no uploaded file holds {write:?}, so it is gone if this computer is lost now"
            ));
        }
    }
    Ok(())
}

fn removed_by_older(state: &mut ScopeState, wrote: FileId) -> Vec<FileId> {
    let own = state.vv.clone();
    let wrote = name(wrote);
    let covers = |file: &FileMeta| match (&file.vv, file.s) {
        (Some(vv), _) => vv.iter().all(|(d, s)| covered(&own, (d, *s))),
        (None, seq) => covered(&own, (&file.d, seq.unwrap())),
    };
    let (gone, kept): (IndexMap<_, _>, IndexMap<_, _>) = std::mem::take(&mut state.files)
        .into_iter()
        .partition(|(id, file)| *id != wrote && covers(file));
    state.files = kept;
    gone.keys().map(|id| id.parse().unwrap()).collect()
}

struct Walk {
    bounds: Bounds,
    folder: Folder,
    peers: IndexMap<String, Rc<Peer>>,
    done: HashMap<(PeerId, u16, Step), Done>,
    reached: BTreeMap<&'static str, usize>,
    label: Label,
}

impl Walk {
    fn intern(&mut self, peer: Peer) -> PeerId {
        let entry = self.peers.entry(serde_json::to_string(&peer).unwrap());
        let id = entry.index();
        entry.or_insert_with(|| Rc::new(peer));
        id
    }

    fn joining(&mut self, device: &'static str) -> PeerId {
        self.intern(Peer {
            device,
            ..Default::default()
        })
    }

    fn reach(&mut self, what: &'static str, reached: bool) {
        *self.reached.entry(what).or_default() += usize::from(reached);
    }

    fn take(&mut self, id: PeerId, time: u16, step: Step) -> Result<Done, String> {
        let key = (id, time, step);
        if let Some(done) = self.done.get(&key) {
            return Ok(*done);
        }
        let written = matches!(key.2, Step::Write(_));
        let now = at(time) - if written { LOG_AGE } else { 0 };
        let mut peer = Peer::clone(&self.peers[id]);
        let (device, state) = (peer.device, &mut peer.state);
        let mut clock = Clock::with_clock(device, Some(&peer.clock), Arc::new(move || now));
        let mut options = ScopeOptions {
            monotonic: running_ms,
            prune_grace: Millis::from(UPLOAD_MINUTES) * MINUTE,
            ..Default::default()
        };
        self.folder.wrote.set(None);
        self.folder.copy.set(0);
        match &key.2 {
            Step::Write(n) => {
                let (k, value) = self.bounds.writes[*n];
                let (h, v) = (clock.tick(), value.map_or(Value::Null, Value::from));
                let o = (device.to_owned(), state.seq + 1);
                state.outbox.push(Op {
                    k: k.to_owned(),
                    h: h.clone(),
                    v: v.clone(),
                });
                state.put_record(k, SyncRecord { h, v, o });
                flush(state, &self.folder, SCOPE, device, &|| now, &mut options).unwrap();
            }
            Step::Read(listed) => {
                self.folder.listed.replace(listed.clone());
                let known = state.records.clone();
                pull(state, &self.folder, SCOPE, &mut clock, now, &options).unwrap();
                for (key, old) in &known {
                    let kept = state.records.get(key);
                    if !kept.map_or(forgettable(old, now), |new| new.h >= old.h) {
                        return Err(format!("it went back from {old:?} to {kept:?}"));
                    }
                }
            }
            Step::Snapshot(copy) => {
                self.folder.copy.set(*copy);
                let wrote = compact(state, &self.folder, SCOPE, device, now, &mut options, true);
                assert_eq!(wrote, Ok(true));
                peer.removing = self.folder.removed.take();
                if self.bounds.older.contains(&device) {
                    peer.removing = removed_by_older(state, self.folder.wrote.get().unwrap());
                }
            }
            Step::Run | Step::Sleep => {
                let gaps = if key.2 == Step::Sleep {
                    vec![9 * HOUR]
                } else {
                    vec![MINUTE; usize::from(RUN_MINUTES)]
                };
                for gap in std::iter::once(0).chain(gaps) {
                    pass(gap);
                    let wrote =
                        compact(state, &self.folder, SCOPE, device, now, &mut options, false);
                    assert_eq!(wrote, Ok(false));
                }
                state.keep_running_time();
                peer.removing = self.folder.removed.take();
            }
            Step::RemoveOne => {
                peer.removing.remove(0);
            }
        }
        peer.state.files.sort_keys();
        peer.state.records.sort_keys();
        peer.clock = clock.last();
        peer.before = (!peer.removing.is_empty()).then(|| peer.before.unwrap_or(id));
        let done = (self.intern(peer), self.folder.wrote.get());
        self.done.insert(key, done);
        Ok(done)
    }

    fn files(&self, ids: &[FileId]) -> Vec<Rc<File>> {
        ids.iter().map(|id| self.folder.get(*id)).collect()
    }

    fn next(&mut self, world: &World) -> Result<Vec<(Label, World)>, String> {
        let mut out = Vec::new();
        let (time, now) = (world.time, at(world.time));
        let gone = self.files(&world.gone);
        let files = [self.files(&world.live), gone.clone()].concat();
        let written = writes(&files).count();
        let vectors = files[..world.live.len()].iter().filter_map(|file| {
            let snapshot = file.snapshot.as_ref()?;
            Some(&snapshot.vv)
        });
        let vectors: Vec<_> = vectors.collect();
        let mut later = vectors.iter().enumerate();
        let equal = later.any(|(i, vv)| vectors[..i].contains(vv));
        self.reach("two equal snapshots", equal);
        let may_crash = world.crashes < self.bounds.crashes;
        let crashed = |i, back_to| {
            let mut next = world.with(i, back_to);
            next.crashes += 1;
            next
        };

        self.label = (JOINER, "reads what is uploaded");
        let joiner = self.joining(JOINER);
        let joined = self.take(joiner, time, Step::Read(world.live.clone()))?;
        check_reader(&self.peers[joined.0], &files, now)?;

        let (mut cleaning, mut all_read) = (0, true);
        for (i, &id) in world.peers.iter().enumerate() {
            let peer = Rc::clone(&self.peers[id]);
            let device = peer.device;
            all_read &= applied(&peer.state, &files);
            if let Some(file) = peer.removing.first() {
                cleaning += 1;
                self.label = (device, "removes a file");
                let mut next = world.with(i, self.take(id, time, Step::RemoveOne)?.0);
                if let Ok(at) = next.live.binary_search(file) {
                    next.live.remove(at);
                    add(&mut next.gone, *file);
                    check_folder(&self.files(&next.live), &files)?;
                    self.reach("log removed", files[at].snapshot.is_none());
                    self.reach("snapshot removed", files[at].snapshot.is_some());
                }
                next.uploading.retain(|(_, id, _)| id != file);
                out.push((self.label, next));
                if may_crash {
                    self.reach("crash while removing", true);
                    let next = crashed(i, peer.before.unwrap());
                    out.push(((device, "crashes while removing"), next));
                }
                continue;
            }

            self.label = (device, "reads the whole folder");
            let mut whole = world.live.clone();
            world.uploading(i).for_each(|id| add(&mut whole, id));
            let done = self.take(id, time, Step::Read(whole))?;
            check_reader(&self.peers[done.0], &files, now)?;
            self.reach("stale reader returns", !applied(&peer.state, &gone));
            out.push((self.label, world.with(i, done.0)));

            let known = peer.state.files.keys().map(|id| id.parse().unwrap());
            let known: Vec<FileId> = known.collect();
            let old = |least| {
                if self.bounds.listings >= least {
                    usize::MAX
                } else {
                    0
                }
            };
            let live = world.live.iter().take(old(Listings::Partial));
            let removed = world.gone.iter().take(old(Listings::WithRemoved));
            for file in live.chain(removed).filter(|file| !known.contains(file)) {
                self.label = (device, "reads one more file from an old listing");
                let mut listed = known.clone();
                add(&mut listed, *file);
                let done = self.take(id, time, Step::Read(listed))?;
                self.reach("removed file still listed", world.gone.contains(file));
                out.push((self.label, world.with(i, done.0)));
            }

            if let Some((key, value)) = self.bounds.writes.get(written) {
                self.label = (device, "writes");
                let deleted = peer.state.records.get(*key).is_some_and(|r| r.v.is_null());
                self.reach("re-add over a deletion", deleted && value.is_some());
                let done = self.take(id, time, Step::Write(written))?;
                let mut next = world.with(i, done.0);
                add(&mut next.live, done.1.unwrap());
                out.push((self.label, next));
            }

            if world.snapshots < MOST_SNAPSHOTS && !peer.state.vv.is_empty() {
                self.label = (device, "writes a snapshot, not uploaded yet");
                let done = self.take(id, time, Step::Snapshot(world.snapshots))?;
                let kept = self.peers[done.0].state.records.len();
                self.reach("deletion forgotten", kept < peer.state.records.len());
                let at_once = self.bounds.older.contains(&device);
                let wrote = |mut next: World| {
                    next.snapshots += 1;
                    next.uploading.push((i, done.1.unwrap(), 0));
                    next.uploading.sort_unstable();
                    next.uploaded(i, |_, _| at_once);
                    next
                };
                out.push((self.label, wrote(world.with(i, done.0))));
                if may_crash {
                    let next = wrote(crashed(i, id));
                    out.push(((device, "writes a snapshot and crashes"), next));
                }
            }

            for file in world.uploading(i) {
                let mut next = world.clone();
                next.uploaded(i, |id, _| id == file);
                out.push(((device, "finishes uploading a snapshot"), next));
            }

            if self.bounds.older.contains(&device) {
                continue;
            }

            self.label = (device, "sleeps");
            let done = self.take(id, time, Step::Sleep)?;
            out.push((self.label, world.with(i, done.0)));

            self.label = (device, "keeps running");
            let done = self.take(id, time, Step::Run)?;
            let mut next = world.with(i, done.0);
            for (_, _, ran) in next.uploading.iter_mut().filter(|file| file.0 == i) {
                *ran += RUN_MINUTES;
            }
            next.uploaded(i, |_, ran| ran >= UPLOAD_MINUTES);
            out.push((self.label, next));
        }
        self.reach("two devices remove at once", cleaning > 1);
        let mut clock = |label, time| {
            let mut next = world.clone();
            next.time = time;
            out.push((("clock", label), next));
        };
        if self.bounds.clock_jumps && time == 0 {
            clock("jumps ahead two days", CLOCK_JUMP);
        } else if self.bounds.clock_jumps {
            clock("jumps back two days", 0);
        }
        if self.bounds.deletions_expire && time == 0 && all_read && written > 1 {
            clock("passes 46 days", PAST_DELETION_LIMIT);
        }
        Ok(out)
    }

    fn describe(&self, world: &World) -> String {
        let files = self.files(&world.live).into_iter();
        let names = files.map(|file| match (&file.write, &file.snapshot) {
            (Some((key, r)), _) => format!("log {}{} {key}={}", r.o.0, r.o.1, r.v),
            (_, snapshot) => format!(
                "snapshot {:?}",
                snapshot.as_ref().map(|s| (&s.device, &s.vv))
            ),
        });
        names.collect::<Vec<_>>().join(", ")
    }
}

fn walk(bounds: Bounds, must_reach: &[&str]) {
    let start = std::time::Instant::now();
    let mut walk = Walk {
        bounds,
        folder: Folder::default(),
        peers: IndexMap::new(),
        done: HashMap::new(),
        reached: BTreeMap::new(),
        label: ("", ""),
    };
    let devices = walk.bounds.devices.iter();
    let first = World {
        peers: devices.map(|device| walk.joining(device)).collect(),
        ..Default::default()
    };
    let mut worlds = IndexMap::from([(first, (0, ("", "")))]);
    let (mut at, mut steps) = (0, 0);
    while let Some((world, _)) = worlds.get_index(at) {
        let world = world.clone();
        let next = walk.next(&world).unwrap_or_else(|broken| {
            let mut trail = vec![format!("{} {}: {broken}", walk.label.0, walk.label.1)];
            while at > 0 {
                let (world, (parent, label)) = worlds.get_index(at).unwrap();
                trail.push(format!(
                    "{} {} -> [{}]",
                    label.0,
                    label.1,
                    walk.describe(world)
                ));
                at = *parent;
            }
            trail.reverse();
            panic!("a published write was lost:\n{}", trail.join("\n"));
        });
        steps += next.len();
        for (label, world) in next {
            worlds.entry(world).or_insert((at, label));
        }
        assert!(worlds.len() <= MOST_STATES, "too many states");
        at += 1;
    }
    let (states, calls) = (worlds.len(), walk.done.len());
    let took = start.elapsed();
    eprintln!("complete: {states} states, {steps} steps, {calls} calls, {took:?}");
    eprintln!("reached: {:?}", walk.reached);
    for what in must_reach {
        assert!(walk.reached[what] > 0, "never reached: {what}");
    }
}

#[test]
fn two_keys_survive_old_listings_and_a_crash() {
    walk(
        Bounds {
            devices: &["A", "B"],
            older: &[],
            writes: &[("k", Some("one")), ("j", Some("one"))],
            crashes: 1,
            listings: Listings::WithRemoved,
            deletions_expire: false,
            clock_jumps: false,
        },
        &[
            "crash while removing",
            "log removed",
            "removed file still listed",
            "snapshot removed",
            "stale reader returns",
            "two devices remove at once",
            "two equal snapshots",
        ],
    );
}

#[test]
fn a_clock_that_jumps_both_ways_removes_nothing_early() {
    walk(
        Bounds {
            devices: &["A", "B"],
            older: &[],
            writes: &[("k", Some("one")), ("j", Some("one"))],
            crashes: 0,
            listings: Listings::Whole,
            deletions_expire: false,
            clock_jumps: true,
        },
        &["log removed", "snapshot removed", "two equal snapshots"],
    );
}

#[test]
fn a_deletion_holds_through_a_crash_and_past_its_age_limit() {
    walk(
        Bounds {
            devices: &["A", "B"],
            older: &[],
            writes: &[("k", Some("one")), ("k", None)],
            crashes: 1,
            listings: Listings::Partial,
            deletions_expire: true,
            clock_jumps: false,
        },
        &["crash while removing", "deletion forgotten"],
    );
}

#[test]
fn a_key_added_again_after_its_deletion_survives() {
    walk(
        Bounds {
            devices: &["A", "B"],
            older: &[],
            writes: &[("k", Some("one")), ("k", None), ("k", Some("two"))],
            crashes: 0,
            listings: Listings::Whole,
            deletions_expire: false,
            clock_jumps: false,
        },
        &["re-add over a deletion", "snapshot removed"],
    );
}

#[test]
fn three_devices_keep_a_deletion() {
    walk(
        Bounds {
            devices: &["A", "B", "C"],
            older: &[],
            writes: &[("k", Some("one")), ("k", None)],
            crashes: 0,
            listings: Listings::Whole,
            deletions_expire: false,
            clock_jumps: false,
        },
        &["stale reader returns", "two devices remove at once"],
    );
}

#[test]
fn an_older_version_beside_it_loses_nothing() {
    walk(
        Bounds {
            devices: &["A", "B", "older"],
            older: &["older"],
            writes: &[("k", Some("one"))],
            crashes: 0,
            listings: Listings::Partial,
            deletions_expire: false,
            clock_jumps: false,
        },
        &["log removed", "snapshot removed", "two equal snapshots"],
    );
}
