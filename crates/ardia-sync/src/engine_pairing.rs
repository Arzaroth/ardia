use ardia_state::sync_api::{PairingPollView, PairingSlotView, relay_location, relay_url};

use crate::{ActivePairing, PendingPairingJoin, SECRET_STORE, SyncEngine, keys, pairing, relay};

impl SyncEngine {
    pub fn open_pairing(&self, session: &std::sync::Weak<()>) -> Result<PairingSlotView, String> {
        let (folder, device) = {
            let doc = self.doc.lock();
            if !doc.enabled {
                return Err("Turn on Ardia Sync before pairing another device.".to_owned());
            }
            (doc.folder.clone(), doc.device_id.clone())
        };
        let url = folder
            .as_deref()
            .and_then(relay_url)
            .ok_or_else(|| "Pairing codes require Ardia Sync.".to_owned())?
            .to_owned();
        let device_id = device.ok_or_else(|| "No active sync device.".to_owned())?;
        let keys = self
            .keys
            .keys()
            .ok_or_else(|| "Ardia Sync is locked.".to_owned())?;
        let client = self
            .relay_for(&url, &keys, &device_id)
            .map_err(|_| "Ardia Sync relay is unavailable.".to_owned())?;
        let keypair = pairing::generate_keypair()
            .map_err(|_| "Could not generate pairing key.".to_owned())?;
        let opener_payload = pairing::encode_pub(&keypair.public);
        let opened = client
            .open_pairing(&opener_payload)
            .map_err(|e| e.to_string())?;
        let mut active = self.active_pairing.lock();
        if session.upgrade().is_none() {
            return Err("Pairing was cancelled.".to_owned());
        }
        *active = Some(ActivePairing {
            slot_id: opened.slot_id.clone(),
            code: opened.code.clone(),
            relay_url: url,
            keypair,
        });
        Ok(PairingSlotView {
            slot_id: opened.slot_id,
            code: opened.code,
            expires_at_ms: opened.expires_at_ms,
        })
    }

    pub fn poll_pairing(&self, slot_id: &str) -> Result<PairingPollView, String> {
        let url = {
            let active = self.active_pairing.lock();
            active
                .as_ref()
                .filter(|a| a.slot_id == slot_id)
                .map(|a| a.relay_url.clone())
                .ok_or_else(|| "Pairing session expired.".to_owned())?
        };
        let reply = relay::Relay::poll_pairing_anonymous(&url, slot_id, false)
            .map_err(|e| e.to_string())?;
        Ok(PairingPollView {
            status: reply.status,
            joiner_device_name: reply.joiner_device_name,
        })
    }

    pub fn confirm_pairing(&self, slot_id: &str) -> Result<(), String> {
        let (folder, device) = {
            let doc = self.doc.lock();
            (doc.folder.clone(), doc.device_id.clone())
        };
        let url = folder
            .as_deref()
            .and_then(relay_url)
            .ok_or_else(|| "Pairing codes require Ardia Sync.".to_owned())?
            .to_owned();
        let device_id = device.ok_or_else(|| "No active sync device.".to_owned())?;
        let keys = self
            .keys
            .keys()
            .ok_or_else(|| "Ardia Sync is locked.".to_owned())?;
        let sync_root = self
            .keys
            .relay_sync_root()
            .ok_or_else(|| "Ardia Sync key is unavailable.".to_owned())?;
        let client = self
            .relay_for(&url, &keys, &device_id)
            .map_err(|_| "Ardia Sync relay is unavailable.".to_owned())?;
        let reply = relay::Relay::poll_pairing_anonymous(&url, slot_id, false)
            .map_err(|e| e.to_string())?;
        let joiner_payload = reply
            .joiner_payload
            .as_deref()
            .ok_or_else(|| "Waiting for the other device to enter the code.".to_owned())?;
        let joiner_pub = pairing::decode_pub(joiner_payload)
            .ok_or_else(|| "Invalid pairing key from joining device.".to_owned())?;
        let new_device_id = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|_| "Could not generate device ID.".to_owned())?;
        let confirm_bundle = {
            let active = self.active_pairing.lock();
            let slot = active
                .as_ref()
                .filter(|a| a.slot_id == slot_id)
                .ok_or_else(|| "Pairing session expired.".to_owned())?;
            pairing::seal_sync_root_for_joiner(
                &sync_root,
                &slot.keypair,
                &joiner_pub,
                &slot.code,
                slot_id,
                keys.chain_tag(),
                &new_device_id,
            )
            .ok_or_else(|| "Could not seal sync key for joining device.".to_owned())?
        };
        client
            .confirm_pairing(slot_id, &new_device_id, &confirm_bundle, None)
            .map_err(|e| e.to_string())?;
        self.active_pairing
            .lock()
            .take_if(|slot| slot.slot_id == slot_id);
        Ok(())
    }

    pub fn join_with_pairing_code(
        &self,
        relay_url_str: &str,
        code: &str,
        session: &std::sync::Weak<()>,
    ) -> Result<PairingSlotView, String> {
        if self.enabled() {
            return Err("This device is already syncing.".to_owned());
        }
        let base_url = relay_url_str.trim().trim_end_matches('/');
        let location = relay_location(base_url);
        let validated = relay_url(&location)
            .ok_or_else(|| "Invalid sync relay URL.".to_owned())?
            .to_owned();
        let joiner_keypair = pairing::generate_keypair()
            .map_err(|_| "Could not generate pairing key.".to_owned())?;
        let device_key_seed =
            relay::Relay::generate_device_key_seed().map_err(|e| e.to_string())?;
        let ed25519_pub = relay::Relay::device_key_pub_b64(&device_key_seed);
        let joiner_payload = pairing::encode_pub(&joiner_keypair.public);
        let joined = relay::Relay::join_pairing_anonymous(
            &validated,
            code,
            &self.device_name,
            &ed25519_pub,
            &joiner_payload,
        )
        .map_err(|e| e.to_string())?;
        let opener_pub = pairing::decode_pub(&joined.opener_payload)
            .ok_or_else(|| "Invalid pairing response from existing device.".to_owned())?;
        let mut pending = self.pending_join.lock();
        if session.upgrade().is_none() {
            return Err("Pairing was cancelled.".to_owned());
        }
        *pending = Some(PendingPairingJoin {
            slot_id: joined.slot_id.clone(),
            code: code.to_owned(),
            relay_url: validated,
            opener_pub,
            joiner_keypair,
            device_key_seed,
        });
        Ok(PairingSlotView {
            slot_id: joined.slot_id,
            code: code.to_owned(),
            expires_at_ms: joined.expires_at_ms,
        })
    }

    pub fn complete_pairing_join(
        &self,
        slot_id: &str,
        session: &std::sync::Weak<()>,
    ) -> Result<PairingPollView, String> {
        let (url, code, opener_pub) = {
            let pending = self.pending_join.lock();
            let slot = pending
                .as_ref()
                .filter(|p| p.slot_id == slot_id)
                .ok_or_else(|| "No active pairing request.".to_owned())?;
            (slot.relay_url.clone(), slot.code.clone(), slot.opener_pub)
        };
        let reply =
            relay::Relay::poll_pairing_anonymous(&url, slot_id, true).map_err(|e| e.to_string())?;
        if reply.status != "confirmed" {
            return Ok(PairingPollView {
                status: reply.status,
                joiner_device_name: reply.joiner_device_name,
            });
        }
        let chain_tag = reply
            .chain_tag
            .as_deref()
            .ok_or_else(|| "Missing chain identifier from pairing confirmation.".to_owned())?;
        let bundle = reply
            .confirm_bundle
            .as_deref()
            .ok_or_else(|| "Missing key bundle from pairing confirmation.".to_owned())?;
        let _setup = self
            .setup
            .try_lock()
            .ok_or("Sync setup is already in progress.")?;
        let (sync_root, new_device_id, device_key_seed) = {
            let mut pending = self.pending_join.lock();
            if session.upgrade().is_none() || self.enabled() {
                return Err("Pairing was cancelled.".to_owned());
            }
            let slot = pending
                .take_if(|p| p.slot_id == slot_id)
                .ok_or_else(|| "No active pairing request.".to_owned())?;
            let (sync_root, new_device_id) = pairing::open_sync_root_from_opener(
                bundle,
                &slot.joiner_keypair,
                &opener_pub,
                &code,
                slot_id,
                chain_tag,
            )
            .ok_or_else(|| "Could not verify the pairing key bundle.".to_owned())?;
            (sync_root, new_device_id, slot.device_key_seed)
        };
        if session.upgrade().is_none() {
            return Err("Pairing was cancelled.".to_owned());
        }
        let encoded_root = keys::KeySecret::RelayPaired(sync_root).encode();
        if !self.key_store.save(&encoded_root, &new_device_id)
            || !relay::Relay::save_device_key_seed(
                self.key_store.as_ref(),
                &new_device_id,
                &device_key_seed,
            )
        {
            self.forget(&new_device_id);
            return Err(SECRET_STORE.to_owned());
        }
        self.keys.set(Some(&encoded_root));
        let location = relay_location(&url);
        if let Err(problem) = self.begin(&location, &new_device_id, true) {
            self.forget(&new_device_id);
            return Err(problem);
        }
        ardia_telemetry::counts::count("sync_pairing_code_joins");
        Ok(PairingPollView {
            status: "confirmed".to_owned(),
            joiner_device_name: None,
        })
    }
}
