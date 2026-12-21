use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use super::{Relay, RelayError, classify_error};

#[derive(Debug, Clone, Deserialize)]
pub struct CheckoutSessionReply {
    pub session_id: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PortalSessionReply {
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EntitlementStatus {
    pub active: bool,
    pub in_grace: bool,
    pub status: String,
    pub tier: Option<String>,
    pub current_period_end_ms: Option<i64>,
    pub grace_until_ms: Option<i64>,
    pub cancel_at_period_end: bool,
    pub quota_bytes: Option<u64>,
    pub max_devices: Option<usize>,
    pub token: Option<String>,
    pub token_exp_ms: Option<i64>,
}

impl Relay {
    pub fn fetch_entitlement(&self) -> Result<EntitlementStatus, RelayError> {
        let path = format!("/v1/chains/{}/billing/entitlement", self.chain_tag);
        let body = serde_json::to_vec(&json!({ "ed25519_pub": self.public_key_b64() }))
            .map_err(|_| RelayError::Invalid)?;
        let resp = self.signed_request_once(Method::POST, &path, "", body, &[], None)?;
        if !resp.status.is_success() {
            return Err(classify_error(resp.status, &resp.body, &resp.retry_after));
        }
        let status: EntitlementStatus =
            serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)?;
        self.set_entitlement_token(status.token.clone());
        Ok(status)
    }

    pub fn create_billing_checkout(&self) -> Result<CheckoutSessionReply, RelayError> {
        let path = format!("/v1/chains/{}/billing/checkout", self.chain_tag);
        let body = serde_json::to_vec(&json!({ "ed25519_pub": self.public_key_b64() }))
            .map_err(|_| RelayError::Invalid)?;
        let resp = self.signed_request_once(Method::POST, &path, "", body, &[], None)?;
        if !resp.status.is_success() {
            return Err(classify_error(resp.status, &resp.body, &resp.retry_after));
        }
        serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)
    }

    pub fn create_billing_portal(&self) -> Result<PortalSessionReply, RelayError> {
        let path = format!("/v1/chains/{}/billing/portal", self.chain_tag);
        let body = serde_json::to_vec(&json!({ "ed25519_pub": self.public_key_b64() }))
            .map_err(|_| RelayError::Invalid)?;
        let resp = self.signed_request_once(Method::POST, &path, "", body, &[], None)?;
        if !resp.status.is_success() {
            return Err(classify_error(resp.status, &resp.body, &resp.retry_after));
        }
        serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)
    }

    pub(super) fn try_refresh_entitlement_after_402(&self) -> Result<bool, RelayError> {
        let previous = self.state.lock().entitlement_token.clone();
        match self.fetch_entitlement() {
            Ok(status)
                if !status.active
                    && !status.in_grace
                    && status.status != "free"
                    && status.token.is_none() =>
            {
                Err(RelayError::PaymentRequired)
            }
            Ok(status) => Ok(status.token.is_some() && status.token != previous),
            Err(problem) if problem.refusal().is_some() => Err(problem),
            Err(_) => Ok(false),
        }
    }
}
