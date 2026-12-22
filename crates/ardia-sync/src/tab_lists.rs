use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::scope::ScopeState;
use ardia_state::sync_engine::{IndexMap, IndexSet, hlc_wall};
use ardia_state::{BrowserState, Millis, ProfileId};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::adapters::CycleContext;
use crate::adapters::pinned::open_tabs::{
    OPEN_TAB, OPEN_TABS_ON, cleaned_up_here, newly_cleaned_up, open_tabs_on,
};
use crate::store::migrate::patch_value;
use crate::{AFTER_EDIT_MS, SyncEngine};

pub const CLOSES: &str = "tabCloses";
pub const CLEANED: &str = "tabsCleaned";
pub const LISTS: [&str; 2] = [CLOSES, CLEANED];
const UNDO_ELSEWHERE_MS: Millis = 24 * 60 * 60 * 1000;

type Cleaned = IndexMap<String, IndexSet<String>>;

pub fn keep_live(live: &SyncDoc, meta: &mut SyncDoc) {
    for name in LISTS {
        carry(name, live, meta);
    }
}

pub fn carry(name: &str, from: &SyncDoc, into: &mut SyncDoc) {
    if let Some(list) = from.extra.get(name) {
        into.extra.insert(name.to_owned(), list.clone());
    }
}

pub fn replay(
    name: &str,
    baseline: &SyncDoc,
    local: &SyncDoc,
    migrated: &SyncDoc,
) -> Result<Option<Value>, String> {
    let queue = |doc: &SyncDoc| {
        doc.extra.get(name).map_or_else(Map::new, |value| {
            Map::from_iter([(name.to_owned(), value.clone())])
        })
    };
    let mut result = queue(migrated);
    patch_value(
        &mut result,
        &queue(baseline),
        &queue(local),
        &mut Vec::new(),
    )?;
    Ok(result.shift_remove(name))
}

pub fn carry_deferred(
    baseline: &SyncDoc,
    live: &mut SyncDoc,
    saved: &SyncDoc,
) -> Result<(), String> {
    let closes = replay(CLOSES, baseline, live, saved)?;
    let cleaned = replay(CLEANED, baseline, live, saved)?;
    for (name, list) in [(CLOSES, closes), (CLEANED, cleaned)] {
        match list {
            Some(list) => live.extra.insert(name.to_owned(), list),
            None => live.extra.shift_remove(name),
        };
    }
    Ok(())
}

fn cleaned(doc: &SyncDoc) -> Cleaned {
    let keys = |list: &Value| {
        let keys = list.as_array().into_iter().flatten();
        keys.filter_map(|key| key.as_str().map(str::to_owned))
            .collect()
    };
    let profiles = doc.extra.get(CLEANED).and_then(Value::as_object);
    profiles
        .into_iter()
        .flatten()
        .map(|(profile, list)| (profile.clone(), keys(list)))
        .collect()
}

fn save_cleaned(doc: &mut SyncDoc, was: &Cleaned, now: &Cleaned) -> bool {
    if now == was {
        return false;
    }
    let lists: Map<String, Value> = now
        .iter()
        .map(|(profile, keys)| (profile.clone(), json!(keys)))
        .collect();
    doc.extra.insert(CLEANED.to_owned(), Value::Object(lists));
    true
}

pub fn note(doc: &Mutex<SyncDoc>, prev: &BrowserState, next: &BrowserState) -> bool {
    let cleaned_up = newly_cleaned_up(prev, next);
    let left_recently_cleaned = newly_cleaned_up(next, prev);
    if cleaned_up.is_empty() && left_recently_cleaned.is_empty() {
        return false;
    }
    let mut doc = doc.lock();
    let was = cleaned(&doc);
    let mut now = was.clone();
    for (profile, key) in cleaned_up {
        if doc.profiles.contains_key(profile.as_str()) {
            now.entry(profile.to_string()).or_default().insert(key);
        }
    }
    for (profile, key) in left_recently_cleaned {
        let Some(keys) = now.get_mut(profile.as_str()) else {
            continue;
        };
        let mut tabs = next.tabs.values();
        if tabs.any(|t| t.profile_id == profile && t.pin_key() == key) {
            keys.shift_remove(&key);
        }
    }
    save_cleaned(&mut doc, &was, &now)
}

fn really_closed(state: &ScopeState, key: &str, now: Millis) -> bool {
    let (Some(on), Some(tab)) = (
        state.records.get(OPEN_TABS_ON),
        state.records.get(&format!("{OPEN_TAB}{key}")),
    ) else {
        return false;
    };
    tab.v.is_null()
        && open_tabs_on(Some(&on.v)) == Some(true)
        && tab.h > on.h
        && now - hlc_wall(&tab.h) >= UNDO_ELSEWHERE_MS
}

#[derive(Default)]
struct AgedOutRead(HashSet<ProfileId>);

fn aged_out_unread(cx: &CycleContext, profile: &ProfileId) -> bool {
    let mut memory = cx.memory.lock();
    let read = memory.slot::<AgedOutRead>("aged-out-cleaned-tabs");
    read.0.insert(profile.clone())
}

pub fn settle(
    cx: &CycleContext,
    profile: &ProfileId,
    state: &ScopeState,
    tabs_sync: bool,
    at: Millis,
) {
    let reads_aged_out = aged_out_unread(cx, profile);
    let mut doc = cx.doc.lock();
    let s = cx.host.state();
    let was = cleaned(&doc);
    let mut now = was.clone();
    now.retain(|id, _| s.profiles.contains_key(id.as_str()));
    let mut keys = now.shift_remove(profile.as_str()).unwrap_or_default();
    keys.extend(cleaned_up_here(&s, profile));
    if reads_aged_out {
        let aged_out = s.closed.aged_out.iter().filter(|(p, _)| p == profile);
        keys.extend(aged_out.map(|(_, key)| key.clone()));
    }
    if !keys.is_empty() {
        for tab in s.tabs.values().filter(|t| t.profile_id == *profile) {
            keys.shift_remove(tab.pin_key());
        }
        let parked = s.persisted.parked_pins.get(profile);
        for pin in parked.into_iter().flat_map(|parked| &parked.tabs) {
            keys.shift_remove(&pin.id);
        }
        keys.retain(|key| {
            let may_have_a_record = tabs_sync
                || !state.joined
                || state.records.contains_key(&format!("{OPEN_TAB}{key}"));
            may_have_a_record && !really_closed(state, key, at)
        });
    }
    if !keys.is_empty() || was.contains_key(profile.as_str()) {
        now.insert(profile.to_string(), keys);
    }
    save_cleaned(&mut doc, &was, &now);
}

pub fn kept_away(cx: &CycleContext, profile: &ProfileId) -> HashSet<String> {
    let lists = cleaned(&cx.doc.lock());
    let keys = lists.get(profile.as_str());
    keys.into_iter().flatten().cloned().collect()
}

impl SyncEngine {
    pub fn note_cleaned_tabs(&self, prev: &BrowserState, next: &BrowserState) {
        if !self.quitting.load(Ordering::Acquire) && note(&self.doc, prev, next) {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }
}
