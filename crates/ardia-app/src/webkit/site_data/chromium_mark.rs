use ardia_engine::{EngineResult, Services};
use serde_json::{Value, json};

use super::{StorageItems, clear_epoch, enter_storage_write_lane, now_ms, save_soon, with_ledger};
use crate::coordinator::AppCoordinator;

pub(super) const MARK_ORIGIN: &str = "https://ardia-save.invalid";
pub(super) const MARK_KEY: &str = "ardia-save";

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

#[derive(PartialEq)]
enum Mark {
    Unreadable,
    Missing,
    Found(String),
}

impl Mark {
    fn read(reply: EngineResult<Value>) -> Self {
        let Some(items) = reply.ok().as_ref().and_then(parse_items) else {
            return Self::Unreadable;
        };
        items
            .into_iter()
            .find(|(key, _)| key == MARK_KEY)
            .map_or(Self::Missing, |(_, value)| Self::Found(value))
    }
}

impl AppCoordinator {
    fn chromium_storage_checked(&self, profile: &str) -> bool {
        let epoch = clear_epoch(profile);
        let bridge = self.bridge.lock();
        bridge.webkit.checked_chromium_storage.get(profile) == Some(&epoch)
    }

    fn note_chromium_storage_checked(&self, profile: &str, epoch: u64) {
        let mut bridge = self.bridge.lock();
        let checked = &mut bridge.webkit.checked_chromium_storage;
        checked.insert(profile.to_owned(), epoch);
    }

    pub(super) async fn settle_chromium_storage(&self, profile: &str) -> bool {
        if assumed_intact() || self.chromium_storage_checked(profile) {
            return true;
        }
        let _turn = enter_storage_write_lane(profile, MARK_ORIGIN).await;
        if self.chromium_storage_checked(profile) {
            return true;
        }
        let epoch = clear_epoch(profile);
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
        let found = Mark::read(reply);
        if found == Mark::Unreadable || clear_epoch(profile) != epoch {
            return false;
        }
        if known.clone().map(Mark::Found).as_ref() == Some(&found) {
            self.note_chromium_storage_checked(profile, epoch);
            return true;
        }
        if known.is_some() && found == Mark::Missing {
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
            self.note_chromium_storage_checked(profile, epoch);
        }
        written
    }
}
