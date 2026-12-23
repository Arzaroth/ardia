use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use futures::channel::oneshot;
use serde_json::Value;

use super::{
    ChromiumStore, StorageItems, UnsavedChange, clear_epoch, enter_storage_write_lane, now_ms,
    save_now, save_soon, with_ledger,
};
use crate::coordinator::AppCoordinator;

const STORE_LANE: &str = "chromium-page-storage";
pub(super) const CHROMIUM_SAVES_WITHIN: Duration = Duration::from_secs(60);

static THIS_RUN: LazyLock<String> =
    LazyLock::new(|| format!("{}-{:.0}", std::process::id(), now_ms()));

#[cfg(test)]
thread_local! {
    static STORE_FILE: std::cell::RefCell<Option<Option<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn pretend_store_file(file: Option<Option<&str>>) {
    STORE_FILE.replace(file.map(|file| file.map(str::to_owned)));
}

fn assumed_intact() -> bool {
    #[cfg(test)]
    let assumed = STORE_FILE.with_borrow(Option::is_none);
    #[cfg(not(test))]
    let assumed = false;
    assumed
}

pub(super) fn store_identity(lock: &Path) -> Option<String> {
    let file = std::fs::metadata(lock).ok()?;
    let born = file
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_micros();
    #[cfg(unix)]
    let number = std::os::unix::fs::MetadataExt::ino(&file);
    #[cfg(not(unix))]
    let number = 0;
    Some(format!("{number}-{born}"))
}

async fn current_store_file(lock: PathBuf) -> Option<String> {
    #[cfg(test)]
    if let Some(file) = STORE_FILE.with_borrow(Clone::clone) {
        return file;
    }
    let (tell, told) = oneshot::channel();
    crate::counted::utility_under(
        "ardia-page-storage-file",
        crate::counted::token(),
        move || {
            let _ = tell.send(store_identity(&lock));
        },
    )
    .ok()?;
    told.await.ok().flatten()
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

impl AppCoordinator {
    fn chromium_store_lock(&self, profile: &str) -> PathBuf {
        let data_dir = self.config().data_dir.clone().unwrap_or_default();
        data_dir
            .join("Chromium")
            .join(self.profile_dir_of(profile).unwrap_or_default())
            .join("Local Storage/leveldb/LOCK")
    }

    pub(super) async fn kept_page_storage(
        &self,
        profile: &str,
        read: &BTreeMap<String, Option<StorageItems>>,
    ) -> bool {
        if assumed_intact() || read.values().all(Option::is_none) {
            return true;
        }
        let _turn = enter_storage_write_lane(profile, STORE_LANE).await;
        let epoch = clear_epoch(profile);
        let Some(file) = current_store_file(self.chromium_store_lock(profile)).await else {
            return false;
        };
        if clear_epoch(profile) != epoch {
            return false;
        }
        let data_dir = self.config().data_dir.clone();
        let changed = with_ledger(data_dir.as_deref(), |ledger| {
            let entry = ledger.entry(profile.to_owned()).or_default();
            let kept = entry.chromium_store.as_ref().is_some_and(|store| {
                store.file == file
                    && store
                        .unsaved
                        .as_ref()
                        .is_none_or(|change| change.run == *THIS_RUN)
            });
            if !kept {
                entry.storage.clear();
                entry.chromium_store = Some(ChromiumStore {
                    file,
                    unsaved: None,
                });
            }
            !kept
        });
        if changed {
            log::warn!(
                "Chromium's page storage isn't the one of the last start, so nothing missing in it counts as removed"
            );
            save_soon();
        }
        true
    }

    pub(super) fn note_shared_page_storage_changed(&self, profile: &str) {
        let at = now_ms();
        let data_dir = self.config().data_dir.clone();
        let noted = with_ledger(data_dir.as_deref(), |ledger| {
            let store = ledger
                .get_mut(profile)
                .and_then(|entry| entry.chromium_store.as_mut());
            store
                .map(|store| {
                    store.unsaved = Some(UnsavedChange {
                        run: THIS_RUN.clone(),
                        at,
                    })
                })
                .is_some()
        });
        if noted {
            let token = crate::counted::token();
            let profile = profile.to_owned();
            self.later_under(
                "ardia-page-storage-saved",
                token,
                CHROMIUM_SAVES_WITHIN,
                move |c| {
                    c.note_page_storage_saved(|name, change| name == profile && change.at <= at)
                },
            );
        }
    }

    fn note_page_storage_saved(&self, saved: impl Fn(&str, &UnsavedChange) -> bool) {
        let data_dir = self.config().data_dir.clone();
        let changed = with_ledger(data_dir.as_deref(), |ledger| {
            let mut changed = false;
            for (name, entry) in ledger {
                if let Some(store) = &mut entry.chromium_store {
                    changed |= store
                        .unsaved
                        .take_if(|change| change.run == *THIS_RUN && saved(name, change))
                        .is_some();
                }
            }
            changed
        });
        if changed {
            save_now();
        }
    }

    pub(crate) fn chromium_saves_page_storage_at_quit(&self) {
        self.note_page_storage_saved(|_, _| true);
    }
}
