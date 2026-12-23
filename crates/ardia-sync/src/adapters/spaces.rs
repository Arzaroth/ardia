use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, FileKind, ScopeState, pull_settled,
};
use ardia_state::sync_engine::{IndexMap, IndexSet};
use ardia_state::{BrowserState, ProfileId};
use ardia_sync_protocol::spaces::{COMPUTER, COMPUTER_SPACES, DELETED, HELD, OTHER_COMPUTERS};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{CycleContext, DEVICE, record_id};

const LEDGER: &str = "spaces";
const SHARED_ID_COUNTS_FOR: i64 = 90 * 24 * 60 * 60 * 1000;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Ledger {
    id: String,
    machine: Option<String>,
    shared_id: Option<(String, i64)>,
    has: IndexMap<String, BTreeSet<String>>,
    deleted: Map<String, Value>,
}

impl Ledger {
    fn of(doc: &SyncDoc) -> Self {
        let saved = doc.extra.get(LEDGER).cloned().unwrap_or_default();
        serde_json::from_value(saved).unwrap_or_default()
    }

    fn save(&self, doc: &mut SyncDoc) {
        doc.extra.insert(LEDGER.to_owned(), json!(self));
    }

    fn holds(&self, space: &str) -> bool {
        self.has.values().any(|spaces| spaces.contains(space))
    }
}

pub fn computer_id(doc: &SyncDoc) -> String {
    Ledger::of(doc).id
}

pub fn copied_from_elsewhere(doc: &SyncDoc, machine: &Option<String>) -> bool {
    let made_on = Ledger::of(doc).machine;
    made_on.is_some() && machine.is_some() && made_on != *machine
}

pub fn note_spaces(doc: &mut SyncDoc, state: &BrowserState, machine: &Option<String>, now: i64) {
    let mut ledger = Ledger::of(doc);
    if ledger.id.is_empty() || copied_from_elsewhere(doc, machine) {
        ledger.id = uuid::Uuid::new_v4().simple().to_string();
        ledger.deleted.clear();
    }
    ledger.machine = machine.clone().or(ledger.machine);
    ledger.shared_id = ledger
        .shared_id
        .filter(|(_, seen)| now.saturating_sub(*seen) < SHARED_ID_COUNTS_FOR);
    for (profile, link) in &doc.profiles {
        if state
            .profiles
            .contains_key(&ProfileId::new(profile.as_str()))
        {
            ledger.deleted.shift_remove(&link.sync_id);
        }
        if !ledger.deleted.contains_key(&link.sync_id) {
            let spaces = ledger.has.entry(profile.clone()).or_default();
            spaces.insert(link.sync_id.clone());
        }
    }
    let gone = |id: &String| !state.profiles.contains_key(&ProfileId::new(id.as_str()));
    for profile in state.sync_deleted().into_iter().filter(gone) {
        for space in ledger.has.shift_remove(&profile).unwrap_or_default() {
            if !ledger.holds(&space) {
                ledger.deleted.insert(space, json!(now));
            }
        }
    }
    ledger.save(doc);
}

struct OwnLogs {
    ids: BTreeSet<String>,
    written: u64,
}

impl OwnLogs {
    fn of(state: &ScopeState, device: &str) -> Self {
        let own = state.files.iter().filter(|(_, file)| file.d == device);
        OwnLogs {
            ids: own.map(|(id, _)| id.clone()).collect(),
            written: state.written_seq(),
        }
    }

    fn joined_by_another_computer(&self, state: &ScopeState, device: &str) -> bool {
        let mut written_at = BTreeMap::new();
        state.files.iter().any(|(id, file)| {
            let seq = file.s.unwrap_or(0);
            file.d == device
                && file.k == FileKind::Log
                && !self.ids.contains(id)
                && (seq <= self.written
                    || seq > state.seq
                    || *written_at.entry(seq).or_insert(file.at) != file.at)
        })
    }
}

pub struct ComputerSpacesAdapter {
    mine: String,
    records: IndexMap<String, Value>,
    device: String,
    doc: Arc<Mutex<SyncDoc>>,
    before_pull: Option<OwnLogs>,
}

impl ComputerSpacesAdapter {
    pub fn new(cx: &CycleContext) -> Self {
        let doc = cx.doc.lock();
        let ledger = Ledger::of(&doc);
        let mine = format!("{COMPUTER_SPACES}{}", ledger.id);
        let accounted_for = json!({ HELD: [], OTHER_COMPUTERS: [] });
        let mut records = IndexMap::new();
        for (key, device) in cx.app_records.iter() {
            if key.starts_with(DEVICE) && !device.v.is_null() {
                let says = device.v["k"] == "phone"
                    || device.v[COMPUTER].as_str().is_some_and(|id| {
                        let said = format!("{COMPUTER_SPACES}{id}");
                        said == mine || cx.app_records.contains_key(&said)
                    });
                let stand_in = if says {
                    accounted_for.clone()
                } else {
                    json!({})
                };
                records.insert(
                    format!("{COMPUTER_SPACES}{}", record_id(DEVICE, key)),
                    stand_in,
                );
            }
        }
        records.insert(format!("{COMPUTER_SPACES}{}", cx.device_id), accounted_for);
        let others: BTreeSet<&str> = cx
            .app_records
            .keys()
            .chain(records.keys())
            .filter(|key| key.starts_with(COMPUTER_SPACES) && **key != mine)
            .map(|key| record_id(COMPUTER_SPACES, key))
            .collect();
        let mut own = json!({ DELETED: ledger.deleted, OTHER_COMPUTERS: others });
        let shares_id = ledger
            .shared_id
            .is_some_and(|(device, _)| device == cx.device_id);
        if !doc.joining && !shares_id {
            own[HELD] = json!(ledger.has.values().flatten().collect::<BTreeSet<_>>());
        }
        records.insert(mine.clone(), own);
        ComputerSpacesAdapter {
            mine,
            records,
            device: cx.device_id.clone(),
            doc: cx.doc.clone(),
            before_pull: None,
        }
    }
}

impl Adapter for ComputerSpacesAdapter {
    fn prefix(&self) -> &str {
        COMPUTER_SPACES
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let Some(before_pull) = &self.before_pull else {
            self.before_pull = Some(OwnLogs::of(cx.state(), &self.device));
            return None;
        };
        let own = &mut self.records[&self.mine];
        if before_pull.joined_by_another_computer(cx.state(), &self.device) {
            own.as_object_mut()?.remove(HELD);
            let mut doc = self.doc.lock();
            let mut ledger = Ledger::of(&doc);
            ledger.shared_id = Some((self.device.clone(), cx.now));
            ledger.save(&mut doc);
        }
        let mut records = self.records.clone();
        let own = &mut records[&self.mine];
        let said = cx.remote(&self.mine);
        let settled = pull_settled(cx.state());
        if !settled {
            own[DELETED] = said?[DELETED].clone();
        }
        let listed = said.and_then(|said| said[HELD].as_array());
        for space in listed.into_iter().flatten().filter_map(Value::as_str) {
            if own[DELETED].get(space).is_none()
                && let Some(held) = own[HELD].as_array_mut()
                && !held.iter().any(|known| known == space)
            {
                held.push(json!(space));
            }
        }
        if !settled {
            records.retain(|key, _| *key == self.mine);
        }
        Some(Extraction::of(records).ignoring(|_| true))
    }

    fn apply(
        &mut self,
        _visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _records: &ApplyRecords,
    ) -> bool {
        true
    }
}
