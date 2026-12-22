use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ardia_state::closed::{CleanedUp, ClosedTab};
use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::scope::ScopeState;
use ardia_state::sync_engine::{IndexMap, hlc_wall};
use ardia_state::{BrowserState, Millis, ProfileId};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::adapters::CycleContext;
use crate::adapters::pinned::open_tabs::{OPEN_TAB, OPEN_TABS_ON, open_tabs_on};
use crate::commits::DocOp;
use crate::store::migrate::patch_value;
use crate::{AFTER_EDIT_MS, SyncEngine};

pub const CLOSES: &str = "tabCloses";
pub const CLEANED: &str = "tabsCleaned";
const LISTS: [&str; 2] = [CLOSES, CLEANED];
const DAY_MS: Millis = 24 * 60 * 60 * 1000;
const JOINED_FOR_MS: Millis = 7 * DAY_MS;

type Times = IndexMap<String, Option<Millis>>;
type Cleaned = IndexMap<String, Times>;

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

fn times_in(field: Option<&Value>) -> Cleaned {
    let time = |at: &Value| at.as_i64().or_else(|| at.as_f64().map(|at| at as Millis));
    let keys = |list: &Value| -> Times {
        let untimed = list.as_array().into_iter().flatten();
        let untimed = untimed.filter_map(|key| Some((key.as_str()?.to_owned(), None)));
        let timed = list.as_object().into_iter().flatten();
        let timed = timed.map(|(key, at)| (key.clone(), time(at)));
        untimed.chain(timed).collect()
    };
    let profiles = field.and_then(Value::as_object).into_iter().flatten();
    profiles
        .map(|(profile, list)| (profile.clone(), keys(list)))
        .collect()
}

fn renew(keys: &mut Times, key: String, at: Option<Millis>) {
    let known = keys.entry(key).or_insert(at);
    *known = (*known).max(at);
}

pub fn merge_cleaned(saved: Option<&Value>, was: Option<&Value>, next: Option<&Value>) -> Value {
    let (was, next) = (times_in(was), times_in(next));
    let mut merged = times_in(saved);
    for (profile, keys) in &was {
        let still_there = next.get(profile);
        let Some(kept) = merged.get_mut(profile) else {
            continue;
        };
        for (key, at) in keys {
            let dropped = still_there.is_none_or(|keys| !keys.contains_key(key));
            if dropped && kept.get(key).is_some_and(|saved| saved <= at) {
                kept.shift_remove(key);
            }
        }
    }
    for (profile, keys) in next {
        let kept = merged.entry(profile).or_default();
        for (key, at) in keys {
            renew(kept, key, at);
        }
    }
    json!(merged)
}

fn edit_cleaned(doc: &mut SyncDoc, edit: impl FnOnce(&mut Cleaned)) -> bool {
    let was = times_in(doc.extra.get(CLEANED));
    let mut now = was.clone();
    edit(&mut now);
    let changed = now != was;
    if changed {
        doc.extra.insert(CLEANED.to_owned(), json!(now));
    }
    changed
}

pub fn remember(doc: &mut SyncDoc, cleaned_up: &[CleanedUp]) -> bool {
    let linked: HashSet<String> = doc.profiles.keys().cloned().collect();
    edit_cleaned(doc, |all| {
        for (profile, key, at) in cleaned_up {
            if linked.contains(profile.as_str()) {
                let keys = all.entry(profile.to_string()).or_default();
                renew(keys, key.clone(), Some(*at));
            }
        }
    })
}

pub fn added(prev: &BrowserState, next: &BrowserState) -> Vec<CleanedUp> {
    if Arc::ptr_eq(&prev.closed, &next.closed) {
        return Vec::new();
    }
    let before = prev.closed.cleaned_tabs.iter().map(|c| c.id.as_str());
    let before: HashSet<&str> = before.collect();
    let entries = next.closed.cleaned_tabs.iter();
    entries
        .filter(|c| !before.contains(c.id.as_str()))
        .filter_map(ClosedTab::cleaned_up)
        .collect()
}

fn open_here<'a>(s: &'a BrowserState, profile: &'a ProfileId) -> impl Iterator<Item = &'a str> {
    let tabs = s.tabs.values().filter(move |t| t.profile_id == *profile);
    let parked = s.persisted.parked_pins.get(profile).into_iter();
    let parked = parked.flat_map(|parked| &parked.tabs);
    tabs.map(|t| t.pin_key())
        .chain(parked.map(|pin| pin.id.as_str()))
}

pub fn cleaned_so_far(s: &BrowserState) -> Vec<CleanedUp> {
    let profiles = s.profiles.keys();
    let open: HashMap<&ProfileId, HashSet<&str>> = profiles
        .map(|profile| (profile, open_here(s, profile).collect()))
        .collect();
    let recent = s.closed.cleaned_tabs.iter();
    let recent = recent.filter_map(ClosedTab::cleaned_up);
    let all = s.closed.aged_out.iter().cloned().chain(recent);
    all.filter(|(profile, key, _)| {
        let open = open.get(profile);
        open.is_none_or(|open| !open.contains(key.as_str()))
    })
    .collect()
}

pub fn note(doc: &Mutex<SyncDoc>, prev: &BrowserState, next: &BrowserState) -> bool {
    let cleaned_up = added(prev, next);
    let left_recently_cleaned = added(next, prev);
    if cleaned_up.is_empty() && left_recently_cleaned.is_empty() {
        return false;
    }
    let mut doc = doc.lock();
    let remembered = remember(&mut doc, &cleaned_up);
    let restored = edit_cleaned(&mut doc, |all| {
        for (profile, key, _) in left_recently_cleaned {
            let mut tabs = next.tabs.values();
            if let Some(keys) = all.get_mut(profile.as_str())
                && tabs.any(|t| t.profile_id == profile && t.pin_key() == key)
            {
                keys.shift_remove(&key);
            }
        }
    });
    remembered || restored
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
        && now - hlc_wall(&tab.h) >= DAY_MS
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
    edit_cleaned(&mut doc, |all| {
        all.retain(|id, _| s.profiles.contains_key(id.as_str()));
        let listed = all.contains_key(profile.as_str());
        let mut keys = all.shift_remove(profile.as_str()).unwrap_or_default();
        let recent = s.closed.cleaned_tabs.iter();
        let recent = recent.filter_map(ClosedTab::cleaned_up);
        let aged_out = s.closed.aged_out.iter().filter(|_| reads_aged_out);
        for (owner, key, closed_at) in recent.chain(aged_out.cloned()) {
            if owner == *profile {
                renew(&mut keys, key, Some(closed_at));
            }
        }
        if !keys.is_empty() {
            for open in open_here(&s, profile) {
                keys.shift_remove(open);
            }
            keys.retain(|key, _| {
                let may_have_a_record = tabs_sync
                    || !state.joined
                    || state.records.contains_key(&format!("{OPEN_TAB}{key}"));
                may_have_a_record && !really_closed(state, key, at)
            });
        }
        if listed || !keys.is_empty() {
            all.insert(profile.to_string(), keys);
        }
    });
}

fn times_of(cx: &CycleContext, profile: &ProfileId) -> Times {
    let mut all = times_in(cx.doc.lock().extra.get(CLEANED));
    all.shift_remove(profile.as_str()).unwrap_or_default()
}

pub fn kept_away(cx: &CycleContext, profile: &ProfileId) -> HashSet<String> {
    times_of(cx, profile).into_keys().collect()
}

pub fn too_old_to_join(cx: &CycleContext, profile: &ProfileId, now: Millis) -> HashSet<String> {
    let times = times_of(cx, profile).into_iter();
    let lately = |at: Millis| (-DAY_MS..=JOINED_FOR_MS).contains(&now.saturating_sub(at));
    times
        .filter(|(_, at)| !at.is_some_and(lately))
        .map(|(key, _)| key)
        .collect()
}

impl SyncEngine {
    pub fn note_cleaned_tabs(&self, prev: &BrowserState, next: &BrowserState) {
        if !self.quitting.load(Ordering::Acquire) && note(&self.doc, prev, next) {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }

    pub fn drop_open_cleaned_tabs(&self) {
        let mut doc = self.doc.lock();
        let s = self.host.state();
        let dropped = edit_cleaned(&mut doc, |all| {
            for (profile, keys) in all.iter_mut() {
                for open in open_here(&s, &ProfileId::new(profile.as_str())) {
                    keys.shift_remove(open);
                }
            }
        });
        drop(doc);
        if dropped && !self.quitting.load(Ordering::Acquire) {
            self.schedule(Duration::from_millis(AFTER_EDIT_MS));
        }
    }

    pub(crate) fn remember_cleaned_so_far(&self) {
        let cleaned_up = cleaned_so_far(&self.host.state());
        let mut known = self.doc.lock().clone();
        if !remember(&mut known, &cleaned_up) {
            return;
        }
        let op: DocOp = Arc::new(move |doc: &mut SyncDoc| {
            remember(doc, &cleaned_up);
            true
        });
        if let Err(problem) = self.save_setting_alone(&op) {
            log::warn!("[sync] older cleaned tabs will be saved with the next change: {problem}");
            op(&mut self.doc.lock());
        }
    }
}
