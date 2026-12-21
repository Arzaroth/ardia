use std::sync::Arc;

use ardia_state::sync_api::{BillingState, BillingView, relay_location, relay_url};
use ardia_state::sync_engine::sync_core::{new_file_id, phrase};

use crate::keys::KeySecret;
use crate::relay::{Relay, RelayError};
use crate::{SECRET_STORE, SyncEngine, TurnOnError, commits};

const PORTAL_PREFIX: &str = "https://billing.stripe.com/";
const CHECKOUT_PREFIXES: &[&str] = &["https://checkout.stripe.com/", PORTAL_PREFIX];

fn is_allowed_billing_url(url: &str, expected_prefixes: &[&str], relay_base: &str) -> bool {
    if expected_prefixes
        .iter()
        .any(|prefix| url.starts_with(*prefix))
    {
        return true;
    }
    let loopback_relay =
        relay_base.starts_with("http://127.0.0.1") || relay_base.starts_with("http://localhost");
    loopback_relay && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
}

impl SyncEngine {
    fn pending_relay(
        &self,
        url: &str,
        device: &str,
    ) -> Result<(KeySecret, Arc<Relay>), RelayError> {
        let secret = self
            .key_store
            .load_checked(device)
            .map_err(|_| RelayError::Credentials)?
            .and_then(|bytes| KeySecret::parse(&bytes))
            .filter(|key| matches!(key, KeySecret::RelayOwner(_)))
            .ok_or(RelayError::Credentials)?;
        let signing_key = Relay::load_device_key(self.key_store.as_ref(), device)?
            .ok_or(RelayError::Credentials)?;
        let client = self.relay_with_key(url, &secret.sync_keys(), device, || Ok(signing_key))?;
        Ok((secret, client))
    }

    fn save_pending_relay(&self, url: &str, device: &str) -> Result<(), TurnOnError> {
        let url = url.to_owned();
        let device = device.to_owned();
        let save: commits::DocOp = Arc::new(move |doc| {
            if doc.enabled || doc.pending_relay_devices.contains_key(&url) {
                return false;
            }
            doc.folder = Some(relay_location(&url));
            doc.pending_relay_devices
                .insert(url.clone(), device.clone());
            true
        });
        self.save_setting_alone(&save)
            .map_err(|problem| TurnOnError::Relay(problem.to_string()))?;
        self.publish(None);
        Ok(())
    }

    pub(super) fn turn_on_relay(&self, url: &str) -> Result<(), TurnOnError> {
        let pending = {
            let doc = self.doc.lock();
            if doc.enabled {
                return Err(TurnOnError::Relay(
                    "This device is already syncing.".to_owned(),
                ));
            }
            doc.pending_relay_devices.get(url).cloned()
        };
        let retry = pending.is_some();
        let (secret, client) = if let Some(device) = pending {
            self.pending_relay(url, &device)
                .map_err(|e| TurnOnError::Relay(e.to_string()))?
        } else {
            let device = new_file_id().map_err(|_| TurnOnError::Unavailable)?;
            let secret = KeySecret::RelayOwner(
                phrase::generate_entropy().map_err(|_| TurnOnError::Unavailable)?,
            );
            if !self.key_store.save(&secret.encode(), &device) {
                return Err(TurnOnError::Keychain(SECRET_STORE.to_owned()));
            }
            let client = self
                .relay_for(url, &secret.sync_keys(), &device)
                .map_err(|e| {
                    self.forget(&device);
                    TurnOnError::Folder(e.to_string())
                })?;
            (secret, client)
        };
        let device = client.device_id();
        let entropy = secret.recovery_entropy().ok_or(TurnOnError::Unavailable)?;
        match client.bootstrap(entropy) {
            Err(RelayError::PaymentRequired | RelayError::EntitlementUnverified) => {
                if !retry && let Err(problem) = self.save_pending_relay(url, device) {
                    self.forget(device);
                    return Err(problem);
                }
                Err(TurnOnError::PaymentRequired)
            }
            Err(problem) => {
                if !retry {
                    self.forget(device);
                }
                Err(TurnOnError::Relay(problem.to_string()))
            }
            Ok(()) => {
                self.keys.set(Some(&secret.encode()));
                if let Err(problem) = self.begin(&relay_location(url), device, false) {
                    if retry {
                        self.keys.set(None);
                    } else {
                        if let Err(left) = client.leave() {
                            log::warn!("[sync] the new sync data couldn't be removed: {left}");
                        }
                        self.forget(device);
                    }
                    return Err(TurnOnError::Relay(problem));
                }
                Ok(())
            }
        }
    }

    fn billing_client(&self) -> Result<(String, Arc<Relay>), String> {
        let (url, device, enabled) = {
            let doc = self.doc.lock();
            let url = doc
                .folder
                .as_deref()
                .and_then(relay_url)
                .ok_or("Billing is only used with Ardia Sync.")?;
            let device = if doc.enabled {
                doc.device_id.as_ref()
            } else {
                doc.pending_relay_devices.get(url)
            }
            .ok_or("Turn on Ardia Sync first.")?;
            (url.to_owned(), device.clone(), doc.enabled)
        };
        let client = if enabled {
            let keys = self.keys.keys().ok_or("Ardia Sync is locked.")?;
            self.relay_for(&url, &keys, &device)
        } else {
            self.confirm_saved()
                .map_err(|_| "Couldn’t save Sync setup. Try again.")?;
            self.pending_relay(&url, &device).map(|(_, client)| client)
        }
        .map_err(|e| e.to_string())?;
        Ok((url, client))
    }

    pub fn billing_status(&self) -> Result<BillingView, String> {
        let (_, client) = self.billing_client()?;
        let status = client.fetch_entitlement().map_err(|e| e.to_string())?;
        let state = if status.status == "free" {
            BillingState::Free
        } else if status.active && status.in_grace {
            BillingState::Grace
        } else if status.active {
            BillingState::Active
        } else if status.status == "none" {
            BillingState::Required
        } else {
            BillingState::Expired
        };
        Ok(BillingView {
            state,
            current_period_end_ms: status.current_period_end_ms,
            grace_until_ms: status.grace_until_ms,
            cancel_at_period_end: status.cancel_at_period_end,
        })
    }

    pub fn open_billing_checkout(&self, open_url: impl Fn(&str)) -> Result<(), String> {
        let _setup = self
            .setup
            .try_lock()
            .ok_or("Sync setup is already in progress.")?;
        let (relay_base, client) = self.billing_client()?;
        if client
            .fetch_entitlement()
            .map_err(|e| e.to_string())?
            .active
        {
            return Err("Your subscription is active. Select Refresh to continue.".to_owned());
        }
        let reply = client
            .create_billing_checkout()
            .map_err(|e| e.to_string())?;
        if !is_allowed_billing_url(&reply.url, CHECKOUT_PREFIXES, &relay_base) {
            return Err("Sync relay returned an unexpected checkout address.".to_owned());
        }
        open_url(&reply.url);
        Ok(())
    }

    pub fn open_billing_portal(&self, open_url: impl Fn(&str)) -> Result<(), String> {
        let (relay_base, client) = self.billing_client()?;
        let reply = client.create_billing_portal().map_err(|e| e.to_string())?;
        if !is_allowed_billing_url(&reply.url, &[PORTAL_PREFIX], &relay_base) {
            return Err("Sync relay returned an unexpected billing portal address.".to_owned());
        }
        open_url(&reply.url);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{CHECKOUT_PREFIXES, PORTAL_PREFIX, is_allowed_billing_url};

    #[test]
    fn billing_redirect_guard_blocks_spoofed_hosts() {
        let prod = "https://sync.ardia.dev";
        assert!(is_allowed_billing_url(
            "https://checkout.stripe.com/c/pay/cs_123",
            CHECKOUT_PREFIXES,
            prod
        ));
        assert!(is_allowed_billing_url(
            "https://billing.stripe.com/p/session/bps_123",
            CHECKOUT_PREFIXES,
            prod
        ));
        assert!(!is_allowed_billing_url(
            "https://billing.stripe.com.evil.example/p/session/bps_123",
            CHECKOUT_PREFIXES,
            prod
        ));
        assert!(!is_allowed_billing_url(
            "https://checkout.stripe.com/c/pay/cs_123",
            &[PORTAL_PREFIX],
            prod
        ));
        assert!(!is_allowed_billing_url(
            "https://checkout.stripe.com.evil.example/c/pay/cs_123",
            CHECKOUT_PREFIXES,
            prod
        ));
        assert!(!is_allowed_billing_url(
            "https://checkout.stripe.com@evil.example/c/pay/cs_123",
            CHECKOUT_PREFIXES,
            prod
        ));
        assert!(!is_allowed_billing_url(
            "http://127.0.0.1:4321/checkout/cs_123",
            CHECKOUT_PREFIXES,
            prod
        ));
        assert!(is_allowed_billing_url(
            "http://127.0.0.1:4321/checkout/cs_123",
            CHECKOUT_PREFIXES,
            "http://127.0.0.1:9999"
        ));
    }
}
