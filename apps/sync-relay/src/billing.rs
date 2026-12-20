use crate::auth::{
    EntitlementClaims, constant_time_eq, hmac_sha256, is_tag, now_ms, sign_entitlement_token,
};
use crate::config::StripeConfig;
use crate::store::{BillingSubscription, RelayStore, StoreError};
use ed25519_dalek::SigningKey;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const STRIPE_WEBHOOK_TOLERANCE_SECS: i64 = 300;
const FALLBACK_PERIOD_MS: i64 = 31 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckoutReply {
    pub session_id: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalReply {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntitlementReply {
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

#[derive(Debug, thiserror::Error)]
pub enum BillingError {
    #[error("stripe request failed: {0}")]
    Upstream(String),
    #[error("store error: {0}")]
    Store(#[from] StoreError),
}

#[derive(Clone)]
pub struct StripeClient {
    config: StripeConfig,
    http: Client,
}

impl StripeClient {
    pub fn new(config: StripeConfig) -> Result<Self, BillingError> {
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        Ok(Self { config, http })
    }

    pub fn config(&self) -> &StripeConfig {
        &self.config
    }

    pub fn verify_webhook_signature(&self, header: &str, raw_body: &[u8], now_secs: i64) -> bool {
        verify_stripe_signature(&self.config.webhook_secret, header, raw_body, now_secs)
    }

    pub async fn create_checkout_session(
        &self,
        chain_tag: &str,
        existing_customer_id: Option<&str>,
    ) -> Result<CheckoutReply, BillingError> {
        let mut form = vec![
            ("mode", "subscription".to_owned()),
            ("line_items[0][price]", self.config.price_id.clone()),
            ("line_items[0][quantity]", "1".to_owned()),
            ("client_reference_id", chain_tag.to_owned()),
            ("metadata[chain_tag]", chain_tag.to_owned()),
            (
                "subscription_data[metadata][chain_tag]",
                chain_tag.to_owned(),
            ),
            ("allow_promotion_codes", "true".to_owned()),
            ("success_url", self.config.success_url.clone()),
            ("cancel_url", self.config.cancel_url.clone()),
        ];
        if let Some(customer) = existing_customer_id
            && !customer.is_empty()
        {
            form.push(("customer", customer.to_owned()));
        }
        let endpoint = format!("{}/v1/checkout/sessions", self.config.api_base);
        let resp = self
            .http
            .post(&endpoint)
            .bearer_auth(&self.config.secret_key)
            .form(&form)
            .send()
            .await
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        if !status.is_success() {
            let code = body
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("stripe_error");
            return Err(BillingError::Upstream(format!("{status} ({code})")));
        }
        let session_id = body
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| BillingError::Upstream("missing session id".to_owned()))?
            .to_owned();
        let url = body
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| BillingError::Upstream("missing checkout url".to_owned()))?
            .to_owned();
        if !is_allowed_stripe_redirect(&url, "https://checkout.stripe.com/", &self.config.api_base)
        {
            return Err(BillingError::Upstream("unexpected checkout url".to_owned()));
        }
        Ok(CheckoutReply { session_id, url })
    }

    pub async fn create_portal_session(
        &self,
        customer_id: &str,
    ) -> Result<PortalReply, BillingError> {
        let form = vec![
            ("customer", customer_id.to_owned()),
            ("return_url", self.config.portal_return_url.clone()),
        ];
        let endpoint = format!("{}/v1/billing_portal/sessions", self.config.api_base);
        let resp = self
            .http
            .post(&endpoint)
            .bearer_auth(&self.config.secret_key)
            .form(&form)
            .send()
            .await
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        if !status.is_success() {
            let code = body
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("stripe_error");
            return Err(BillingError::Upstream(format!("{status} ({code})")));
        }
        let url = body
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| BillingError::Upstream("missing portal url".to_owned()))?
            .to_owned();
        if !is_allowed_stripe_redirect(&url, "https://billing.stripe.com/", &self.config.api_base) {
            return Err(BillingError::Upstream("unexpected portal url".to_owned()));
        }
        Ok(PortalReply { url })
    }

    pub async fn fetch_subscription(&self, subscription_id: &str) -> Result<Value, BillingError> {
        let endpoint = format!(
            "{}/v1/subscriptions/{}",
            self.config.api_base, subscription_id
        );
        let resp = self
            .http
            .get(&endpoint)
            .bearer_auth(&self.config.secret_key)
            .send()
            .await
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| BillingError::Upstream(e.to_string()))?;
        if !status.is_success() {
            let code = body
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("stripe_error");
            return Err(BillingError::Upstream(format!("{status} ({code})")));
        }
        Ok(body)
    }
}

pub fn verify_stripe_signature(secret: &str, header: &str, raw_body: &[u8], now_secs: i64) -> bool {
    let mut timestamp: Option<i64> = None;
    let mut signatures: Vec<&str> = Vec::new();
    for part in header.split(',') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        match k.trim() {
            "t" => {
                if let Ok(parsed) = v.trim().parse::<i64>() {
                    timestamp = Some(parsed);
                }
            }
            "v1" => {
                let sig = v.trim();
                if !sig.is_empty() {
                    signatures.push(sig);
                }
            }
            _ => {}
        }
    }
    let Some(ts) = timestamp else {
        return false;
    };
    if signatures.is_empty() || (now_secs - ts).abs() > STRIPE_WEBHOOK_TOLERANCE_SECS {
        return false;
    }
    let prefix = format!("{ts}.");
    let mut payload = Vec::with_capacity(prefix.len() + raw_body.len());
    payload.extend_from_slice(prefix.as_bytes());
    payload.extend_from_slice(raw_body);
    let expected = hmac_sha256(secret.as_bytes(), &payload);
    signatures
        .into_iter()
        .filter_map(decode_hex_32)
        .any(|candidate| constant_time_eq(&expected, &candidate))
}

pub fn sign_stripe_webhook_header(secret: &str, timestamp_secs: i64, raw_body: &[u8]) -> String {
    let prefix = format!("{timestamp_secs}.");
    let mut payload = Vec::with_capacity(prefix.len() + raw_body.len());
    payload.extend_from_slice(prefix.as_bytes());
    payload.extend_from_slice(raw_body);
    let mac = hmac_sha256(secret.as_bytes(), &payload);
    let mut hex = String::with_capacity(64);
    for b in mac {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("t={timestamp_secs},v1={hex}")
}

pub fn evaluate_entitlement(
    sub: Option<&BillingSubscription>,
    server_now_ms: i64,
    grace_ms: i64,
    ttl_ms: i64,
    signing_key: Option<&SigningKey>,
    default_quota_bytes: u64,
    default_max_devices: usize,
) -> EntitlementReply {
    let Some(sub) = sub else {
        return EntitlementReply {
            active: false,
            in_grace: false,
            status: "none".to_owned(),
            tier: None,
            current_period_end_ms: None,
            grace_until_ms: None,
            cancel_at_period_end: false,
            quota_bytes: Some(default_quota_bytes),
            max_devices: Some(default_max_devices),
            token: None,
            token_exp_ms: None,
        };
    };
    let grace_until = sub.current_period_end_ms.saturating_add(grace_ms.max(0));
    let status_allows = matches!(sub.status.as_str(), "active" | "trialing" | "past_due");
    let within_period = server_now_ms <= sub.current_period_end_ms;
    let within_grace = server_now_ms <= grace_until;
    let entitled = status_allows && within_grace;
    let in_grace = entitled && (!within_period || sub.status == "past_due");

    let quota_bytes = sub
        .quota_bytes
        .and_then(|v| u64::try_from(v).ok())
        .or(Some(default_quota_bytes));
    let max_devices = sub
        .max_devices
        .and_then(|v| usize::try_from(v).ok())
        .or(Some(default_max_devices));

    let (token, token_exp_ms) = if entitled {
        if let Some(sk) = signing_key {
            let exp_ms = if within_period {
                server_now_ms
                    .saturating_add(ttl_ms.max(60_000))
                    .min(sub.current_period_end_ms)
            } else {
                sub.current_period_end_ms
            };
            let claims = EntitlementClaims {
                v: 1,
                tier: sub.tier.clone(),
                exp_ms,
                quota_bytes,
                max_devices,
                chain_tag: Some(sub.chain_tag.clone()),
            };
            (Some(sign_entitlement_token(sk, &claims)), Some(exp_ms))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    EntitlementReply {
        active: entitled,
        in_grace,
        status: sub.status.clone(),
        tier: Some(sub.tier.clone()),
        current_period_end_ms: Some(sub.current_period_end_ms),
        grace_until_ms: Some(grace_until),
        cancel_at_period_end: sub.cancel_at_period_end,
        quota_bytes,
        max_devices,
        token,
        token_exp_ms,
    }
}

pub async fn process_stripe_webhook(
    store: &RelayStore,
    stripe: &StripeClient,
    event: &Value,
) -> Result<bool, BillingError> {
    let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
    let event_created = event.get("created").and_then(Value::as_i64).unwrap_or(0);
    let Some(obj) = event.pointer("/data/object") else {
        return Ok(false);
    };
    let tier = stripe.config().tier.clone();
    let now = now_ms();

    match event_type {
        "checkout.session.completed" => {
            let chain_tag = extract_chain_tag(obj);
            let customer_id = json_id(obj.get("customer"));
            let subscription_id = json_id(obj.get("subscription"));
            let resolved_chain = match chain_tag {
                Some(tag) => Some(tag),
                None => {
                    store
                        .find_billing_chain_tag(subscription_id.as_deref(), customer_id.as_deref())
                        .await?
                }
            };
            let Some(chain_tag) = resolved_chain else {
                return Ok(false);
            };
            let mut status = "active".to_owned();
            let mut period_end_ms = now.saturating_add(FALLBACK_PERIOD_MS);
            let mut cancel_at_period_end = false;
            if let Some(sub_id) = &subscription_id
                && let Ok(sub_obj) = stripe.fetch_subscription(sub_id).await
            {
                if let Some(s) = sub_obj.get("status").and_then(Value::as_str) {
                    status = s.to_owned();
                }
                let (end_ms, cancel) = subscription_period(&sub_obj);
                period_end_ms = end_ms.unwrap_or(period_end_ms);
                cancel_at_period_end = cancel;
            }
            let record = BillingSubscription {
                chain_tag,
                stripe_customer_id: customer_id,
                stripe_subscription_id: subscription_id,
                status,
                tier,
                current_period_end_ms: period_end_ms,
                cancel_at_period_end,
                quota_bytes: None,
                max_devices: None,
                last_event_created: event_created,
                updated_at_ms: now,
            };
            store.upsert_billing_subscription(record).await?;
            Ok(true)
        }
        "customer.subscription.created"
        | "customer.subscription.updated"
        | "customer.subscription.deleted" => {
            let subscription_id = json_id(obj.get("id"));
            let customer_id = json_id(obj.get("customer"));
            let chain_tag = match extract_chain_tag(obj) {
                Some(tag) => Some(tag),
                None => {
                    store
                        .find_billing_chain_tag(subscription_id.as_deref(), customer_id.as_deref())
                        .await?
                }
            };
            let Some(chain_tag) = chain_tag else {
                return Ok(false);
            };
            let status = if event_type == "customer.subscription.deleted" {
                "canceled".to_owned()
            } else {
                obj.get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("active")
                    .to_owned()
            };
            let (end_ms, cancel_at_period_end) = subscription_period(obj);
            let period_end_ms = end_ms.unwrap_or_else(|| now.saturating_add(FALLBACK_PERIOD_MS));
            let record = BillingSubscription {
                chain_tag,
                stripe_customer_id: customer_id,
                stripe_subscription_id: subscription_id,
                status,
                tier,
                current_period_end_ms: period_end_ms,
                cancel_at_period_end,
                quota_bytes: None,
                max_devices: None,
                last_event_created: event_created,
                updated_at_ms: now,
            };
            store.upsert_billing_subscription(record).await?;
            Ok(true)
        }
        "invoice.paid" | "invoice.payment_failed" => {
            let subscription_id = json_id(obj.get("subscription"))
                .or_else(|| json_id(obj.pointer("/parent/subscription_details/subscription")));
            let customer_id = json_id(obj.get("customer"));
            let chain_tag = match extract_chain_tag(obj).or_else(|| {
                obj.pointer("/parent/subscription_details/metadata/chain_tag")
                    .and_then(Value::as_str)
                    .filter(|s| is_tag(s))
                    .map(str::to_owned)
            }) {
                Some(tag) => Some(tag),
                None => {
                    store
                        .find_billing_chain_tag(subscription_id.as_deref(), customer_id.as_deref())
                        .await?
                }
            };
            let Some(chain_tag) = chain_tag else {
                return Ok(false);
            };
            let existing = store.get_billing_subscription(&chain_tag).await?;
            let mut status = if event_type == "invoice.paid" {
                "active".to_owned()
            } else {
                "past_due".to_owned()
            };
            let mut period_end_ms = existing
                .as_ref()
                .map(|s| s.current_period_end_ms)
                .or_else(|| {
                    obj.pointer("/lines/data/0/period/end")
                        .and_then(Value::as_i64)
                        .map(|secs| secs.saturating_mul(1000))
                })
                .unwrap_or_else(|| now.saturating_add(FALLBACK_PERIOD_MS));
            let mut cancel_at_period_end = existing
                .as_ref()
                .map(|s| s.cancel_at_period_end)
                .unwrap_or(false);
            if let Some(sub_id) = &subscription_id
                && let Ok(sub_obj) = stripe.fetch_subscription(sub_id).await
            {
                if let Some(s) = sub_obj.get("status").and_then(Value::as_str) {
                    status = s.to_owned();
                }
                let (end_ms, cancel) = subscription_period(&sub_obj);
                period_end_ms = end_ms.unwrap_or(period_end_ms);
                if sub_obj.get("cancel_at").is_some()
                    || sub_obj.get("cancel_at_period_end").is_some()
                {
                    cancel_at_period_end = cancel;
                }
            }
            let record = BillingSubscription {
                chain_tag,
                stripe_customer_id: customer_id,
                stripe_subscription_id: subscription_id,
                status,
                tier,
                current_period_end_ms: period_end_ms,
                cancel_at_period_end,
                quota_bytes: existing.as_ref().and_then(|s| s.quota_bytes),
                max_devices: existing.as_ref().and_then(|s| s.max_devices),
                last_event_created: event_created,
                updated_at_ms: now,
            };
            store.upsert_billing_subscription(record).await?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn extract_chain_tag(obj: &Value) -> Option<String> {
    obj.pointer("/metadata/chain_tag")
        .and_then(Value::as_str)
        .or_else(|| obj.get("client_reference_id").and_then(Value::as_str))
        .filter(|s| is_tag(s))
        .map(str::to_owned)
}

fn subscription_period(obj: &Value) -> (Option<i64>, bool) {
    let end_secs = obj
        .get("current_period_end")
        .and_then(Value::as_i64)
        .or_else(|| {
            obj.pointer("/items/data/0/current_period_end")
                .and_then(Value::as_i64)
        });
    let cancel_at = obj.get("cancel_at").and_then(Value::as_i64);
    let cancel_at_period_end = obj.get("cancel_at_period_end").and_then(Value::as_bool)
        == Some(true)
        || cancel_at.is_some_and(|secs| secs > 0 && Some(secs) == end_secs);
    (
        end_secs.map(|secs| secs.saturating_mul(1000)),
        cancel_at_period_end,
    )
}

fn json_id(val: Option<&Value>) -> Option<String> {
    let val = val?;
    if let Some(s) = val.as_str() {
        return (!s.is_empty()).then(|| s.to_owned());
    }
    val.get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_allowed_stripe_redirect(url: &str, expected_prefix: &str, api_base: &str) -> bool {
    if url.starts_with(expected_prefix) {
        return true;
    }
    (api_base.starts_with("http://127.0.0.1") || api_base.starts_with("http://localhost"))
        && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
}
