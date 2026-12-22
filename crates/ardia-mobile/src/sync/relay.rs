use std::io::{Cursor, Read};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_crypto::{Backend, Crypto, KEY_BYTES, NONCE_BYTES, TAG_BYTES};
use ardia_mobile_store::now_ms;
use ardia_mobile_sync::SyncError;
use ardia_mobile_sync::relay::{RelayFolder, checked_origin};
use ardia_sync_core::{SyncKeys, is_tag};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use curve25519_dalek::{constants::X25519_BASEPOINT, montgomery::MontgomeryPoint};
use ed25519_dalek::SigningKey;
use reqwest::blocking::{Body, Client, RequestBuilder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::core::Core;
use crate::error::{CoreError, CoreResult, InvalidReason, SyncCode};
use crate::worker::Lane;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_secs(2);
const MAX_REPLY: u64 = 8192;
const MAX_DEVICE_ID: usize = 128;
const BOX_OVERHEAD: usize = NONCE_BYTES + KEY_BYTES + TAG_BYTES;
type Secret = Zeroizing<[u8; KEY_BYTES]>;

#[derive(Default, Zeroize, uniffi::Record)]
pub struct RelayEnrollment {
    pub device_id: String,
    pub root: Vec<u8>,
    pub signing_seed: Vec<u8>,
}

#[uniffi::export]
impl Core {
    pub async fn join_sync_relay(
        &self,
        origin: String,
        code: String,
        device_name: String,
    ) -> CoreResult<RelayEnrollment> {
        let code = normalized_code(Zeroizing::new(code))?;
        let origin = checked_origin(&origin)?;
        super::checked_text(&device_name, "device name")?;
        if device_name.trim().is_empty() {
            return Err(CoreError::invalid("device name", InvalidReason::Empty));
        }
        self.inner.worker.ensure_open()?;
        let lane = Lane::new("ardia-pair")?;
        let pending = Arc::new(());
        let alive = Arc::downgrade(&pending);
        let inner = Arc::clone(&self.inner);
        let mut enrollment = lane
            .run(move || {
                join(&origin, &code, &device_name, || {
                    alive.upgrade().ok_or(CoreError::Cancelled)?;
                    inner.worker.ensure_open()
                })
            })
            .await?;
        self.inner.worker.ensure_open()?;
        Ok(std::mem::take(&mut *enrollment))
    }
}

fn normalized_code(mut code: Zeroizing<String>) -> CoreResult<Zeroizing<String>> {
    super::checked_text(&code, "pairing code")?;
    code.retain(|c| c != '-' && c != ' ');
    code.make_ascii_uppercase();
    if code.len() != 6
        || !code
            .bytes()
            .all(|b| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&b))
    {
        return Err(CoreError::invalid("pairing code", InvalidReason::Malformed));
    }
    Ok(code)
}

#[derive(Serialize)]
struct Join<'a> {
    code: &'a str,
    device_name: &'a str,
    ed25519_pub: String,
    joiner_payload: String,
}

#[derive(Deserialize)]
struct PairingSlot {
    slot_id: String,
    opener_payload: String,
    expires_at_ms: i64,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Poll {
    Waiting,
    Joined,
    Confirmed(Approval),
}

#[derive(Deserialize)]
struct Approval {
    chain_tag: String,
    confirm_bundle: String,
}

fn await_approval(
    remaining: impl Fn() -> Duration,
    mut poll: impl FnMut(Duration) -> CoreResult<Poll>,
    wait: impl Fn(Duration),
) -> CoreResult<Approval> {
    loop {
        let timeout = REQUEST_TIMEOUT.min(remaining());
        if timeout.is_zero() {
            return Err(CoreError::Sync {
                code: SyncCode::FolderTimedOut,
            });
        }
        match poll(timeout)? {
            Poll::Waiting | Poll::Joined => wait(POLL_INTERVAL.min(remaining())),
            Poll::Confirmed(approval) => return Ok(approval),
        }
    }
}

fn request<T: DeserializeOwned>(request: RequestBuilder) -> CoreResult<T> {
    let unavailable = CoreError::Sync {
        code: SyncCode::FolderUnavailable,
    };
    let response = request.send().map_err(|e| {
        if e.is_timeout() {
            CoreError::Sync {
                code: SyncCode::FolderTimedOut,
            }
        } else {
            unavailable.clone()
        }
    })?;
    if !response.status().is_success() {
        return Err(if response.status().is_client_error() {
            SyncError::Refused.into()
        } else {
            unavailable
        });
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_REPLY + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable)?;
    if bytes.len() as u64 > MAX_REPLY {
        return Err(CoreError::Sync {
            code: SyncCode::FolderTooLarge,
        });
    }
    serde_json::from_slice(&bytes).map_err(|_| SyncError::Sealed.into())
}

fn random_secret() -> CoreResult<Secret> {
    let mut secret = Zeroizing::new([0; KEY_BYTES]);
    Backend::fill_random(&mut *secret).map_err(|_| SyncError::Random)?;
    Ok(secret)
}

fn pairing_key(
    slot: &PairingSlot,
    code: &str,
    secret: &[u8; KEY_BYTES],
    public: &[u8; KEY_BYTES],
) -> CoreResult<Secret> {
    let id = Uuid::try_parse(&slot.slot_id).map_err(|_| SyncError::Sealed)?;
    if id.to_string() != slot.slot_id {
        return Err(SyncError::Sealed.into());
    }
    let opener: [u8; KEY_BYTES] = URL_SAFE_NO_PAD
        .decode(&slot.opener_payload)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(SyncError::Sealed)?;
    let shared = Zeroizing::new(MontgomeryPoint(opener).mul_clamped(*secret).to_bytes());
    if shared.iter().all(|&b| b == 0) {
        return Err(SyncError::Sealed.into());
    }
    let mut salt = Zeroizing::new(Vec::with_capacity(
        code.len() + slot.slot_id.len() + 2 * KEY_BYTES,
    ));
    salt.extend_from_slice(code.as_bytes());
    salt.extend_from_slice(slot.slot_id.as_bytes());
    salt.extend_from_slice(&opener);
    salt.extend_from_slice(public);
    let mut key = Zeroizing::new([0; KEY_BYTES]);
    Backend::hkdf_sha256(&*shared, &salt, b"ardia-sync-pair-cdk/v2", &mut *key)
        .map_err(|_| SyncError::Keys)?;
    Ok(key)
}

fn open_bundle(
    key: &[u8; KEY_BYTES],
    slot_id: &str,
    chain_tag: &str,
    bundle: &str,
    signing_seed: &[u8; KEY_BYTES],
) -> CoreResult<Zeroizing<RelayEnrollment>> {
    let raw = URL_SAFE_NO_PAD
        .decode(bundle)
        .map_err(|_| SyncError::Sealed)?;
    if !is_tag(chain_tag) || !(BOX_OVERHEAD + 1..=BOX_OVERHEAD + MAX_DEVICE_ID).contains(&raw.len())
    {
        return Err(SyncError::Sealed.into());
    }
    let (nonce, sealed) = raw
        .split_first_chunk::<NONCE_BYTES>()
        .ok_or(SyncError::Sealed)?;
    let aad = format!("{slot_id}:{chain_tag}");
    let plain = Backend::aes256gcm_open(key, nonce, aad.as_bytes(), sealed)
        .map_err(|_| SyncError::Sealed)?;
    let (root, id) = plain
        .split_first_chunk::<KEY_BYTES>()
        .ok_or(SyncError::Sealed)?;
    if SyncKeys::from_relay_sync_root(root).chain_tag() != chain_tag
        || id.is_empty()
        || !id
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(SyncError::Sealed.into());
    }
    Ok(Zeroizing::new(RelayEnrollment {
        device_id: String::from_utf8(id.to_vec()).map_err(|_| SyncError::Sealed)?,
        root: root.to_vec(),
        signing_seed: signing_seed.to_vec(),
    }))
}

fn join(
    origin: &str,
    code: &str,
    device_name: &str,
    check: impl Fn() -> CoreResult<()>,
) -> CoreResult<Zeroizing<RelayEnrollment>> {
    let client = Client::builder()
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|_| CoreError::Sync {
            code: SyncCode::FolderUnavailable,
        })?;
    let signing_seed = random_secret()?;
    let secret = random_secret()?;
    let public = X25519_BASEPOINT.mul_clamped(*secret).to_bytes();
    let join = Join {
        code,
        device_name,
        ed25519_pub: URL_SAFE_NO_PAD.encode(
            SigningKey::from_bytes(&signing_seed)
                .verifying_key()
                .as_bytes(),
        ),
        joiner_payload: URL_SAFE_NO_PAD.encode(public),
    };
    let body = Zeroizing::new(serde_json::to_vec(&join).map_err(|_| SyncError::Refused)?);
    let len = body.len() as u64;
    check()?;
    let slot: PairingSlot = request(
        client
            .post(format!("{origin}/v1/pair/join"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(Body::sized(Cursor::new(body), len)),
    )?;
    let key = pairing_key(&slot, code, &secret, &public)?;
    drop(secret);
    let lifetime = slot
        .expires_at_ms
        .saturating_sub(now_ms())
        .clamp(0, 180_000);
    let deadline = Instant::now() + Duration::from_millis(lifetime.unsigned_abs());
    let poll = format!("{origin}/v1/pair/{}/poll?consume=true", slot.slot_id);
    let approval = await_approval(
        || deadline.saturating_duration_since(Instant::now()),
        |timeout| {
            check()?;
            request(client.get(&poll).timeout(timeout))
        },
        std::thread::sleep,
    )?;
    check()?;
    let enrollment = open_bundle(
        &key,
        &slot.slot_id,
        &approval.chain_tag,
        &approval.confirm_bundle,
        &signing_seed,
    )?;
    RelayFolder::new(
        origin,
        &enrollment.device_id,
        &enrollment.root,
        &enrollment.signing_seed,
    )?
    .verify_enrollment()?;
    Ok(enrollment)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::events::CoreEvent;
    use crate::tests::{config, path_text};
    use crate::{CachedSyncView, SyncStart, sync_store_at};

    #[tokio::test]
    async fn relay_session_reopens_offline_and_rejects_unsafe_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(config(dir.path(), None)).await.unwrap();
        let store = sync_store_at(path_text(dir.path())).unwrap();
        let root = vec![42; KEY_BYTES];
        let material = crate::sync_material_of(root.clone()).unwrap();
        let start = SyncStart {
            device_id: "relay_phone".into(),
            secret: material.clone(),
            folder_identity: "ardia-relay:https://relay.invalid".into(),
            chain_seen: true,
        };
        let unsafe_origin = "http://localhost@relay.invalid";
        assert!(
            core.join_sync_relay(unsafe_origin.into(), "AB34CD".into(), "Phone".into())
                .await
                .is_err()
        );
        assert!(
            core.start_relay_sync(
                start.clone(),
                unsafe_origin.into(),
                vec![9; KEY_BYTES],
                Arc::clone(&store)
            )
            .await
            .is_err()
        );
        let origin = "https://relay.invalid";
        assert!(
            core.start_relay_sync(
                start.clone(),
                origin.into(),
                vec![9; 31],
                Arc::clone(&store)
            )
            .await
            .is_err()
        );
        let started = core
            .start_relay_sync(start, origin.into(), vec![9; KEY_BYTES], store)
            .await
            .unwrap();
        assert_eq!(started.cached, CachedSyncView::Missing);
        assert!(started.session.chain_seen());
        assert_eq!(started.session.device_id(), "relay_phone");
        let seal = |secret| {
            started.session.seal_password(
                "test".into(),
                "https://example.invalid".into(),
                "phone".into(),
                secret,
            )
        };
        assert!(seal(material).await.is_err());
        assert!(seal(root).await.is_ok());
        started.session.retire().await.unwrap();
        core.close().await.unwrap();
    }

    #[tokio::test]
    async fn a_watched_session_tells_the_app_once_per_connection_until_it_stops_watching() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(config(dir.path(), None)).await.unwrap();
        let store = sync_store_at(path_text(dir.path())).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (closed, gone) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let hello = r#"{"type":"hello"}"#;
            socket
                .send(tungstenite::Message::Text(hello.into()))
                .unwrap();
            while socket.read().is_ok() {}
            listener.set_nonblocking(true).unwrap();
            closed.send(listener.accept().is_err()).unwrap();
        });
        let start = SyncStart {
            device_id: "relay_phone".into(),
            secret: vec![42; KEY_BYTES],
            folder_identity: format!("ardia-relay:{origin}"),
            chain_seen: true,
        };
        let session = core
            .start_relay_sync(start, origin, vec![9; KEY_BYTES], store)
            .await
            .unwrap()
            .session;
        let events = core.events();
        session.watch_changes();
        session.watch_changes();
        assert_eq!(events.next().await, Some(CoreEvent::SyncChangesWaiting));
        session.stop_watching();
        assert!(gone.await.unwrap(), "a second watch opened a connection");
        session.retire().await.unwrap();
        core.close().await.unwrap();
    }

    #[test]
    fn desktop_pairing_binds_code_slot_chain_and_device() {
        let mut slot = PairingSlot {
            slot_id: "517965bd-578b-44e2-8164-c8daad4e7f49".into(),
            opener_payload: "pOCSkrZRwni5dyxWn1-puxPZBrRqtoyd-dwrRAn4ogk".into(),
            expires_at_ms: 0,
        };
        let chain = "nzgnslrsv46xyjmcfzv5inuc3y";
        let bundle = "KioqKioqKioqKioqBLORvSBZng4xwI28j8DkFuv0FjouFy1immvDBPPi_h7ybuRYmgaES8ptfPfUqBw4TGjhdwcELw";
        let invalid_device = "BQUFBQUFBQUFBQUFQ9rPLt0DdwwcmflsSAjT1sd45yA7i9zwpM44_fHtkiFGJmAB6-ymNUQZ47tYb3rfY13f3A";
        let wrong_root = "KysrKysrKysrKysrgoaWAqTDexgU03wbprIdSwjUQozaxn3dvPh0ZIvfs0h7kE4xbvCDJD7xmBUix_AJG3M0C_zIpQ";
        let public = X25519_BASEPOINT.mul_clamped([2; 32]).to_bytes();
        let code = normalized_code(Zeroizing::new(" ab3-4cd ".into())).unwrap();
        let key = pairing_key(&slot, &code, &[2; 32], &public).unwrap();
        let opened = open_bundle(&key, &slot.slot_id, chain, bundle, &[9; 32]).unwrap();
        assert_eq!(opened.device_id, "phone_1");
        assert_eq!(opened.root, [42; 32]);
        assert_eq!(opened.signing_seed, [9; 32]);
        for invalid in [invalid_device, wrong_root, "AA"] {
            assert!(open_bundle(&key, &slot.slot_id, chain, invalid, &[9; 32]).is_err());
        }
        let wrong = pairing_key(&slot, "AB34CE", &[2; 32], &public).unwrap();
        assert!(open_bundle(&wrong, &slot.slot_id, chain, bundle, &[9; 32]).is_err());
        slot.slot_id.push_str("/../");
        assert!(pairing_key(&slot, &code, &[2; 32], &public).is_err());
        slot.slot_id.truncate(36);
        slot.opener_payload = URL_SAFE_NO_PAD.encode([0; 32]);
        assert!(pairing_key(&slot, &code, &[2; 32], &public).is_err());
        for invalid in ["", "ABC12O", "AB34C", "AB34CDE", "AB/34CD"] {
            assert!(normalized_code(Zeroizing::new(invalid.into())).is_err());
        }
    }

    #[test]
    fn approval_waits_only_for_live_slots_and_stops_at_confirmation() {
        let remaining = Cell::new(Duration::from_secs(5));
        let wait = |duration| remaining.set(remaining.get().checked_sub(duration).unwrap());
        let mut replies = [
            r#"{"status":"waiting"}"#,
            r#"{"status":"joined","chain_tag":null}"#,
            r#"{"status":"confirmed","chain_tag":"chain","confirm_bundle":"sealed"}"#,
        ]
        .into_iter();
        let answer = await_approval(
            || remaining.get(),
            |timeout| {
                assert_eq!(timeout, remaining.get());
                Ok(serde_json::from_str(replies.next().unwrap()).unwrap())
            },
            wait,
        )
        .unwrap();
        assert_eq!(answer.confirm_bundle, "sealed");
        assert_eq!(remaining.get(), Duration::from_secs(1));
        assert!(matches!(
            await_approval(|| remaining.get(), |_| Ok(Poll::Joined), wait),
            Err(CoreError::Sync {
                code: SyncCode::FolderTimedOut
            })
        ));
        assert!(serde_json::from_str::<Poll>(r#"{"status":"confirmed"}"#).is_err());
    }
}
