use ardia_sync_relay::auth::{canonical_signing_input, now_ms, sha256_hex};
use ardia_sync_relay::billing::sign_stripe_webhook_header;
use ardia_sync_relay::blobs::BlobStore;
use ardia_sync_relay::config::{RelayConfig, StripeConfig};
use ardia_sync_relay::http::AppState;
use ardia_sync_relay::hub::ServerFrame;
use ardia_sync_relay::store::{
    BillingSubscription, LATE_UPLOAD_WINDOW_MS, PushInput, RelayStore, StoreError,
};
use ardia_sync_relay::{bind_and_serve, build_state};
use axum::Router;
use axum::extract::{Path, RawQuery};
use axum::http::StatusCode as Status;
use axum::routing::{delete, get};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use parking_lot::Mutex;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;

const WEBHOOK_SECRET: &str = "whsec_deletion";

struct Device {
    id: &'static str,
    key: SigningKey,
}

impl Device {
    fn new(id: &'static str, seed: u8) -> Self {
        Self {
            id,
            key: SigningKey::from_bytes(&[seed; 32]),
        }
    }

    fn public(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.verifying_key().to_bytes())
    }

    async fn call(&self, base: &str, method: Method, path: &str, body: Value) -> (u16, Value) {
        let body = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        let at = now_ms();
        let message = canonical_signing_input(method.as_str(), path, at, &sha256_hex(&body));
        let signature = self.key.sign(message.as_bytes()).to_bytes();
        let reply = Client::new()
            .request(method, format!("{base}{path}"))
            .header("x-ardia-device", self.id)
            .header("x-ardia-timestamp", at.to_string())
            .header("x-ardia-signature", URL_SAFE_NO_PAD.encode(signature))
            .body(body)
            .send()
            .await
            .unwrap();
        let status = reply.status().as_u16();
        (status, reply.json().await.unwrap_or_default())
    }
}

#[derive(Default)]
struct Stripe {
    down: bool,
    canceled: Vec<String>,
}

fn stripe_subscription(id: &str, canceled: bool) -> String {
    json!({
        "id": id,
        "customer": "cus_1",
        "current_period_end": now_ms() / 1000 + 86_400,
        "status": if canceled { "canceled" } else { "active" },
    })
    .to_string()
}

async fn stripe() -> (String, Arc<Mutex<Stripe>>) {
    let stripe = Arc::new(Mutex::new(Stripe::default()));
    let (reads, cancels) = (stripe.clone(), stripe.clone());
    let app = Router::new().route(
        "/v1/subscriptions/{id}",
        get(move |Path(id): Path<String>| async move {
            let stripe = reads.lock();
            if stripe.down {
                return (Status::SERVICE_UNAVAILABLE, "{}".to_owned());
            }
            let canceled = stripe.canceled.contains(&id);
            (Status::OK, stripe_subscription(&id, canceled))
        })
        .delete(move |Path(id): Path<String>| async move {
            let mut stripe = cancels.lock();
            if stripe.down {
                return (Status::SERVICE_UNAVAILABLE, "{}".to_owned());
            }
            if stripe.canceled.contains(&id) {
                return (Status::NOT_FOUND, "{}".to_owned());
            }
            stripe.canceled.push(id.clone());
            (Status::OK, stripe_subscription(&id, true))
        }),
    );
    (serve(app).await, stripe)
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

async fn relay(api_base: String) -> (String, AppState) {
    let mut config = RelayConfig::for_tests("http://127.0.0.1".to_owned());
    config.port = 0;
    config.stripe = Some(StripeConfig {
        secret_key: "sk_test_mock".to_owned(),
        webhook_secret: WEBHOOK_SECRET.to_owned(),
        price_id: "price_sync".to_owned(),
        success_url: "http://127.0.0.1/success".to_owned(),
        cancel_url: "http://127.0.0.1/cancel".to_owned(),
        portal_return_url: "http://127.0.0.1/success".to_owned(),
        api_base,
        tier: "pro".to_owned(),
    });
    let state = build_state(config).await.unwrap();
    let (address, _) = bind_and_serve(state.clone()).await.unwrap();
    (format!("http://{address}"), state)
}

fn paid(chain: &str, id: &str) -> BillingSubscription {
    BillingSubscription {
        chain_tag: chain.to_owned(),
        stripe_customer_id: Some("cus_1".to_owned()),
        stripe_subscription_id: Some(id.to_owned()),
        status: "active".to_owned(),
        tier: "pro".to_owned(),
        current_period_end_ms: now_ms() + 86_400_000,
        cancel_at_period_end: false,
        quota_bytes: None,
        max_devices: None,
        last_event_created: 1,
        updated_at_ms: now_ms(),
    }
}

fn upload(chain: &str, seq: i64, bytes: Vec<u8>) -> PushInput {
    PushInput {
        chain_tag: chain.to_owned(),
        scope_tag: "scope".to_owned(),
        device_id: "mac".to_owned(),
        file_id: format!("file-{seq}"),
        client_seq: seq,
        expected_prev_seq: None,
        cursor_seq: None,
        key_epoch: 1,
        sha256: sha256_hex(&bytes),
        bytes,
        quota_override: None,
    }
}

#[tokio::test]
async fn deleting_synced_data_cancels_billing_first_and_closes_the_chain_for_good() {
    let (api_base, stripe) = stripe().await;
    let (base, state) = relay(api_base).await;
    let chain = "deletedchain1111111111111a";
    let mac = Device::new("mac", 1);
    let phone = Device::new("phone", 2);
    let outsider = Device::new("outsider", 3);
    let root = format!("/v1/chains/{chain}");
    let hello = format!("{root}/hello");
    let boot_path = format!("{root}/bootstrap");
    let bootstrap = json!({
        "device_id": mac.id,
        "ed25519_pub": mac.public(),
        "recovery_pub": outsider.public(),
    });
    let boot = mac.call(&base, Method::POST, &boot_path, bootstrap.clone());
    assert_eq!(boot.await.0, 201);
    state
        .store
        .enroll_device(chain, phone.id, &phone.public(), None, None, None)
        .await
        .unwrap();
    state
        .store
        .upsert_billing_subscription(paid(chain, "sub_1"), true)
        .await
        .unwrap();
    let (_, mut stream) = state
        .hub
        .register(chain, phone.id, "session", false)
        .unwrap();

    let refused = outsider.call(&base, Method::DELETE, &root, Value::Null);
    assert_eq!(refused.await.0, 401);
    stripe.lock().down = true;
    let (status, body) = mac.call(&base, Method::DELETE, &root, Value::Null).await;
    assert_eq!(
        (status, &body["error"]),
        (502, &json!("stripe_unavailable"))
    );
    let kept = phone.call(&base, Method::GET, &hello, Value::Null);
    assert_eq!(kept.await.0, 200);

    stripe.lock().down = false;
    let (status, body) = mac.call(&base, Method::DELETE, &root, Value::Null).await;
    assert_eq!((status, &body["ok"]), (200, &json!(true)));
    assert_eq!(stripe.lock().canceled, ["sub_1"]);
    assert!(matches!(
        *stream.recv().await.unwrap(),
        ServerFrame::Revoked
    ));
    let portal = format!("{root}/billing/portal");
    let entitlement = format!("{root}/billing/entitlement");
    let key = json!({ "ed25519_pub": outsider.public() });
    for (device, method, path, body) in [
        (&mac, Method::DELETE, &root, Value::Null),
        (&phone, Method::GET, &hello, Value::Null),
        (&mac, Method::POST, &boot_path, bootstrap),
        (&outsider, Method::POST, &portal, key.clone()),
        (&outsider, Method::POST, &entitlement, key),
    ] {
        let (status, body) = device.call(&base, method, path, body).await;
        assert_eq!(
            (status, &body["error"]),
            (404, &json!("chain_not_found")),
            "{path}"
        );
    }

    for id in ["sub_1", "sub_late"] {
        let event = json!({
            "id": "evt_late",
            "type": "checkout.session.completed",
            "created": now_ms() / 1000,
            "data": {"object": {
                "id": "cs_late",
                "customer": "cus_1",
                "subscription": id,
                "client_reference_id": chain,
                "metadata": {"chain_tag": chain},
            }},
        });
        let body = event.to_string().into_bytes();
        let signature = sign_stripe_webhook_header(WEBHOOK_SECRET, now_ms() / 1000, &body);
        let reply = Client::new()
            .post(format!("{base}/v1/billing/stripe/webhook"))
            .header("stripe-signature", signature)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
    }
    assert_eq!(stripe.lock().canceled, ["sub_1", "sub_late"]);
}

#[tokio::test]
async fn deleted_files_are_swept_until_no_late_upload_can_remain() {
    let seen = Arc::new(Mutex::new((Status::INTERNAL_SERVER_ERROR, Vec::new())));
    let filer = seen.clone();
    let remove = move |Path(chain): Path<String>, RawQuery(query): RawQuery| async move {
        let mut filer = filer.lock();
        filer.1.push((chain, query.unwrap_or_default()));
        filer.0
    };
    let app = Router::new().route("/buckets/sync-blobs/{chain}", delete(remove));
    let blobs = BlobStore::seaweed(serve(app).await).unwrap();
    let store = RelayStore::memory(blobs, RelayConfig::for_tests("http://127.0.0.1".to_owned()));
    store
        .bootstrap_chain("gone", "mac", "key", "recovery", None, None)
        .await
        .unwrap();
    store.delete_chain("gone", "mac").await.unwrap();
    let now = now_ms();
    let late = now + LATE_UPLOAD_WINDOW_MS;
    assert!(store.purge_deleted_blobs(late).await.is_err());
    seen.lock().0 = Status::NO_CONTENT;
    store.purge_deleted_blobs(now).await.unwrap();
    store.purge_deleted_blobs(late).await.unwrap();
    store.purge_deleted_blobs(late).await.unwrap();
    let request = ("gone".to_owned(), "recursive=true".to_owned());
    assert_eq!(seen.lock().1, vec![request; 3]);
}

#[tokio::test]
async fn a_deleted_chain_loses_every_record_and_leaves_other_chains_alone() {
    let config = RelayConfig::for_tests("http://127.0.0.1".to_owned());
    let blobs = BlobStore::memory();
    let gone = uuid::Uuid::new_v4().to_string();
    let kept = uuid::Uuid::new_v4().to_string();
    let large = vec![7; config.inline_max_bytes + 1];
    let url = std::env::var("ARDIA_RELAY_TEST_PG_SOCKET")
        .ok()
        .map(|path| format!("host={path} dbname=postgres"));
    let store = match &url {
        Some(url) => RelayStore::postgres(url, blobs.clone(), config, gone.clone())
            .await
            .unwrap(),
        None => RelayStore::memory(blobs.clone(), config),
    };
    for chain in [&gone, &kept] {
        store
            .bootstrap_chain(chain, "mac", "key", "recovery", None, None)
            .await
            .unwrap();
        for (seq, bytes) in [(1, large.clone()), (2, vec![1])] {
            store.push_op(upload(chain, seq, bytes)).await.unwrap();
        }
    }
    let slot = store
        .pair_open(&gone, "mac", "offer".into(), 120_000)
        .await
        .unwrap();
    assert!(matches!(
        store.delete_chain(&gone, "phone").await,
        Err(StoreError::Unauthorized)
    ));
    store.delete_chain(&gone, "mac").await.unwrap();
    let late = format!("{gone}/scope/late");
    blobs.put(&late, vec![1]).await.unwrap();
    store.purge_deleted_blobs(now_ms()).await.unwrap();

    assert!(blobs.get(&late).await.is_err());
    assert!(blobs.get(&format!("{gone}/scope/file-1")).await.is_err());
    assert!(store.chain_deleted(&gone).await.unwrap());
    assert!(store.pair_poll(&slot.slot_id, true).await.is_err());
    assert!(matches!(
        store.push_op(upload(&gone, 3, large.clone())).await,
        Err(StoreError::ChainNotFound)
    ));
    assert!(matches!(
        store
            .bootstrap_chain(&gone, "mac", "key", "recovery", None, None)
            .await,
        Err(StoreError::ChainNotFound)
    ));
    if let Some(url) = &url {
        let (client, connection) = tokio_postgres::connect(url, tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        for table in [
            "chains",
            "devices",
            "scopes",
            "ops",
            "device_seqs",
            "pairing_slots",
        ] {
            let query = format!("SELECT COUNT(*) FROM {table} WHERE chain_tag = $1");
            let left: i64 = client.query_one(&query, &[&gone]).await.unwrap().get(0);
            assert_eq!(left, 0, "{table}");
        }
    }
    assert!(!store.chain_deleted(&kept).await.unwrap());
    assert_eq!(
        store.get_blob(&kept, "scope", "file-1").await.unwrap(),
        large
    );
    assert_eq!(store.hello(&kept, "mac").await.unwrap().scopes.len(), 1);
}
