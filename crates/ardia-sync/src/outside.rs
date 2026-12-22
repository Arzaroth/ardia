use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_state::actions::Action;
use ardia_state::sync_engine::sync_core::SyncKeys;
use parking_lot::Mutex;
use zeroize::Zeroizing;

use super::host::SyncHost;
use super::keys::{KeyState, KeyStore, decode_sync_keys};
use super::store::{Effect, EffectOutcome, Outside};
use super::vault::{Ubiquity, Vault, is_dir};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Active {
    device: Option<String>,
    folder: Option<PathBuf>,
}

pub struct EngineOutside {
    host: SyncHost,
    key_store: Arc<dyn KeyStore>,
    keys: Arc<KeyState>,
    ubiquity: Arc<dyn Ubiquity>,
    data_dir: PathBuf,
    active: Mutex<Active>,
    unreachable: Mutex<HashSet<String>>,
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || canonical(a) == canonical(b)
}

impl EngineOutside {
    pub fn new(
        host: SyncHost,
        key_store: Arc<dyn KeyStore>,
        keys: Arc<KeyState>,
        ubiquity: Arc<dyn Ubiquity>,
        data_dir: &Path,
    ) -> EngineOutside {
        EngineOutside {
            host,
            key_store,
            keys,
            ubiquity,
            data_dir: data_dir.to_path_buf(),
            active: Mutex::new(Active::default()),
            unreachable: Mutex::default(),
        }
    }

    pub fn using(&self, device: Option<&str>, folder: Option<&str>) {
        *self.active.lock() = Active {
            device: device.map(str::to_owned),
            folder: folder.map(PathBuf::from),
        };
    }

    pub fn key_for(
        &self,
        device: &str,
        folder: Option<&str>,
    ) -> Result<Option<Arc<SyncKeys>>, String> {
        let relay = folder.and_then(ardia_state::sync_api::relay_url).is_some();
        let secret = self.stored_key(device)?;
        Ok(secret.and_then(|secret| decode_sync_keys(&secret, relay)))
    }

    fn stored_key(&self, device: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let stored = self.key_store.lookup(device);
        if stored.is_err() {
            self.unreachable.lock().insert(device.to_owned());
        }
        stored
    }

    fn reachable(&self, device: &str) -> bool {
        let reachable = self.key_store.reachable(device);
        if !reachable {
            log::warn!("[sync] the keyring is locked, so removing sync's key or data waits");
            self.unreachable.lock().insert(device.to_owned());
        }
        reachable
    }

    fn waits_for_next_launch(&self, device: &str, at_launch: bool) -> bool {
        self.unreachable.lock().contains(device) || (at_launch && !self.reachable(device))
    }

    fn forget_key(&self, device: &str, at_launch: bool) -> EffectOutcome {
        let waits = self.waits_for_next_launch(device, at_launch);
        if !waits {
            self.key_store.delete(device);
        }
        if self.active.lock().device.as_deref() == Some(device) {
            self.keys.set(None);
            super::owner_check::revoke();
            self.active.lock().device = None;
        }
        if waits || !self.reachable(device) {
            return EffectOutcome::Later;
        }
        let relay_key_gone = super::relay::Relay::device_key_gone(self.key_store.as_ref(), device);
        match self.stored_key(device) {
            Ok(None) if relay_key_gone => EffectOutcome::Done,
            Ok(_) => {
                log::warn!("[sync] the old sync key couldn't be removed yet");
                EffectOutcome::Later
            }
            Err(problem) => {
                log::warn!("[sync] can't tell yet whether the old sync key is gone: {problem}");
                EffectOutcome::Later
            }
        }
    }

    fn in_use(&self, folder: &Path, chain: &Path) -> Option<bool> {
        let active = self.active.lock().folder.clone();
        let Some(active) = active.filter(|active| same_folder(active, folder)) else {
            return Some(false);
        };
        let keys = self.keys.keys()?;
        let mine = Vault::new(&active, keys, self.ubiquity.clone()).chain_path();
        Some(same_folder(&mine, chain))
    }

    fn leave_relay(&self, folder: &str, device: &str, at_launch: bool) -> EffectOutcome {
        use super::relay::{Relay, RelayError};
        let Some(url) = ardia_state::sync_api::relay_url(folder) else {
            return EffectOutcome::Done;
        };
        if self.waits_for_next_launch(device, at_launch) {
            return EffectOutcome::Later;
        }
        let secret = match self.stored_key(device) {
            Ok(None) if !self.reachable(device) => return EffectOutcome::Later,
            Ok(secret) => secret,
            Err(problem) => {
                log::warn!("[sync] leaving the relay waits for its key: {problem}");
                return EffectOutcome::Later;
            }
        };
        let Some(keys) = secret
            .as_ref()
            .and_then(|bytes| decode_sync_keys(bytes, true))
        else {
            return EffectOutcome::Done;
        };
        let signing_key = match Relay::load_device_key(self.key_store.as_ref(), device) {
            Ok(Some(key)) => key,
            Ok(None) => return EffectOutcome::Done,
            Err(_) => return EffectOutcome::Later,
        };
        let relay = Relay::new(
            url.to_owned(),
            keys.chain_tag().to_owned(),
            device.to_owned(),
            signing_key,
        );
        match relay.leave() {
            Ok(()) | Err(RelayError::ChainMissing | RelayError::PaymentRequired) => {
                EffectOutcome::Done
            }
            Err(problem) => {
                log::warn!("[sync] removing this device from the relay is pending: {problem}");
                EffectOutcome::Later
            }
        }
    }

    fn delete_chain(&self, folder: &str, device: &str, at_launch: bool) -> EffectOutcome {
        if ardia_state::sync_api::relay_url(folder).is_some() {
            log::warn!(
                "[sync] the sync relay deletes its data before sync stops, so nothing is left to do"
            );
            return EffectOutcome::Done;
        }
        if self.waits_for_next_launch(device, at_launch) {
            return EffectOutcome::Later;
        }
        let keys = match self.key_for(device, Some(folder)) {
            Ok(Some(keys)) => keys,
            Ok(None) if !self.reachable(device) => return EffectOutcome::Later,
            Ok(None) => {
                log::warn!("[sync] the sync data can't be deleted without its key, so it stays");
                return EffectOutcome::Done;
            }
            Err(problem) => {
                log::warn!("[sync] deleting sync data waits for its key: {problem}");
                return EffectOutcome::Later;
            }
        };
        if let Some(account) = ardia_state::sync_api::google_drive_account(folder) {
            let is_current = self.active.lock().folder.as_deref() == Some(Path::new(folder));
            if is_current {
                let Some(active) = self.keys.keys() else {
                    return EffectOutcome::Later;
                };
                if active.chain_tag() == keys.chain_tag() {
                    return EffectOutcome::Done;
                }
            }
            let session = super::drive::Credentials::for_directory(&self.data_dir, account);
            return match Vault::google_drive(keys, session).delete_chain() {
                Ok(()) => EffectOutcome::Done,
                Err(problem) => {
                    log::warn!("[sync] deleting Google Drive sync data is pending: {problem}");
                    EffectOutcome::Later
                }
            };
        }
        let vault = Vault::new(Path::new(folder), keys, self.ubiquity.clone());
        let Some(in_use) = self.in_use(Path::new(folder), &vault.chain_path()) else {
            return EffectOutcome::Later;
        };
        if in_use {
            log::warn!("[sync] sync was set up again on this data, so it stays");
            ardia_telemetry::counts::count("sync_chain_deletes_skipped_for_rejoin");
            return EffectOutcome::Done;
        }
        if !is_dir(Path::new(folder)) {
            return EffectOutcome::Later;
        }
        match vault.delete_chain() {
            Ok(()) => EffectOutcome::Done,
            Err(problem) => {
                log::warn!("[sync] deleting sync data failed: {problem}");
                EffectOutcome::Later
            }
        }
    }

    fn create_profile(&self, profile: &str, details: &serde_json::Value) -> EffectOutcome {
        let state = self.host.state();
        let id = ProfileId::new(profile);
        if state.sync_retired().iter().any(|p| p == profile) {
            return EffectOutcome::Done;
        }
        if self.host.quitting() || self.host.app_shutting_down() {
            return EffectOutcome::Later;
        }
        if state.profiles.contains_key(&id) {
            super::links::finish_linked_profile(&self.host, &id, details);
            return EffectOutcome::Done;
        }
        if !super::links::reusable_id(&state, profile) {
            log::warn!("[sync] a profile from sync can't take its saved id, so it waits here");
            ardia_telemetry::counts::count("sync_profile_adds_moved");
            return EffectOutcome::Done;
        }
        if super::links::create_linked_profile(&self.host, &id, details) {
            EffectOutcome::Done
        } else {
            EffectOutcome::Later
        }
    }
}

impl Outside for EngineOutside {
    fn quitting(&self) -> bool {
        self.host.quitting()
    }

    fn run(&self, effect: &Effect, at_launch: bool) -> EffectOutcome {
        match effect {
            Effect::StoreMark { mark } => {
                if !self.host.quitting() {
                    self.host
                        .post_action(Action::SetSyncMark { mark: mark.clone() });
                }
                EffectOutcome::Done
            }
            Effect::ForgetRetired { profiles } => {
                self.host.post_action(Action::ForgetSyncRetired {
                    profiles: profiles.clone(),
                });
                EffectOutcome::Done
            }
            Effect::CreateProfile {
                profile, details, ..
            } => self.create_profile(profile, details),
            Effect::DeleteChain { folder, device } => self.delete_chain(folder, device, at_launch),
            Effect::LeaveRelay { folder, device } => self.leave_relay(folder, device, at_launch),
            Effect::ForgetDrive { account } => {
                let in_use = self
                    .active
                    .lock()
                    .folder
                    .as_deref()
                    .and_then(Path::to_str)
                    .and_then(ardia_state::sync_api::google_drive_account)
                    == Some(account.as_str());
                if in_use
                    || super::drive::Credentials::for_directory(&self.data_dir, account).forget()
                {
                    EffectOutcome::Done
                } else {
                    EffectOutcome::Later
                }
            }
            Effect::ForgetKey { device } => self.forget_key(device, at_launch),
        }
    }
}
