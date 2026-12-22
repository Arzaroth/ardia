use std::collections::HashMap;

use ardia_engine::{EngineResult, Services};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{StorageItems, clear_epoch, now_ms, save_soon, with_ledger};
use crate::coordinator::AppCoordinator;

pub(super) const MARK_ORIGIN: &str = "https://ardia-save.invalid";
pub(super) const MARK_KEY: &str = "ardia-save";
const STORAGE_LOST: &str = "site_data_chromium_storage_lost";

static SETTLED: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

#[cfg(test)]
thread_local! {
    static ASSUMED_INTACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn assume_storage_intact(on: bool) {
    ASSUMED_INTACT.set(on);
}

#[cfg(test)]
fn assumed_intact() -> bool {
    ASSUMED_INTACT.get()
}

#[cfg(not(test))]
fn assumed_intact() -> bool {
    false
}

pub(super) fn parse_items(value: &Value) -> Option<StorageItems> {
    let list = value
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())?;
    Some(
        list.iter()
            .filter_map(|pair| {
                let pair = pair.as_array()?;
                Some((
                    pair.first()?.as_str()?.to_owned(),
                    pair.get(1)?.as_str()?.to_owned(),
                ))
            })
            .collect(),
    )
}

fn mark_in(reply: EngineResult<Value>) -> Option<Option<String>> {
    let items = reply.ok().as_ref().and_then(parse_items)?;
    let mark = items.into_iter().find(|(key, _)| key == MARK_KEY);
    Some(mark.map(|(_, value)| value))
}

fn settled(profile: &str) -> bool {
    let epoch = clear_epoch(profile);
    SETTLED
        .lock()
        .as_ref()
        .is_some_and(|settled| settled.get(profile) == Some(&epoch))
}

impl AppCoordinator {
    pub(super) async fn settle_chromium_storage(&self, profile: &str) -> bool {
        if assumed_intact() || settled(profile) {
            return true;
        }
        let data_dir = self.config().data_dir.clone();
        let known = with_ledger(data_dir.as_deref(), |ledger| {
            ledger
                .get(profile)
                .and_then(|entry| entry.chromium_storage_mark.clone())
        });
        let (Some(engine), Some(dir)) = (self.engine(), self.profile_dir_of(profile)) else {
            return false;
        };
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .read_storage(MARK_ORIGIN)
            .await;
        let Some(found) = mark_in(reply) else {
            return false;
        };
        if known.is_some() && known == found {
            let epoch = clear_epoch(profile);
            SETTLED
                .lock()
                .get_or_insert_default()
                .insert(profile.to_owned(), epoch);
            return true;
        }
        if known.is_some() && found.is_none() {
            ardia_telemetry::counts::count(STORAGE_LOST);
            log::warn!(
                "Chromium's page storage was empty at the start, so nothing in it counts as removed"
            );
        }
        with_ledger(data_dir.as_deref(), |ledger| {
            if let Some(entry) = ledger.get_mut(profile) {
                entry.storage.clear();
            }
        });
        self.renew_chromium_mark(profile).await
    }

    pub(super) async fn renew_chromium_mark(&self, profile: &str) -> bool {
        if assumed_intact() {
            return true;
        }
        let (Some(engine), Some(dir)) = (self.engine(), self.profile_dir_of(profile)) else {
            return false;
        };
        let epoch = clear_epoch(profile);
        let mark = format!("{:.0}", now_ms() * 1000.0);
        let written = Services::new(engine.as_ref(), &dir)
            .sites()
            .write_storage(MARK_ORIGIN, json!([[MARK_KEY, mark]]), &[])
            .await
            .ok()
            .and_then(|reply| reply.get("written").and_then(Value::as_u64))
            == Some(1);
        if clear_epoch(profile) != epoch {
            return false;
        }
        let data_dir = self.config().data_dir.clone();
        with_ledger(data_dir.as_deref(), |ledger| {
            ledger
                .entry(profile.to_owned())
                .or_default()
                .chromium_storage_mark = written.then_some(mark);
        });
        save_soon();
        if written {
            SETTLED
                .lock()
                .get_or_insert_default()
                .insert(profile.to_owned(), epoch);
        }
        written
    }
}
