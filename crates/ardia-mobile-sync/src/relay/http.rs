use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use reqwest::blocking::Client;
use reqwest::header::HeaderValue;
use reqwest::{Method, StatusCode, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use super::{LiveRelay, MAX_BLOB, RelayRefusal, invalid};
use crate::{FolderError, SyncError};

pub fn checked_origin(origin: &str) -> Result<String, SyncError> {
    let bad = || SyncError::Sync("Invalid sync relay origin.".into());
    let origin = origin.trim().trim_end_matches('/');
    let (_, authority) = origin.split_once("://").ok_or_else(bad)?;
    let url = Url::parse(origin).map_err(|_| bad())?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !url.has_host()
        || authority.contains(['/', '@', '\\', '?', '#'])
        || authority.chars().any(char::is_whitespace)
        || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
    {
        return Err(bad());
    }
    Ok(url.origin().ascii_serialization())
}

pub(super) struct Http {
    client: Client,
    base: String,
    pub(super) device_id: String,
    signing_key: SigningKey,
    entitlement: Option<HeaderValue>,
}

pub(super) fn signed(
    key: &SigningKey,
    method: &str,
    path: &str,
    hash: &str,
) -> Result<(String, String), FolderError> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| FolderError::Io("Check this device’s clock.".into()))?
        .as_millis()
        .to_string();
    let canonical = format!("{method}\n{path}\n{timestamp}\n{hash}");
    let signature = URL_SAFE_NO_PAD.encode(key.sign(canonical.as_bytes()).to_bytes());
    Ok((timestamp, signature))
}

pub(super) struct Reply {
    pub status: StatusCode,
    body: Vec<u8>,
}

#[derive(Deserialize)]
struct Failure {
    error: String,
}

#[derive(Deserialize)]
struct Entitlement {
    active: Option<bool>,
    token: Option<String>,
}

impl Reply {
    pub fn error_is(&self, code: &str) -> bool {
        serde_json::from_slice::<Failure>(&self.body).is_ok_and(|f| f.error == code)
    }

    pub fn decode<T: DeserializeOwned>(self) -> Result<T, FolderError> {
        serde_json::from_slice(&self.bytes()?).map_err(|_| invalid())
    }

    pub fn bytes(self) -> Result<Vec<u8>, FolderError> {
        let message = match self.status {
            StatusCode::OK | StatusCode::CREATED => return Ok(self.body),
            StatusCode::UNAUTHORIZED if self.error_is("unauthorized") => {
                return Err(RelayRefusal::Revoked.into());
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                "This device could not authenticate with the sync relay."
            }
            StatusCode::PAYMENT_REQUIRED if self.error_is("payment_required") => {
                return Err(RelayRefusal::PaymentRequired.into());
            }
            StatusCode::PAYMENT_REQUIRED => "Could not verify the Ardia Sync subscription.",
            StatusCode::NOT_FOUND if self.error_is("chain_not_found") => {
                "This sync chain was not found on the relay."
            }
            StatusCode::NOT_FOUND => "The sync relay no longer has that item.",
            StatusCode::PAYLOAD_TOO_LARGE if self.error_is("quota_exceeded") => {
                "Sync relay storage quota was reached."
            }
            StatusCode::PAYLOAD_TOO_LARGE => return Err(FolderError::TooLarge),
            StatusCode::TOO_MANY_REQUESTS => "The sync relay is rate limiting requests.",
            StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => {
                return Err(FolderError::TimedOut);
            }
            StatusCode::CONFLICT => "The sync log changed. Sync again to catch up.",
            _ => {
                return Err(FolderError::Io(format!(
                    "Sync relay request failed ({}).",
                    self.status.as_u16()
                )));
            }
        };
        Err(FolderError::Io(message.into()))
    }
}

pub(super) fn digest(body: &[u8]) -> String {
    format!("{:x}", Sha256::digest(body))
}

impl Http {
    pub fn new(origin: &str, chain: &str, device: &str, seed: &[u8]) -> Result<Self, SyncError> {
        let origin = checked_origin(origin)?;
        if !(1..=128).contains(&device.len())
            || !device
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(SyncError::Keys);
        }
        let signing_key = SigningKey::from_bytes(seed.try_into().map_err(|_| SyncError::Keys)?);
        let client = Client::builder()
            .use_rustls_tls()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| SyncError::Sync("Could not start the sync relay client.".into()))?;
        Ok(Self {
            client,
            base: format!("{origin}/v1/chains/{chain}"),
            device_id: device.to_owned(),
            signing_key,
            entitlement: None,
        })
    }

    pub fn live(&self) -> LiveRelay {
        LiveRelay::new(&self.base, &self.device_id, self.signing_key.clone())
    }

    pub fn request(
        &mut self,
        method: &Method,
        path: &str,
        body: &[u8],
        headers: &[(&str, String)],
        limit: u64,
    ) -> Result<Reply, FolderError> {
        let first = self.send(method, path, body, headers, limit)?;
        if first.status != StatusCode::PAYMENT_REQUIRED || first.error_is("payment_required") {
            return Ok(first);
        }
        let public = URL_SAFE_NO_PAD.encode(self.signing_key.verifying_key().to_bytes());
        let data = serde_json::json!({ "ed25519_pub": public }).to_string();
        let reply = self.send(
            &Method::POST,
            "billing/entitlement",
            data.as_bytes(),
            &[],
            64 * 1024,
        )?;
        let Entitlement { active, token } = reply.decode()?;
        if active == Some(false) && token.is_none() {
            return Err(RelayRefusal::PaymentRequired.into());
        }
        let Some(token) = token.filter(|s| !s.is_empty()) else {
            return Ok(first);
        };
        let mut value = HeaderValue::from_str(&token).map_err(|_| invalid())?;
        value.set_sensitive(true);
        if self.entitlement.as_ref() == Some(&value) {
            return Ok(first);
        }
        self.entitlement = Some(value);
        self.send(method, path, body, headers, limit)
    }

    fn send(
        &self,
        method: &Method,
        path: &str,
        body: &[u8],
        headers: &[(&str, String)],
        limit: u64,
    ) -> Result<Reply, FolderError> {
        let url = Url::parse(&format!("{}/{path}", self.base)).map_err(|_| invalid())?;
        let hash = digest(body);
        let (timestamp, signature) = signed(&self.signing_key, method.as_str(), url.path(), &hash)?;
        let mut request = self
            .client
            .request(method.clone(), url)
            .timeout(Duration::from_secs(12))
            .header("x-ardia-device", &self.device_id)
            .header("x-ardia-timestamp", timestamp)
            .header("x-ardia-signature", signature);
        if let Some(token) = &self.entitlement {
            request = request.header("x-ardia-entitlement", token);
        }
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        if !body.is_empty() {
            request = request
                .header("x-ardia-sha256", hash)
                .header("content-type", "application/octet-stream")
                .body(body.to_vec());
        }
        let response = request.send().map_err(|error| {
            if error.is_timeout() {
                FolderError::TimedOut
            } else {
                FolderError::Io("Could not reach the sync relay.".into())
            }
        })?;
        let status = response.status();
        let limit = if status.is_success() {
            limit.min(MAX_BLOB)
        } else {
            64 * 1024
        };
        if response.content_length().is_some_and(|len| len > limit) {
            return Err(FolderError::TooLarge);
        }
        let mut body = Vec::new();
        response
            .take(limit + 1)
            .read_to_end(&mut body)
            .map_err(|_| FolderError::TimedOut)?;
        if body.len() as u64 > limit {
            return Err(FolderError::TooLarge);
        }
        Ok(Reply { status, body })
    }
}
