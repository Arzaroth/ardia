#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{Actor, Entry, Folder, ReplayHost, START};
use ardia_mobile_sync::companion::{Companion, CycleInput, CycleOutput, DeletedSpace, LoadInput};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

const PHONE: &str = "phoneaaaaaaaaaaaaaaaaaaaaa";
const DESK: &str = "deskaaaaaaaaaaaaaaaaaaaaaa";
const LAPTOP: &str = "laptopaaaaaaaaaaaaaaaaaaaa";
const TOWER: &str = "toweraaaaaaaaaaaaaaaaaaaaa";
const HOME: &str = "homeaaaaaaaaaaaaaaaaaaaaaa";
const WORK: &str = "workaaaaaaaaaaaaaaaaaaaaaa";
const WORK_PAGE: &str = "https://work-secret.example/";

fn stamp(tick: usize, device: &str) -> String {
    format!("0muorpc{tick:02}.0000.{device}")
}

fn log(device: &str, seq: usize, tick: usize, values: &[(String, Value)]) -> String {
    let ops: Vec<Value> = values
        .iter()
        .map(|(k, v)| json!({ "k": k, "h": stamp(tick, device), "v": v }))
        .collect();
    json!({ "v": 1, "kind": "log", "device": device, "seq": seq, "at": START, "ops": ops })
        .to_string()
}

fn device(id: &str, value: Value) -> (String, Value) {
    (format!("dev:{id}"), value)
}

fn current(id: &str) -> (String, Value) {
    device(id, json!({ "n": "Computer", "k": "mac", "c": id }))
}

fn has(id: &str, spaces: &[&str]) -> (String, Value) {
    said(id, spaces, None, &[])
}

fn said(id: &str, held: &[&str], deleted_at: Option<u32>, others: &[&str]) -> (String, Value) {
    let deleted = deleted_at.map_or(json!({}), |at| json!({ WORK: at }));
    (
        format!("spaces:{id}"),
        json!({ "h": held, "g": deleted, "o": others }),
    )
}

fn space(id: &str, default: bool) -> (String, Value) {
    let mut record = json!({ "n": id, "c": "blue", "i": null });
    if default {
        record["d"] = Value::Bool(true);
    }
    (format!("prof:{id}"), record)
}

struct Phone {
    folder: Rc<RefCell<Folder>>,
    actor: Rc<RefCell<Actor>>,
    companion: Companion,
    now: i64,
}

impl Phone {
    fn new() -> Self {
        let mut phone = Phone {
            folder: Rc::new(RefCell::new(Folder {
                chain: true,
                now: START,
                ..Folder::default()
            })),
            actor: Rc::new(RefCell::new(Actor::default())),
            companion: Companion::new(),
            now: START + 1000,
        };
        let fresh = json!({ "device": PHONE, "fresh": true });
        phone.load(&fresh);
        phone
    }

    fn host(&self) -> ReplayHost {
        ReplayHost {
            folder: Rc::clone(&self.folder),
            actor: Rc::clone(&self.actor),
            fail_write: None,
            fail_save: false,
        }
    }

    fn load(&mut self, input: &Value) {
        let input: LoadInput = serde_json::from_value(input.clone()).unwrap();
        let host = self.host();
        self.companion.load(input, &host, self.now).unwrap();
    }

    fn restart(&mut self) {
        let state: Value = {
            let actor = self.actor.borrow();
            serde_json::from_str(actor.state_json.as_ref().unwrap()).unwrap()
        };
        self.companion = Companion::new();
        self.load(&json!({ "device": PHONE, "state": state }));
    }

    fn receive(&self, payload: &str) {
        self.folder.borrow_mut().add("app", payload);
    }

    fn receive_damaged(&self) {
        let mut folder = self.folder.borrow_mut();
        let entry = Entry {
            payload: String::new(),
            partial: true,
        };
        let app = folder.scopes.entry("app".to_owned()).or_default();
        app.insert("damagedaaaaaaaaaaaaaaaaaaa".to_owned(), entry);
    }

    fn cycle(&mut self) -> CycleOutput {
        self.now += 1000;
        #[expect(clippy::cast_precision_loss, reason = "test times are small")]
        let input: CycleInput = serde_json::from_value(json!({
            "name": "iPhone",
            "tabs": [{ "u": WORK_PAGE, "t": "Work", "at": self.now as f64, "p": WORK }],
            "visits": [{ "u": WORK_PAGE, "t": "Work", "vt": [START as f64], "p": WORK }],
        }))
        .unwrap();
        let host = self.host();
        self.companion.cycle(&input, &host, self.now).unwrap()
    }

    fn lists_work(&mut self) -> bool {
        let view = self.companion.view().unwrap();
        view.profiles.iter().any(|p| p.sync_id == WORK)
    }

    fn told_home_about_work(&self) -> bool {
        let folder = self.folder.borrow();
        folder
            .entries()
            .iter()
            .any(|((scope, _), entry)| scope.contains(HOME) && entry.payload.contains(WORK_PAGE))
    }
}

fn wanted(deletions: &[(&str, u32)]) -> Vec<DeletedSpace> {
    let record = deletions
        .iter()
        .map(|(id, at)| format!("spaces:{id}={at};"))
        .collect::<Vec<String>>()
        .concat();
    vec![DeletedSpace {
        space_id: WORK.to_owned(),
        record,
        fallback: Some(HOME.to_owned()),
    }]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Other {
    NeverSeen,
    HasIt,
    HasNot,
    TooOldToSay,
    WentBackToAnOldVersion,
    StillJoining,
    LeftWithIt,
    LeftWithoutIt,
    ForgottenWithIt,
    LeftOnAnOldVersion,
    LeftBeforeAnyUpdate,
    PhoneThatLeft,
}

const OTHERS: [Other; 12] = [
    Other::NeverSeen,
    Other::HasIt,
    Other::HasNot,
    Other::TooOldToSay,
    Other::WentBackToAnOldVersion,
    Other::StillJoining,
    Other::LeftWithIt,
    Other::LeftWithoutIt,
    Other::ForgottenWithIt,
    Other::LeftOnAnOldVersion,
    Other::LeftBeforeAnyUpdate,
    Other::PhoneThatLeft,
];

impl Other {
    fn records(self, id: &str) -> Vec<(String, Value)> {
        let old = device(id, json!({ "n": "Old", "k": "mac", "o": [HOME] }));
        let left = device(id, Value::Null);
        match self {
            Self::NeverSeen => Vec::new(),
            Self::HasIt => vec![current(id), has(id, &[HOME, WORK])],
            Self::HasNot => vec![current(id), has(id, &[HOME])],
            Self::TooOldToSay => vec![old],
            Self::WentBackToAnOldVersion => vec![old, has(id, &[HOME])],
            Self::StillJoining => vec![
                current(id),
                (format!("spaces:{id}"), json!({ "g": {}, "o": [] })),
            ],
            Self::LeftWithIt => vec![left, has(id, &[HOME, WORK])],
            Self::LeftWithoutIt => vec![left, has(id, &[HOME])],
            Self::ForgottenWithIt => vec![has(id, &[HOME, WORK])],
            Self::LeftOnAnOldVersion => vec![left, (format!("spaces:{id}"), json!({}))],
            Self::LeftBeforeAnyUpdate => vec![left],
            Self::PhoneThatLeft => vec![left, has(id, &[])],
        }
    }

    fn surely_without(self) -> bool {
        matches!(
            self,
            Self::NeverSeen | Self::HasNot | Self::LeftWithoutIt | Self::PhoneThatLeft
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    Nothing,
    Deleted,
    HasItAgain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Arrived {
    Everything,
    OneFileUnreadable,
    OneFileMissing,
    OneComputerMissing,
}

#[test]
fn a_space_is_deleted_only_when_a_computer_said_so_and_every_other_one_surely_lacks_it() {
    let mut accepted = 0;
    for laptop in OTHERS {
        for tower in OTHERS {
            for desk in [Said::Nothing, Said::Deleted, Said::HasItAgain] {
                for arrived in [
                    Arrived::Everything,
                    Arrived::OneFileUnreadable,
                    Arrived::OneFileMissing,
                    Arrived::OneComputerMissing,
                ] {
                    let mut phone = Phone::new();
                    let others: &[&str] = match arrived {
                        Arrived::OneComputerMissing => &["notarrivedaaaaaaaaaaaaaaaa"],
                        _ => &[],
                    };
                    let mut values = vec![space(HOME, true), space(WORK, false), current(DESK)];
                    values.push(match desk {
                        Said::Nothing => said(DESK, &[HOME], None, others),
                        Said::Deleted => said(DESK, &[HOME], Some(10), others),
                        Said::HasItAgain => said(DESK, &[HOME, WORK], Some(10), others),
                    });
                    values.extend(laptop.records(LAPTOP));
                    values.extend(tower.records(TOWER));
                    phone.receive(&log(DESK, 1, 10, &values));
                    match arrived {
                        Arrived::OneFileUnreadable => phone.receive_damaged(),
                        Arrived::OneFileMissing => {
                            phone.receive(&log(DESK, 3, 12, &[space(HOME, true)]));
                        }
                        Arrived::Everything | Arrived::OneComputerMissing => {}
                    }
                    let out = phone.cycle();
                    let case = format!("{laptop:?} {tower:?} {desk:?} {arrived:?}");
                    let should = desk == Said::Deleted
                        && arrived == Arrived::Everything
                        && laptop.surely_without()
                        && tower.surely_without();
                    let expected = if should {
                        wanted(&[(DESK, 10)])
                    } else {
                        Vec::new()
                    };
                    assert_eq!(out.deleted_spaces, expected, "{case}");
                    assert_eq!(phone.lists_work(), !should, "{case}");
                    assert!(!phone.told_home_about_work(), "{case}");
                    accepted += usize::from(should);
                }
            }
        }
    }
    assert_eq!(accepted, 16);
}

fn orders(of: usize) -> Vec<Vec<usize>> {
    if of == 0 {
        return vec![Vec::new()];
    }
    orders(of - 1)
        .into_iter()
        .flat_map(|order| {
            (0..of).map(move |at| {
                let mut order = order.clone();
                order.insert(at, of - 1);
                order
            })
        })
        .collect()
}

#[test]
fn nothing_is_deleted_in_any_order_of_arrival_until_the_last_computer_deleted_it_too() {
    let both = [HOME, WORK];
    let files = [
        log(
            DESK,
            1,
            10,
            &[
                space(HOME, true),
                space(WORK, false),
                current(DESK),
                has(DESK, &both),
            ],
        ),
        log(DESK, 2, 20, &[said(DESK, &[HOME], Some(20), &[LAPTOP])]),
        log(LAPTOP, 1, 11, &[current(LAPTOP), has(LAPTOP, &both)]),
        log(LAPTOP, 2, 21, &[said(LAPTOP, &both, None, &[DESK])]),
        log(LAPTOP, 3, 30, &[said(LAPTOP, &[HOME], Some(30), &[DESK])]),
    ];
    for order in orders(files.len()) {
        for restarts in [false, true] {
            let mut phone = Phone::new();
            for (arrived, file) in order.iter().enumerate() {
                phone.receive(&files[*file]);
                phone.receive(&files[*file]);
                let out = phone.cycle();
                if restarts {
                    phone.restart();
                }
                let expected = if arrived + 1 == files.len() {
                    wanted(&[(DESK, 20), (LAPTOP, 30)])
                } else {
                    Vec::new()
                };
                assert_eq!(out.deleted_spaces, expected, "{order:?} {arrived}");
                assert!(!phone.told_home_about_work(), "{order:?} {arrived}");
            }
            assert!(!phone.lists_work());
        }
    }
}

fn phone_told_of_the_deletion() -> Phone {
    let phone = Phone::new();
    let values = [
        space(HOME, true),
        space(WORK, false),
        current(DESK),
        said(DESK, &[HOME], Some(10), &[]),
    ];
    phone.receive(&log(DESK, 1, 10, &values));
    phone
}

#[test]
fn a_deletion_is_repeated_until_it_is_done_and_then_stays_done() {
    let mut phone = phone_told_of_the_deletion();
    let deleted = wanted(&[(DESK, 10)]);
    for _ in 0..2 {
        assert_eq!(phone.cycle().deleted_spaces, deleted);
        phone.restart();
    }
    phone.folder.borrow_mut().chain = false;
    assert_eq!(phone.cycle().deleted_spaces, deleted);
    phone.folder.borrow_mut().chain = true;
    phone.companion.space_cleared(&deleted[0]);
    let joining = [
        current(LAPTOP),
        (format!("spaces:{LAPTOP}"), json!({ "g": {}, "o": [] })),
        device(TOWER, json!({ "n": "Old", "k": "mac" })),
    ];
    let news = [
        log(LAPTOP, 1, 20, &joining),
        log(LAPTOP, 2, 21, &[has(LAPTOP, &[HOME])]),
        log(DESK, 2, 22, &[device(DESK, Value::Null)]),
    ];
    for file in news {
        phone.receive(&file);
        assert_eq!(phone.cycle().deleted_spaces, Vec::new());
        assert!(!phone.lists_work());
        phone.restart();
    }
}

#[test]
fn a_space_that_comes_back_is_listed_again_and_can_be_deleted_again() {
    let mut phone = phone_told_of_the_deletion();
    let first = phone.cycle().deleted_spaces;
    phone.companion.space_cleared(&first[0]);
    let added = [current(LAPTOP), has(LAPTOP, &[HOME, WORK])];
    phone.receive(&log(LAPTOP, 1, 20, &added));
    assert_eq!(phone.cycle().deleted_spaces, Vec::new());
    assert!(phone.lists_work());
    let deleted = said(LAPTOP, &[HOME], Some(30), &[DESK]);
    phone.receive(&log(LAPTOP, 2, 30, &[deleted]));
    let again = wanted(&[(DESK, 10), (LAPTOP, 30)]);
    assert_eq!(phone.cycle().deleted_spaces, again);
}

#[test]
fn removing_a_space_from_sync_or_deleting_the_only_one_deletes_nothing() {
    let removed = [
        space(HOME, true),
        (format!("prof:{WORK}"), Value::Null),
        current(DESK),
        has(DESK, &[HOME]),
    ];
    let only_one = [
        space(WORK, true),
        (format!("prof:{HOME}"), Value::Null),
        current(DESK),
        said(DESK, &[], Some(10), &[]),
    ];
    for (values, listed) in [(removed, false), (only_one, true)] {
        let mut phone = Phone::new();
        phone.receive(&log(DESK, 1, 10, &values));
        assert_eq!(phone.cycle().deleted_spaces, Vec::new());
        assert_eq!(phone.lists_work(), listed);
    }
}
