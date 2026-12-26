use super::parts::tests::{
    Apply, Device, NOW, Shelf, files, order_of, round_at, split_into, splits,
};
use super::*;

const ROUND: Millis = 15_000;
const DAY: Millis = 86_400_000;

fn joined() -> Device {
    let mut device = Device::new();
    device.state.joined = true;
    device
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Now {
    Here,
    Downloading,
    Gone,
}

const ALL: [Now; 3] = [Now::Here, Now::Downloading, Now::Gone];

impl Shelf {
    fn put(&self, id: &str, now: Now) {
        let only = |wanted| (now == wanted).then(|| id.to_owned()).into_iter().collect();
        self.away.replace(only(Now::Downloading));
        self.gone.replace(only(Now::Gone));
    }
}

fn without_interruption(
    files: &[(String, String)],
    rounds: &[Now],
    id: &str,
) -> Vec<(ScopeState, Vec<Apply>)> {
    let mut device = joined();
    let shelf = Shelf::whole(files);
    let round = |now: &Now| {
        shelf.put(id, *now);
        let (done, applied) = round_at(&mut device, &shelf, NOW);
        assert!(done);
        (device.state.clone(), applied)
    };
    rounds.iter().map(round).collect()
}

fn only_here(files: &[(String, String)]) -> Vec<String> {
    let nobody_else_has_it = |id: &String| {
        let mut device = joined();
        let shelf = Shelf::whole(files);
        shelf.put(id, Now::Gone);
        assert!(round_at(&mut device, &shelf, NOW).0);
        let payload = &files.iter().find(|(name, _)| name == id).unwrap().1;
        let file = Outline::of(id.clone(), payload);
        !file.place().unwrap().is_merged(&device.state)
    };
    let ids = files.iter().map(|(id, _)| id.clone());
    ids.filter(nobody_else_has_it).collect()
}

#[test]
fn a_file_the_cloud_takes_back_between_the_two_reads_holds_back_every_change() {
    let files = files();
    let order = order_of(&Device::new(), &files);
    let needed = only_here(&files);
    assert_eq!(
        needed,
        ["file-3", "file-5"],
        "an older value and a deletion"
    );
    let mut tried = 0;
    for id in &order {
        for code in 0..27 {
            let later = [0, 1, 2].map(|round| ALL[code / 3_usize.pow(round) % 3]);
            let rounds = [later.as_slice(), &[Now::Here]].concat();
            let control = without_interruption(&files, &rounds, id);
            for parts in splits(&order) {
                let case = format!("{id} {later:?} of {parts:?}");
                let shelf = split_into(&files, &parts);
                shelf.leaves.set(Some(id.clone()));
                let mut device = joined();
                assert_eq!(
                    round_at(&mut device, &shelf, NOW),
                    (false, vec![]),
                    "{case}"
                );
                assert!(device.state.records.is_empty(), "{case}");

                let mut complete = false;
                for (n, now) in rounds.iter().enumerate() {
                    shelf.put(id, *now);
                    let at = NOW + ROUND * (n as Millis + 1);
                    let (done, applied) = round_at(&mut device, &shelf, at);
                    assert!(done, "{case}");
                    let (state, as_usual) = &control[n];
                    let merged = |state: &ScopeState| {
                        let (records, vv) = (state.records.clone(), state.vv.clone());
                        (records, vv, state.extra.clone())
                    };
                    assert_eq!(merged(&device.state), merged(state), "{case}");
                    assert_eq!(device.state.files, state.files, "{case}");
                    let was_complete = complete;
                    complete |= *now == Now::Here || !needed.contains(id);
                    assert_eq!(device.state.waits_for_lost_files(), !complete, "{case}");
                    if complete {
                        assert_eq!(device.state, *state, "{case}");
                    }
                    if !complete {
                        assert!(applied.is_empty(), "{case}: {applied:?}");
                    } else if was_complete {
                        assert_eq!(applied, *as_usual, "{case}");
                    } else {
                        let [(visible, keys)] = applied.as_slice() else {
                            panic!("{case}: {applied:?}")
                        };
                        assert_eq!(*visible, state.visible("kv:"), "{case}");
                        let before = control[..=n].iter().flat_map(|(_, applied)| applied);
                        let mut usual = before.flat_map(|(_, keys)| keys);
                        assert!(usual.all(|key| keys.contains(key)), "{case}");
                    }
                }
                assert!(device.state.unapplied.is_empty(), "{case}");
                tried += 1;
            }
        }
    }
    assert_eq!(tried, 7 * 27 * 64);
}

fn with_a_lost_deletion() -> (Device, Shelf, String) {
    let files = files();
    let id = only_here(&files).pop().unwrap();
    let order = order_of(&Device::new(), &files);
    let shelf = split_into(&files, &splits(&order)[63]);
    shelf.leaves.set(Some(id.clone()));
    let mut device = joined();
    assert!(!round_at(&mut device, &shelf, NOW).0);
    (device, shelf, id)
}

#[test]
fn a_lost_file_holds_back_changes_for_a_day_at_most_and_other_waiting_files_never_do() {
    for now in [Now::Downloading, Now::Gone] {
        let (mut device, shelf, id) = with_a_lost_deletion();
        shelf.put(&id, now);
        for at in [ROUND, DAY / 2, DAY] {
            assert_eq!(round_at(&mut device, &shelf, NOW + at), (true, vec![]));
        }
        assert!(!device.state.unapplied.is_empty());
        let (done, applied) = round_at(&mut device, &shelf, NOW + DAY + 1);
        assert_eq!((done, applied.len()), (true, 1), "{now:?}");
        assert!(device.state.unapplied.is_empty());
        assert!(!shelf.removed.borrow().is_empty());
        assert!(!shelf.removed.borrow().contains(&id), "it was never read");

        let ordinary = Shelf::whole(&files());
        ordinary.put(&id, now);
        let (done, applied) = round_at(&mut joined(), &ordinary, NOW);
        assert_eq!((done, applied.len()), (true, 1), "{now:?}");
    }
}

#[test]
fn a_clock_set_back_neither_ends_the_hold_nor_starts_the_day_again() {
    const HOUR: Millis = 3_600_000;
    let moves = [HOUR, 11 * HOUR, 23 * HOUR, -HOUR, -DAY, -5 * DAY];
    let mut ended = 0;
    for code in 0..(2 * moves.len()).pow(4) {
        let steps = [0, 1, 2, 3].map(|at| {
            let step = code / (2 * moves.len()).pow(at) % (2 * moves.len());
            (moves[step / 2], step % 2 == 1)
        });
        let (mut device, shelf, _) = with_a_lost_deletion();
        let (mut now, mut passed) = (NOW, 0);
        for (step, fails) in steps {
            now += step;
            passed += step.max(0);
            shelf.fails.set(fails);
            assert_eq!(round_at(&mut device, &shelf, now).0, !fails);
            let waits = device.state.waits_for_lost_files();
            assert_eq!(waits, fails || passed <= DAY, "{steps:?} after {passed}");
            if !waits {
                ended += 1;
                break;
            }
        }
    }
    assert!(ended > 0);
}

#[test]
fn a_clock_set_back_keeps_the_hold_and_it_still_ends_after_a_day() {
    let (mut device, shelf, _) = with_a_lost_deletion();
    let back = NOW - 5 * DAY;
    for at in [back, back + ROUND, back + DAY] {
        assert_eq!(round_at(&mut device, &shelf, at), (true, vec![]));
        assert!(device.state.waits_for_lost_files());
    }
    let (done, applied) = round_at(&mut device, &shelf, back + DAY + 1);
    assert_eq!((done, applied.len()), (true, 1));
    assert!(!device.state.waits_for_lost_files());
}

#[test]
fn a_backlog_that_is_interrupted_again_and_again_is_read_at_once() {
    let files = files();
    let whole = round_at(&mut joined(), &Shelf::whole(&files), NOW).1;
    let order = order_of(&Device::new(), &files);
    for parts in splits(&order) {
        let shelf = split_into(&files, &parts);
        shelf.never_twice.set(true);
        let mut device = joined();
        for round in 0..MOST_INTERRUPTIONS {
            let at = NOW + ROUND * Millis::from(round);
            assert_eq!(round_at(&mut device, &shelf, at), (false, vec![]));
            assert!(device.state.records.is_empty());
        }
        let at = NOW + ROUND * Millis::from(MOST_INTERRUPTIONS);
        assert_eq!(round_at(&mut device, &shelf, at), (true, whole.clone()));
        assert!(!device.state.waits_for_lost_files());
    }
}
