use std::path::Path;
use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_state::sync_api::{KEPT_WHILE_LOCKED, KEPT_WITHOUT_ITS_KEY, SyncState};

pub struct ChoiceAck(Option<Box<dyn FnOnce(bool) + Send>>);

impl ChoiceAck {
    pub fn new(reply: impl FnOnce(bool) + Send + 'static) -> Self {
        Self(Some(Box::new(reply)))
    }

    pub fn answer(mut self, landed: bool) {
        if let Some(reply) = self.0.take() {
            reply(landed);
        }
    }
}

impl Drop for ChoiceAck {
    fn drop(&mut self) {
        if let Some(reply) = self.0.take() {
            reply(false);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SyncChoice {
    Type(String, bool),
    Profile(ProfileId, bool),
    OpenTabs(ProfileId, bool),
    Stop { delete_data: bool },
}

#[derive(Default)]
pub struct WriteChoices {
    pub landed: Vec<bool>,
    pub ok: bool,
    pub unretried_error: bool,
    pub processed: usize,
    pub drive_cleanup_pending: bool,
}

pub const DRIVE_CLEANUP_PENDING: &str =
    "Sync is off. Google Drive cleanup is pending. Retry it in Settings.";

pub fn has_its_key(key_store: &dyn super::keys::KeyStore, data_dir: &Path) -> bool {
    super::store::migrate::current_doc(&super::store::RealFs, data_dir)
        .ok()
        .flatten()
        .is_some_and(|doc| key_is_stored(key_store, doc.device_id))
}

fn key_is_stored(key_store: &dyn super::keys::KeyStore, device: Option<String>) -> bool {
    device
        .and_then(|device| key_store.load(&device))
        .is_some_and(|key| key.len() == super::keys::ENTROPY_BYTES)
}

impl super::SyncEngine {
    pub fn stop_checked(&self, delete_data: bool) -> Result<(), String> {
        let device = self.doc.lock().device_id.clone();
        if delete_data && self.enabled() && !key_is_stored(self.key_store.as_ref(), device) {
            log::warn!("[sync] the sync data can't be deleted without its key, so nothing changed");
            let why = match self.status().state {
                SyncState::Locked => KEPT_WHILE_LOCKED,
                _ => KEPT_WITHOUT_ITS_KEY,
            };
            return Err(why.to_owned());
        }
        self.turn_off(delete_data)
    }
}

fn turned_off(doc: &mut ardia_state::sync::SyncDoc) -> ardia_state::sync::SyncDoc {
    let drive = |folder: &String| ardia_state::sync_api::google_drive_account(folder).is_some();
    ardia_state::sync::SyncDoc {
        folder: doc.folder.take().filter(|folder| !drive(folder)),
        types: std::mem::take(&mut doc.types),
        ..ardia_state::sync::SyncDoc::default()
    }
}

#[cfg(test)]
pub(super) fn write_choices_on(
    browser: &Arc<ardia_state::BrowserStore>,
    key_store: Arc<dyn super::keys::KeyStore>,
    fs: Arc<dyn super::store::Durable>,
    data_dir: &Path,
    choices: &[SyncChoice],
    closing: bool,
) -> bool {
    write_choices_each(browser, key_store, fs, data_dir, choices, closing).ok
}

pub fn write_choices_each(
    browser: &Arc<ardia_state::BrowserStore>,
    key_store: Arc<dyn super::keys::KeyStore>,
    fs: Arc<dyn super::store::Durable>,
    data_dir: &Path,
    choices: &[SyncChoice],
    closing: bool,
) -> WriteChoices {
    use super::store::{self, Txn};
    let mut landed = vec![false; choices.len()];
    let outside = super::outside::EngineOutside::new(
        super::host::SyncHost::detached(browser.clone()),
        key_store,
        Arc::new(super::keys::KeyState::default()),
        super::vault::ubiquity(),
        data_dir,
    );
    let key_for = |_: &str| None;
    let handle = match store::migrate::open(data_dir, fs.clone(), &key_for) {
        Ok(handle) => handle,
        Err(problem) => {
            log::warn!("[sync] a sync choice wasn't saved: {problem}");
            return WriteChoices {
                landed,
                ..WriteChoices::default()
            };
        }
    };
    let mut saved = Ok(());
    let mut unretried_error = false;
    let mut processed = 0usize;
    let mut committed = 0usize;
    for (at, choice) in choices.iter().enumerate() {
        let held = handle.lock();
        let waiting = match store::migrate::still_deferred(fs.as_ref(), data_dir) {
            Ok(waiting) => waiting,
            Err(problem) => {
                saved = Err(format!("sync.json couldn't be checked: {problem}"));
                break;
            }
        };
        if waiting {
            let written = match choice {
                SyncChoice::Stop { delete_data } => {
                    drop(held);
                    let written = write_unmigrated(&handle, data_dir, fs.as_ref(), choice);
                    if *delete_data && written.is_ok() {
                        handle.lock().run_effects(&outside, false);
                    }
                    written
                }
                _ => write_unmigrated(&handle, data_dir, fs.as_ref(), choice),
            };
            match written {
                Ok(Unmigrated::Saved) => {
                    landed[at] = true;
                    processed = at + 1;
                    committed += 1;
                }
                Ok(Unmigrated::Unconfirmed(problem)) => {
                    landed[at] = true;
                    processed = at + 1;
                    committed += 1;
                    unretried_error = true;
                    saved = Err(problem);
                    break;
                }
                Ok(Unmigrated::DoesntApply) => {
                    processed = at + 1;
                }
                Err(problem) => {
                    saved = Err(problem);
                    break;
                }
            }
            continue;
        }
        drop(held);
        let mut sync = handle.lock();
        let base = sync.head().id;
        let mut doc = (*sync.head().doc).clone();
        let step = match choice {
            SyncChoice::Type(data_type, on) => {
                doc.types.insert(data_type.clone(), *on);
                sync.commit(
                    base,
                    Txn {
                        doc: Some(doc),
                        ..Txn::default()
                    },
                )
            }
            SyncChoice::Profile(profile, on) => {
                if !crate::profile_sync::mark_profile_synced(&mut doc, profile, *on) {
                    processed = at + 1;
                    continue;
                }
                sync.commit(
                    base,
                    Txn {
                        doc: Some(doc),
                        ..Txn::default()
                    },
                )
            }
            SyncChoice::OpenTabs(profile, on) => {
                if !doc.profiles.contains_key(profile.as_str()) {
                    processed = at + 1;
                    continue;
                }
                crate::profile_sync::mark_open_tabs_synced(&mut doc, profile, *on);
                sync.commit(
                    base,
                    Txn {
                        doc: Some(doc),
                        ..Txn::default()
                    },
                )
            }
            SyncChoice::Stop { .. } if !doc.enabled => Ok(base),
            SyncChoice::Stop { delete_data } => {
                let chain = doc.folder.clone().filter(|_| *delete_data);
                let mut off = turned_off(&mut doc);
                super::commits::carry_legacy_markers(&doc, &mut off);
                sync.stop(base, off, chain)
            }
        };
        {
            let now = sync.head().doc.clone();
            match now.enabled {
                true => outside.using(now.device_id.as_deref(), now.folder.as_deref()),
                false => outside.using(None, None),
            }
        }
        sync.run_effects(&outside, false);
        landed[at] = matches!(step, Ok(_) | Err(super::store::CommitError::Unsynced(_)));
        if landed[at] {
            processed = at + 1;
            committed += 1;
        }
        if let Err(problem) = step {
            if matches!(problem, super::store::CommitError::Unsynced(_)) {
                unretried_error = true;
            }
            saved = Err(problem.to_string());
            break;
        }
    }
    if let Err(problem) = handle.lock().flush_acks() {
        log::warn!("[sync] a finished sync step wasn't recorded: {problem}");
        unretried_error = true;
        if saved.is_ok() {
            saved = Err(problem.to_string());
        }
    }
    let drive_cleanup_pending = handle.lock().pending_drive_cleanup().is_some();
    if closing {
        handle.lock().close();
    }
    match &saved {
        Ok(()) if committed > 0 => {
            ardia_telemetry::counts::add("sync_choices_saved_at_quit", committed as u64)
        }
        Ok(()) => {}
        Err(problem) => log::warn!("[sync] a sync choice wasn't saved: {problem}"),
    }
    WriteChoices {
        landed,
        ok: saved.is_ok(),
        unretried_error,
        processed,
        drive_cleanup_pending,
    }
}

enum Unmigrated {
    Saved,
    Unconfirmed(String),
    DoesntApply,
}

fn write_unmigrated(
    handle: &super::store::StoreHandle,
    data_dir: &Path,
    fs: &dyn super::store::Durable,
    choice: &SyncChoice,
) -> Result<Unmigrated, String> {
    let before = super::store::migrate::waiting_legacy_doc(fs, data_dir)?;
    if let SyncChoice::Profile(profile, _) | SyncChoice::OpenTabs(profile, _) = choice
        && !before.profiles.contains_key(profile.as_str())
    {
        super::store::migrate::check_absent_legacy_profile(fs, data_dir, profile.as_str())?;
        return Ok(Unmigrated::DoesntApply);
    }
    let mut doc = before.clone();
    match choice {
        SyncChoice::Type(data_type, on) => {
            doc.types.insert(data_type.clone(), *on);
        }
        SyncChoice::Profile(profile, on) => {
            crate::profile_sync::mark_profile_synced(&mut doc, profile, *on);
        }
        SyncChoice::OpenTabs(profile, on) => {
            crate::profile_sync::mark_open_tabs_synced(&mut doc, profile, *on);
        }
        SyncChoice::Stop { delete_data } => {
            let chain = doc.folder.clone().filter(|_| *delete_data);
            let off = turned_off(&mut doc);
            return match super::store::migrate::stop_unmigrated(handle, data_dir, fs, off, chain) {
                Ok(_) => Ok(Unmigrated::Saved),
                Err(super::store::CommitError::Unsynced(problem)) => {
                    Ok(Unmigrated::Unconfirmed(problem))
                }
                Err(problem) => Err(problem.to_string()),
            };
        }
    }
    super::store::migrate::patch_legacy_doc(fs, data_dir, &before, &doc).map(|_| Unmigrated::Saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_sync_off_keeps_a_folder_but_not_a_drive() {
        for (location, kept) in [
            ("/shared/Ardia Sync".to_owned(), true),
            (
                ardia_state::sync_api::google_drive_location("someone"),
                false,
            ),
        ] {
            let mut doc = ardia_state::sync::SyncDoc {
                enabled: true,
                folder: Some(location.clone()),
                device_id: Some("dev".into()),
                ..ardia_state::sync::SyncDoc::default()
            };
            doc.types.insert("history".into(), false);
            let off = turned_off(&mut doc);
            assert_eq!(off.folder, kept.then_some(location));
            assert!(!off.enabled && off.device_id.is_none());
            assert_eq!(off.types.get("history"), Some(&false));
        }
    }
}
