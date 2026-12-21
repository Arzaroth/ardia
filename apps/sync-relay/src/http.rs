use crate::auth::{
    EntitlementClaims, EntitlementError, decode_signing_key, decode_verifying_key, is_device_id,
    is_tag, now_ms, sha256_hex, verify_entitlement_for_chain, verify_request_signature,
    verify_request_with_key,
};
use crate::billing::{PortalReply, StripeClient, evaluate_entitlement, process_stripe_webhook};
use crate::cache::PubKeyCache;
use crate::config::RelayConfig;
use crate::hub::{Hub, Notifications, RegisterError, ServerFrame};
use crate::rate::RateLimiter;
use crate::store::{CompactInput, PairConfirmInput, PushInput, RelayStore, StoreError};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{SigningKey, VerifyingKey};
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct RelayMetrics {
    pub ops_pushed: AtomicU64,
    pub payment_required: AtomicU64,
    pub rate_limited: AtomicU64,
    pub webhooks_processed: AtomicU64,
}

#[derive(Clone)]
pub struct AppState {
    pub config: RelayConfig,
    pub store: RelayStore,
    pub hub: Arc<Hub>,
    pub pubkey_cache: Arc<PubKeyCache>,
    pub entitlement_key: Option<VerifyingKey>,
    pub entitlement_signing_key: Option<SigningKey>,
    pub stripe: Option<Arc<StripeClient>>,
    pub device_limiter: Arc<RateLimiter>,
    pub pair_limiter: Arc<RateLimiter>,
    pub metrics: Arc<RelayMetrics>,
}

impl AppState {
    pub fn new(config: RelayConfig, store: RelayStore, hub: Arc<Hub>) -> Self {
        Self::with_cache(config, store, hub, Arc::new(PubKeyCache::default()))
    }

    pub fn with_cache(
        config: RelayConfig,
        store: RelayStore,
        hub: Arc<Hub>,
        pubkey_cache: Arc<PubKeyCache>,
    ) -> Self {
        let device_limiter = Arc::new(RateLimiter::per_minute(config.rate_limit_per_min));
        let pair_limiter = Arc::new(RateLimiter::per_minute(config.pair_rate_per_min));
        let entitlement_signing_key = config
            .entitlement_signing_key
            .as_deref()
            .and_then(decode_signing_key);
        let entitlement_key = config
            .entitlement_pubkey
            .as_deref()
            .and_then(decode_verifying_key)
            .or_else(|| {
                entitlement_signing_key
                    .as_ref()
                    .map(SigningKey::verifying_key)
            });
        let stripe = config
            .stripe
            .clone()
            .and_then(|cfg| StripeClient::new(cfg).ok())
            .map(Arc::new);
        AppState {
            config,
            store,
            hub,
            pubkey_cache,
            entitlement_key,
            entitlement_signing_key,
            stripe,
            device_limiter,
            pair_limiter,
            metrics: Arc::new(RelayMetrics::default()),
        }
    }
}

pub fn router(state: AppState) -> Router {
    let body_cap = state.config.max_blob_bytes.saturating_add(64 * 1024);
    Router::new()
        .route("/healthz", get(healthz))
        .route("/billing/success", get(billing_success_page))
        .route("/billing/cancel", get(billing_cancel_page))
        .route("/v1/billing/stripe/webhook", post(stripe_webhook))
        .route(
            "/v1/chains/{chain_tag}/billing/checkout",
            post(billing_checkout),
        )
        .route(
            "/v1/chains/{chain_tag}/billing/portal",
            post(billing_portal),
        )
        .route(
            "/v1/chains/{chain_tag}/billing/entitlement",
            post(billing_entitlement),
        )
        .route("/v1/chains/{chain_tag}/bootstrap", post(bootstrap_chain))
        .route("/v1/chains/{chain_tag}/recover", post(recover_chain))
        .route("/v1/chains/{chain_tag}", delete(delete_chain))
        .route("/v1/chains/{chain_tag}/hello", get(hello_chain))
        .route(
            "/v1/chains/{chain_tag}/scopes/{scope_tag}/ops",
            post(push_op).get(pull_ops).delete(delete_ops),
        )
        .route(
            "/v1/chains/{chain_tag}/scopes/{scope_tag}/blobs/{file_id}",
            get(get_blob),
        )
        .route(
            "/v1/chains/{chain_tag}/scopes/{scope_tag}/compact",
            post(compact_scope),
        )
        .route(
            "/v1/chains/{chain_tag}/devices",
            get(list_devices).post(enroll_device),
        )
        .route(
            "/v1/chains/{chain_tag}/devices/{target_device}",
            delete(revoke_device),
        )
        .route("/v1/chains/{chain_tag}/rotate-key", post(rotate_key))
        .route("/v1/chains/{chain_tag}/stream", get(stream_ws))
        .route("/v1/pair/open", post(pair_open))
        .route("/v1/pair/join", post(pair_join))
        .route("/v1/pair/{slot_id}/confirm", post(pair_confirm))
        .route("/v1/pair/{slot_id}/poll", get(pair_poll))
        .layer(DefaultBodyLimit::max(body_cap))
        .with_state(state)
}

async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    let (active_chains, ws_sessions) = state.hub.stats();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "active_chains": active_chains,
            "ws_sessions": ws_sessions,
            "pubkey_cache_entries": state.pubkey_cache.len(),
            "ops_pushed": state.metrics.ops_pushed.load(Ordering::Relaxed),
            "payment_required": state.metrics.payment_required.load(Ordering::Relaxed),
            "rate_limited": state.metrics.rate_limited.load(Ordering::Relaxed),
            "webhooks_processed": state.metrics.webhooks_processed.load(Ordering::Relaxed),
        })),
    )
}

struct AuthHeaders {
    device_id: String,
    timestamp_ms: i64,
    signature: String,
}

fn parse_auth_headers(headers: &HeaderMap) -> Option<AuthHeaders> {
    let device_id = headers.get("x-ardia-device")?.to_str().ok()?.to_owned();
    let timestamp_ms = headers
        .get("x-ardia-timestamp")?
        .to_str()
        .ok()?
        .parse::<i64>()
        .ok()?;
    let signature = headers.get("x-ardia-signature")?.to_str().ok()?.to_owned();
    if !is_device_id(&device_id) {
        return None;
    }
    Some(AuthHeaders {
        device_id,
        timestamp_ms,
        signature,
    })
}

fn require_entitlement(
    state: &AppState,
    headers: &HeaderMap,
    chain_tag: &str,
) -> Result<Option<EntitlementClaims>, Response> {
    let Some(issuer) = &state.entitlement_key else {
        return Ok(None);
    };
    let Some(token) = headers
        .get("x-ardia-entitlement")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
    else {
        state
            .metrics
            .payment_required
            .fetch_add(1, Ordering::Relaxed);
        return Err(error_json(
            StatusCode::PAYMENT_REQUIRED,
            "entitlement_required",
        ));
    };
    match verify_entitlement_for_chain(
        issuer,
        token,
        chain_tag,
        now_ms(),
        state.config.entitlement_grace_ms,
    ) {
        Ok(claims) => Ok(Some(claims)),
        Err(EntitlementError::Expired) => {
            state
                .metrics
                .payment_required
                .fetch_add(1, Ordering::Relaxed);
            Err(error_json(
                StatusCode::PAYMENT_REQUIRED,
                "entitlement_expired",
            ))
        }
        Err(EntitlementError::Missing) => {
            state
                .metrics
                .payment_required
                .fetch_add(1, Ordering::Relaxed);
            Err(error_json(
                StatusCode::PAYMENT_REQUIRED,
                "entitlement_required",
            ))
        }
        Err(EntitlementError::Invalid) => {
            state
                .metrics
                .payment_required
                .fetch_add(1, Ordering::Relaxed);
            Err(error_json(
                StatusCode::PAYMENT_REQUIRED,
                "entitlement_invalid",
            ))
        }
    }
}

async fn authenticate_device(
    state: &AppState,
    chain_tag: &str,
    headers: &HeaderMap,
    method: &str,
    path: &str,
    body: &[u8],
) -> Result<String, Response> {
    if !is_tag(chain_tag) {
        return Err(error_json(StatusCode::BAD_REQUEST, "invalid_chain_tag"));
    }
    let Some(auth) = parse_auth_headers(headers) else {
        return Err(error_json(StatusCode::UNAUTHORIZED, "missing_auth"));
    };
    let (cached, generation) = state.pubkey_cache.lookup(chain_tag, &auth.device_id);
    let verifying_key = if let Some(cached) = cached {
        cached
    } else {
        let pub_key = state
            .store
            .device_public_key(chain_tag, &auth.device_id)
            .await
            .map_err(store_err_response)?;
        let Some(decoded) = decode_verifying_key(&pub_key) else {
            return Err(error_json(StatusCode::UNAUTHORIZED, "invalid_signature"));
        };
        state
            .pubkey_cache
            .insert_if_current(chain_tag, &auth.device_id, decoded, generation);
        decoded
    };
    let body_hash = sha256_hex(body);
    if !verify_request_with_key(
        &verifying_key,
        method,
        path,
        auth.timestamp_ms,
        &body_hash,
        &auth.signature,
        now_ms(),
    ) {
        return Err(error_json(StatusCode::UNAUTHORIZED, "invalid_signature"));
    }
    if let Err(wait) = state
        .device_limiter
        .allow(&format!("{chain_tag}:{}", auth.device_id))
    {
        state.metrics.rate_limited.fetch_add(1, Ordering::Relaxed);
        return Err(rate_limited(wait.as_secs().max(1)));
    }
    Ok(auth.device_id)
}

fn client_ip(state: &AppState, headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    if let Some(header_name) = &state.config.client_ip_header
        && let Some(raw) = headers.get(header_name).and_then(|v| v.to_str().ok())
        && let Some(last) = raw.split(',').next_back().map(str::trim)
        && !last.is_empty()
    {
        return last.to_owned();
    }
    peer.map_or_else(|| "unknown".to_owned(), |addr| addr.ip().to_string())
}

#[derive(Deserialize)]
struct BootstrapRequest {
    device_id: String,
    ed25519_pub: String,
    recovery_pub: String,
    wrapped_cdk: Option<String>,
}

async fn bootstrap_chain(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_tag(&chain_tag) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_chain_tag");
    }
    let Ok(req) = serde_json::from_slice::<BootstrapRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if !is_device_id(&req.device_id)
        || decode_verifying_key(&req.ed25519_pub).is_none()
        || decode_verifying_key(&req.recovery_pub).is_none()
    {
        return error_json(StatusCode::BAD_REQUEST, "invalid_keys");
    }
    let Some(auth) = parse_auth_headers(&headers) else {
        return error_json(StatusCode::UNAUTHORIZED, "missing_auth");
    };
    if auth.device_id != req.device_id {
        return error_json(StatusCode::UNAUTHORIZED, "device_mismatch");
    }
    let path = format!("/v1/chains/{chain_tag}/bootstrap");
    let body_hash = sha256_hex(&body);
    if !verify_request_signature(
        &req.ed25519_pub,
        "POST",
        &path,
        auth.timestamp_ms,
        &body_hash,
        &auth.signature,
        now_ms(),
    ) {
        return error_json(StatusCode::UNAUTHORIZED, "invalid_signature");
    }
    let claims = match require_entitlement(&state, &headers, &chain_tag) {
        Ok(claims) => claims,
        Err(resp) => return resp,
    };
    let quota_override = claims
        .as_ref()
        .and_then(|c| c.quota_bytes)
        .and_then(|q| i64::try_from(q).ok());
    match state
        .store
        .bootstrap_chain(
            &chain_tag,
            &req.device_id,
            &req.ed25519_pub,
            &req.recovery_pub,
            req.wrapped_cdk,
            quota_override,
        )
        .await
    {
        Ok(created) => {
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (
                status,
                Json(json!({
                    "ok": true,
                    "created": created,
                    "relay_url": state.config.public_url,
                    "server_time_ms": now_ms(),
                })),
            )
                .into_response()
        }
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct RecoverRequest {
    device_id: String,
    ed25519_pub: String,
    wrapped_cdk: Option<String>,
}

async fn recover_chain(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_tag(&chain_tag) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_chain_tag");
    }
    let Ok(req) = serde_json::from_slice::<RecoverRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if !is_device_id(&req.device_id) || decode_verifying_key(&req.ed25519_pub).is_none() {
        return error_json(StatusCode::BAD_REQUEST, "invalid_keys");
    }
    let Some(auth) = parse_auth_headers(&headers) else {
        return error_json(StatusCode::UNAUTHORIZED, "missing_auth");
    };
    let recovery_pub = match state.store.recovery_public_key(&chain_tag).await {
        Ok(key) => key,
        Err(err) => return store_err_response(err),
    };
    let path = format!("/v1/chains/{chain_tag}/recover");
    let body_hash = sha256_hex(&body);
    if !verify_request_signature(
        &recovery_pub,
        "POST",
        &path,
        auth.timestamp_ms,
        &body_hash,
        &auth.signature,
        now_ms(),
    ) {
        return error_json(StatusCode::UNAUTHORIZED, "invalid_recovery_signature");
    }
    match state
        .store
        .enroll_device(
            &chain_tag,
            &req.device_id,
            &req.ed25519_pub,
            Some("recovery".to_owned()),
            req.wrapped_cdk,
            None,
        )
        .await
    {
        Ok(()) => {
            state.pubkey_cache.evict(&chain_tag, &req.device_id);
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "relay_url": state.config.public_url,
                    "server_time_ms": now_ms(),
                })),
            )
                .into_response()
        }
        Err(err) => store_err_response(err),
    }
}

async fn hello_chain(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/hello");
    let device_id = match authenticate_device(&state, &chain_tag, &headers, "GET", &path, &[]).await
    {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    match state.store.hello(&chain_tag, &device_id).await {
        Ok(hello) => (
            StatusCode::OK,
            Json(json!({
                "relay_url": state.config.public_url,
                "server_time_ms": now_ms(),
                "log_epoch": hello.log_epoch,
                "key_epoch": hello.key_epoch,
                "quota_bytes": hello.quota_bytes,
                "used_bytes": hello.used_bytes,
                "retention_days": state.config.retention_days,
                "wrapped_cdk": hello.wrapped_cdk,
                "scopes": hello.scopes,
            })),
        )
            .into_response(),
        Err(err) => store_err_response(err),
    }
}

async fn push_op(
    State(state): State<AppState>,
    Path((chain_tag, scope_tag)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_tag(&scope_tag) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_scope_tag");
    }
    let path = format!("/v1/chains/{chain_tag}/scopes/{scope_tag}/ops");
    let device_id =
        match authenticate_device(&state, &chain_tag, &headers, "POST", &path, &body).await {
            Ok(id) => id,
            Err(resp) => return resp,
        };
    let claims = match require_entitlement(&state, &headers, &chain_tag) {
        Ok(claims) => claims,
        Err(resp) => return resp,
    };
    let quota_override = claims
        .as_ref()
        .and_then(|c| c.quota_bytes)
        .and_then(|q| i64::try_from(q).ok());
    let Some(file_id) = headers
        .get("x-ardia-file-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| is_tag(s))
        .map(str::to_owned)
    else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_file_id");
    };
    let Some(client_seq) = headers
        .get("x-ardia-client-seq")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n > 0)
    else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_client_seq");
    };
    let expected_prev_seq = headers
        .get("x-ardia-expected-prev-seq")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok());
    let cursor_seq = headers
        .get("x-ardia-cursor-seq")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok());
    let key_epoch = headers
        .get("x-ardia-key-epoch")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(1);
    let actual_sha = sha256_hex(&body);
    if let Some(claimed) = headers.get("x-ardia-sha256").and_then(|v| v.to_str().ok())
        && claimed != actual_sha
    {
        return error_json(StatusCode::BAD_REQUEST, "sha256_mismatch");
    }
    let size_bytes = body.len() as i64;
    match state
        .store
        .push_op(PushInput {
            chain_tag: chain_tag.clone(),
            scope_tag: scope_tag.clone(),
            device_id: device_id.clone(),
            file_id: file_id.clone(),
            client_seq,
            expected_prev_seq,
            cursor_seq,
            key_epoch,
            sha256: actual_sha.clone(),
            bytes: body.to_vec(),
            quota_override,
        })
        .await
    {
        Ok(res) => {
            if !res.already_have {
                state.metrics.ops_pushed.fetch_add(1, Ordering::Relaxed);
                let sender = device_id.clone();
                state.hub.broadcast_except(
                    &chain_tag,
                    Some(&sender),
                    ServerFrame::Op {
                        scope_tag,
                        server_seq: res.server_seq,
                        file_id: res.file_id.clone(),
                        device_id,
                        client_seq,
                        sha256: actual_sha,
                        size_bytes,
                        key_epoch,
                        inline_b64: res.inline_b64,
                    },
                );
            }
            let status = if res.already_have {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            (
                status,
                Json(json!({
                    "already_have": res.already_have,
                    "server_seq": res.server_seq,
                    "file_id": res.file_id,
                    "server_time_ms": now_ms(),
                })),
            )
                .into_response()
        }
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct PullQuery {
    since: Option<i64>,
    epoch: Option<i64>,
    limit: Option<usize>,
}

async fn pull_ops(
    State(state): State<AppState>,
    Path((chain_tag, scope_tag)): Path<(String, String)>,
    Query(query): Query<PullQuery>,
    headers: HeaderMap,
) -> Response {
    if !is_tag(&scope_tag) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_scope_tag");
    }
    let path = format!("/v1/chains/{chain_tag}/scopes/{scope_tag}/ops");
    if let Err(resp) = authenticate_device(&state, &chain_tag, &headers, "GET", &path, &[]).await {
        return resp;
    }
    match state
        .store
        .pull_ops(
            &chain_tag,
            &scope_tag,
            query.since.unwrap_or(0),
            query.epoch,
            query.limit.unwrap_or(200),
        )
        .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct DeleteOpsRequest {
    file_ids: Vec<String>,
}

async fn delete_ops(
    State(state): State<AppState>,
    Path((chain_tag, scope_tag)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_tag(&scope_tag) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_scope_tag");
    }
    let path = format!("/v1/chains/{chain_tag}/scopes/{scope_tag}/ops");
    if let Err(resp) =
        authenticate_device(&state, &chain_tag, &headers, "DELETE", &path, &body).await
    {
        return resp;
    }
    let Ok(req) = serde_json::from_slice::<DeleteOpsRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if req.file_ids.iter().any(|id| !is_tag(id)) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_file_id");
    }
    match state
        .store
        .remove_files(&chain_tag, &scope_tag, &req.file_ids)
        .await
    {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(err) => store_err_response(err),
    }
}

async fn get_blob(
    State(state): State<AppState>,
    Path((chain_tag, scope_tag, file_id)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if !is_tag(&scope_tag) || !is_tag(&file_id) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_tag");
    }
    let path = format!("/v1/chains/{chain_tag}/scopes/{scope_tag}/blobs/{file_id}");
    if let Err(resp) = authenticate_device(&state, &chain_tag, &headers, "GET", &path, &[]).await {
        return resp;
    }
    match state.store.get_blob(&chain_tag, &scope_tag, &file_id).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(
                axum::http::header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            )],
            bytes,
        )
            .into_response(),
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct CompactRequest {
    expected_floor: i64,
    new_floor: i64,
    snapshot_file_id: String,
    cutoff_hlc: Option<String>,
    key_epoch: Option<i64>,
    snapshot_b64: String,
}

async fn compact_scope(
    State(state): State<AppState>,
    Path((chain_tag, scope_tag)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_tag(&scope_tag) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_scope_tag");
    }
    let path = format!("/v1/chains/{chain_tag}/scopes/{scope_tag}/compact");
    let device_id =
        match authenticate_device(&state, &chain_tag, &headers, "POST", &path, &body).await {
            Ok(id) => id,
            Err(resp) => return resp,
        };
    let claims = match require_entitlement(&state, &headers, &chain_tag) {
        Ok(claims) => claims,
        Err(resp) => return resp,
    };
    let quota_override = claims
        .as_ref()
        .and_then(|c| c.quota_bytes)
        .and_then(|q| i64::try_from(q).ok());
    let Ok(req) = serde_json::from_slice::<CompactRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if !is_tag(&req.snapshot_file_id) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_file_id");
    }
    let Ok(bytes) = STANDARD.decode(&req.snapshot_b64) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_base64");
    };
    let sha = sha256_hex(&bytes);
    match state
        .store
        .compact(CompactInput {
            chain_tag: chain_tag.clone(),
            scope_tag: scope_tag.clone(),
            device_id: device_id.clone(),
            expected_floor: req.expected_floor,
            new_floor: req.new_floor,
            snapshot_file_id: req.snapshot_file_id.clone(),
            cutoff_hlc: req.cutoff_hlc,
            key_epoch: req.key_epoch.unwrap_or(1),
            sha256: sha,
            bytes,
            quota_override,
        })
        .await
    {
        Ok(floor_seq) => {
            state.hub.broadcast_except(
                &chain_tag,
                Some(&device_id),
                ServerFrame::Compacted {
                    scope_tag,
                    floor_seq,
                    snapshot_id: req.snapshot_file_id,
                },
            );
            (StatusCode::OK, Json(json!({ "floor_seq": floor_seq }))).into_response()
        }
        Err(err) => store_err_response(err),
    }
}

async fn list_devices(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/devices");
    if let Err(resp) = authenticate_device(&state, &chain_tag, &headers, "GET", &path, &[]).await {
        return resp;
    }
    match state.store.list_devices(&chain_tag).await {
        Ok(devices) => (StatusCode::OK, Json(json!({ "devices": devices }))).into_response(),
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct EnrollDeviceRequest {
    device_id: String,
    ed25519_pub: String,
    wrapped_cdk: Option<String>,
}

async fn enroll_device(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/devices");
    let caller = match authenticate_device(&state, &chain_tag, &headers, "POST", &path, &body).await
    {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let claims = match require_entitlement(&state, &headers, &chain_tag) {
        Ok(claims) => claims,
        Err(resp) => return resp,
    };
    let max_devices_override = claims.as_ref().and_then(|c| c.max_devices);
    let Ok(req) = serde_json::from_slice::<EnrollDeviceRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if !is_device_id(&req.device_id) || decode_verifying_key(&req.ed25519_pub).is_none() {
        return error_json(StatusCode::BAD_REQUEST, "invalid_keys");
    }
    match state
        .store
        .enroll_device(
            &chain_tag,
            &req.device_id,
            &req.ed25519_pub,
            Some(caller),
            req.wrapped_cdk,
            max_devices_override,
        )
        .await
    {
        Ok(()) => {
            state.pubkey_cache.evict(&chain_tag, &req.device_id);
            (StatusCode::CREATED, Json(json!({ "ok": true }))).into_response()
        }
        Err(err) => store_err_response(err),
    }
}

async fn revoke_device(
    State(state): State<AppState>,
    Path((chain_tag, target_device)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !is_device_id(&target_device) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_device_id");
    }
    let path = format!("/v1/chains/{chain_tag}/devices/{target_device}");
    if let Err(resp) = authenticate_device(&state, &chain_tag, &headers, "DELETE", &path, &[]).await
    {
        return resp;
    }
    match state.store.revoke_device(&chain_tag, &target_device).await {
        Ok(children) => {
            state.pubkey_cache.evict(&chain_tag, &target_device);
            state.hub.disconnect_device(&chain_tag, &target_device);
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "enrolled_children": children })),
            )
                .into_response()
        }
        Err(err) => store_err_response(err),
    }
}

async fn delete_chain(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}");
    let caller = match authenticate_device(&state, &chain_tag, &headers, "DELETE", &path, &[]).await
    {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let subscription = match state.store.get_billing_subscription(&chain_tag).await {
        Ok(sub) => sub.filter(|sub| !sub.has_ended()),
        Err(err) => return store_err_response(err),
    };
    if let Some(id) = subscription.and_then(|sub| sub.stripe_subscription_id) {
        let Some(stripe) = &state.stripe else {
            return error_json(StatusCode::NOT_IMPLEMENTED, "billing_not_configured");
        };
        if let Err(err) = stripe.cancel_subscription(&id).await {
            tracing::warn!("sync data stays until its subscription can be canceled: {err}");
            return error_json(StatusCode::BAD_GATEWAY, "stripe_unavailable");
        }
    }
    if let Err(err) = state.store.delete_chain(&chain_tag, &caller).await {
        return store_err_response(err);
    }
    state.pubkey_cache.evict_chain(&chain_tag);
    state.hub.disconnect_chain(&chain_tag);
    if let Err(err) = state.store.purge_deleted_blobs(now_ms()).await {
        tracing::warn!("deleted sync data purge will retry: {err}");
    }
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

#[derive(Deserialize)]
struct RotateKeyRequest {
    expected_key_epoch: i64,
    recovery_wrapped_cdk: Option<String>,
    device_wrapped_cdks: HashMap<String, String>,
}

async fn rotate_key(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/rotate-key");
    let caller = match authenticate_device(&state, &chain_tag, &headers, "POST", &path, &body).await
    {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let Ok(req) = serde_json::from_slice::<RotateKeyRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    match state
        .store
        .rotate_key(
            &chain_tag,
            req.expected_key_epoch,
            req.recovery_wrapped_cdk,
            req.device_wrapped_cdks,
        )
        .await
    {
        Ok(key_epoch) => {
            state.hub.broadcast_except(
                &chain_tag,
                Some(&caller),
                ServerFrame::KeyRotated { key_epoch },
            );
            (StatusCode::OK, Json(json!({ "key_epoch": key_epoch }))).into_response()
        }
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct StreamQuery {
    session_id: Option<String>,
    replace: Option<bool>,
}

async fn stream_ws(
    State(state): State<AppState>,
    Path(chain_tag): Path<String>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/stream");
    let device_id = match authenticate_device(&state, &chain_tag, &headers, "GET", &path, &[]).await
    {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let hello = match state.store.hello(&chain_tag, &device_id).await {
        Ok(h) => h,
        Err(err) => return store_err_response(err),
    };
    let session_id = query
        .session_id
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let replace = query.replace.unwrap_or(false);
    let (conn_id, rx) = match state
        .hub
        .register(&chain_tag, &device_id, &session_id, replace)
    {
        Ok(reg) => reg,
        Err(RegisterError::DeviceCloned) => {
            return error_json(StatusCode::CONFLICT, "device_cloned");
        }
        Err(RegisterError::ListenerUnavailable) => {
            return error_json(StatusCode::SERVICE_UNAVAILABLE, "stream_unavailable");
        }
    };
    if let Err(err) = state.store.device_public_key(&chain_tag, &device_id).await {
        state.hub.unregister(&chain_tag, &device_id, conn_id);
        return store_err_response(err);
    }
    let relay_url = state.config.public_url.clone();
    ws.on_upgrade(move |socket| {
        handle_ws(
            socket,
            state.hub,
            chain_tag,
            device_id,
            session_id,
            conn_id,
            relay_url,
            hello.log_epoch,
            hello.key_epoch,
            rx,
        )
    })
}

async fn send_ws(
    sink: &mut futures::stream::SplitSink<WebSocket, Message>,
    message: Message,
) -> bool {
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(5), sink.send(message)).await,
        Ok(Ok(()))
    )
}

#[allow(clippy::too_many_arguments)]
async fn handle_ws(
    socket: WebSocket,
    hub: Arc<Hub>,
    chain_tag: String,
    device_id: String,
    session_id: String,
    conn_id: u64,
    relay_url: String,
    log_epoch: i64,
    key_epoch: i64,
    mut rx: Notifications,
) {
    let (mut sink, mut stream) = socket.split();
    let hello = ServerFrame::Hello {
        relay_url,
        server_time_ms: now_ms(),
        log_epoch,
        key_epoch,
        session_id: session_id.clone(),
    };
    if let Ok(text) = serde_json::to_string(&hello)
        && !send_ws(&mut sink, Message::Text(text.into())).await
    {
        hub.unregister(&chain_tag, &device_id, conn_id);
        return;
    }

    loop {
        tokio::select! {
            frame = rx.recv() => {
                let Some(frame) = frame else { break };
                let terminal = matches!(*frame, ServerFrame::Revoked | ServerFrame::Goaway { .. });
                if let Ok(text) = serde_json::to_string(frame.as_ref())
                    && !send_ws(&mut sink, Message::Text(text.into())).await
                {
                    break;
                }
                if terminal {
                    let _ = send_ws(&mut sink, Message::Close(None)).await;
                    break;
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if text.as_str().contains("\"ping\"") {
                            let pong = ServerFrame::Pong { server_time_ms: now_ms() };
                            if let Ok(raw) = serde_json::to_string(&pong)
                                && !send_ws(&mut sink, Message::Text(raw.into())).await
                            {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if !send_ws(&mut sink, Message::Pong(payload)).await {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
    hub.unregister(&chain_tag, &device_id, conn_id);
}

#[derive(Deserialize)]
struct PairOpenRequest {
    chain_tag: String,
    opener_payload: String,
    ttl_ms: Option<i64>,
}

async fn pair_open(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = client_ip(&state, &headers, Some(peer));
    if let Err(wait) = state.pair_limiter.allow(&format!("pair-open:{ip}")) {
        return rate_limited(wait.as_secs().max(1));
    }
    let Ok(req) = serde_json::from_slice::<PairOpenRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    let device_id = match authenticate_device(
        &state,
        &req.chain_tag,
        &headers,
        "POST",
        "/v1/pair/open",
        &body,
    )
    .await
    {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_entitlement(&state, &headers, &req.chain_tag) {
        return resp;
    }
    match state
        .store
        .pair_open(
            &req.chain_tag,
            &device_id,
            req.opener_payload,
            req.ttl_ms.unwrap_or(120_000),
        )
        .await
    {
        Ok(res) => (StatusCode::CREATED, Json(res)).into_response(),
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct PairJoinRequest {
    code: String,
    device_name: String,
    ed25519_pub: String,
    joiner_payload: String,
}

async fn pair_join(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ip = client_ip(&state, &headers, Some(peer));
    if let Err(wait) = state.pair_limiter.allow(&format!("pair-join:{ip}")) {
        return rate_limited(wait.as_secs().max(1));
    }
    let Ok(req) = serde_json::from_slice::<PairJoinRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if decode_verifying_key(&req.ed25519_pub).is_none() || req.device_name.is_empty() {
        return error_json(StatusCode::BAD_REQUEST, "invalid_pairing_join");
    }
    match state
        .store
        .pair_join(
            &req.code,
            req.device_name,
            req.ed25519_pub,
            req.joiner_payload,
        )
        .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct PairConfirmRequest {
    chain_tag: String,
    new_device_id: String,
    confirm_bundle: String,
    wrapped_cdk: Option<String>,
}

async fn pair_confirm(
    State(state): State<AppState>,
    Path(slot_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<PairConfirmRequest>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    if !is_device_id(&req.new_device_id) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_device_id");
    }
    let path = format!("/v1/pair/{slot_id}/confirm");
    let opener =
        match authenticate_device(&state, &req.chain_tag, &headers, "POST", &path, &body).await {
            Ok(id) => id,
            Err(resp) => return resp,
        };
    let claims = match require_entitlement(&state, &headers, &req.chain_tag) {
        Ok(claims) => claims,
        Err(resp) => return resp,
    };
    let max_devices_override = claims.as_ref().and_then(|c| c.max_devices);
    match state
        .store
        .pair_confirm(PairConfirmInput {
            chain_tag: req.chain_tag.clone(),
            opener_device_id: opener,
            slot_id,
            new_device_id: req.new_device_id.clone(),
            confirm_bundle: req.confirm_bundle,
            wrapped_cdk: req.wrapped_cdk,
            max_devices_override,
        })
        .await
    {
        Ok(()) => {
            state.pubkey_cache.evict(&req.chain_tag, &req.new_device_id);
            (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
        }
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize)]
struct PairPollQuery {
    consume: Option<bool>,
}

async fn pair_poll(
    State(state): State<AppState>,
    Path(slot_id): Path<String>,
    Query(query): Query<PairPollQuery>,
) -> Response {
    match state
        .store
        .pair_poll(&slot_id, query.consume.unwrap_or(false))
        .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(err) => store_err_response(err),
    }
}

#[derive(Deserialize, Default)]
struct BillingRequestBody {
    #[serde(default)]
    ed25519_pub: Option<String>,
}

async fn authenticate_billing_caller(
    state: &AppState,
    chain_tag: &str,
    headers: &HeaderMap,
    peer: SocketAddr,
    path: &str,
    body: &[u8],
) -> Result<String, Response> {
    if !is_tag(chain_tag) {
        return Err(error_json(StatusCode::BAD_REQUEST, "invalid_chain_tag"));
    }
    let exists = state
        .store
        .chain_exists(chain_tag)
        .await
        .map_err(store_err_response)?;
    if exists {
        return authenticate_device(state, chain_tag, headers, "POST", path, body).await;
    }
    if state
        .store
        .chain_deleted(chain_tag)
        .await
        .map_err(store_err_response)?
    {
        return Err(error_json(StatusCode::NOT_FOUND, "chain_not_found"));
    }
    let ip = client_ip(state, headers, Some(peer));
    if let Err(wait) = state.pair_limiter.allow(&format!("billing:{ip}")) {
        return Err(rate_limited(wait.as_secs().max(1)));
    }
    let Some(auth) = parse_auth_headers(headers) else {
        return Err(error_json(StatusCode::UNAUTHORIZED, "missing_auth"));
    };
    let req = if body.is_empty() {
        BillingRequestBody::default()
    } else {
        serde_json::from_slice::<BillingRequestBody>(body)
            .map_err(|_| error_json(StatusCode::BAD_REQUEST, "invalid_json"))?
    };
    let Some(pub_b64) = req.ed25519_pub.as_deref() else {
        return Err(error_json(StatusCode::UNAUTHORIZED, "missing_auth"));
    };
    let body_hash = sha256_hex(body);
    if !verify_request_signature(
        pub_b64,
        "POST",
        path,
        auth.timestamp_ms,
        &body_hash,
        &auth.signature,
        now_ms(),
    ) {
        return Err(error_json(StatusCode::UNAUTHORIZED, "invalid_signature"));
    }
    Ok(auth.device_id)
}

async fn billing_checkout(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/billing/checkout");
    if let Err(resp) =
        authenticate_billing_caller(&state, &chain_tag, &headers, peer, &path, &body).await
    {
        return resp;
    }
    let Some(stripe) = &state.stripe else {
        return error_json(StatusCode::NOT_IMPLEMENTED, "billing_not_configured");
    };
    let existing = match state.store.get_billing_subscription(&chain_tag).await {
        Ok(sub) => sub,
        Err(err) => return store_err_response(err),
    };
    let session = if let Some(sub) = existing.as_ref().filter(|sub| !sub.has_ended()) {
        if sub.has_access(now_ms(), state.config.entitlement_grace_ms) {
            return error_json(StatusCode::CONFLICT, "subscription_exists");
        }
        let Some(customer) = sub
            .stripe_customer_id
            .as_deref()
            .filter(|id| !id.is_empty())
        else {
            return error_json(StatusCode::NOT_FOUND, "no_subscription");
        };
        stripe.create_portal_session(customer).await
    } else {
        stripe
            .create_checkout_session(&chain_tag, existing.as_ref())
            .await
    };
    match session {
        Ok(reply) => (StatusCode::OK, Json(reply)).into_response(),
        Err(err) => {
            tracing::warn!("stripe billing session creation failed: {err}");
            error_json(StatusCode::BAD_GATEWAY, "stripe_unavailable")
        }
    }
}

async fn billing_portal(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/billing/portal");
    if let Err(resp) =
        authenticate_billing_caller(&state, &chain_tag, &headers, peer, &path, &body).await
    {
        return resp;
    }
    let Some(stripe) = &state.stripe else {
        return error_json(StatusCode::NOT_IMPLEMENTED, "billing_not_configured");
    };
    let existing = match state.store.get_billing_subscription(&chain_tag).await {
        Ok(sub) => sub,
        Err(err) => return store_err_response(err),
    };
    let Some(customer_id) = existing
        .as_ref()
        .and_then(|s| s.stripe_customer_id.as_deref())
    else {
        return error_json(StatusCode::NOT_FOUND, "no_subscription");
    };
    match stripe.create_portal_session(customer_id).await {
        Ok(reply) => (StatusCode::OK, Json(PortalReply { url: reply.url })).into_response(),
        Err(err) => {
            tracing::warn!("stripe portal creation failed: {err}");
            error_json(StatusCode::BAD_GATEWAY, "stripe_unavailable")
        }
    }
}

async fn billing_entitlement(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(chain_tag): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/v1/chains/{chain_tag}/billing/entitlement");
    if let Err(resp) =
        authenticate_billing_caller(&state, &chain_tag, &headers, peer, &path, &body).await
    {
        return resp;
    }
    if state.entitlement_key.is_none() {
        return (
            StatusCode::OK,
            Json(json!({
                "active": true,
                "in_grace": false,
                "status": "free",
                "tier": "free",
                "current_period_end_ms": null,
                "grace_until_ms": null,
                "cancel_at_period_end": false,
                "quota_bytes": state.config.quota_bytes,
                "max_devices": state.config.max_devices,
                "token": null,
                "token_exp_ms": null,
            })),
        )
            .into_response();
    }
    let sub = match state.store.get_billing_subscription(&chain_tag).await {
        Ok(sub) => sub,
        Err(err) => return store_err_response(err),
    };
    let reply = evaluate_entitlement(
        sub.as_ref(),
        now_ms(),
        state.config.entitlement_grace_ms,
        state.config.entitlement_ttl_ms,
        state.entitlement_signing_key.as_ref(),
        state.config.quota_bytes,
        state.config.max_devices,
    );
    (StatusCode::OK, Json(reply)).into_response()
}

async fn stripe_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(stripe) = &state.stripe else {
        return error_json(StatusCode::NOT_IMPLEMENTED, "billing_not_configured");
    };
    let Some(sig_header) = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
    else {
        return error_json(StatusCode::BAD_REQUEST, "missing_stripe_signature");
    };
    if !stripe.verify_webhook_signature(sig_header, &body, now_ms() / 1000) {
        return error_json(StatusCode::BAD_REQUEST, "invalid_stripe_signature");
    }
    let Ok(event) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error_json(StatusCode::BAD_REQUEST, "invalid_json");
    };
    match process_stripe_webhook(&state.store, stripe, &event).await {
        Ok(handled) => {
            if handled {
                state
                    .metrics
                    .webhooks_processed
                    .fetch_add(1, Ordering::Relaxed);
            }
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "handled": handled })),
            )
                .into_response()
        }
        Err(err) => {
            tracing::error!("stripe webhook processing failed: {err}");
            error_json(StatusCode::INTERNAL_SERVER_ERROR, "webhook_failed")
        }
    }
}

async fn billing_success_page() -> Html<&'static str> {
    Html(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Ardia Sync Active</title><style>body{font-family:-apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;background:#0b0c10;color:#f5f6fa;display:grid;place-items:center;min-height:100vh;margin:0}main{max-width:420px;padding:32px;border-radius:16px;background:#141720;border:1px solid #262b38;text-align:center}h1{font-size:20px;margin:0 0 10px}p{font-size:14px;line-height:1.5;color:#a9b0c2;margin:0}</style></head><body><main><h1>Ardia Sync is active</h1><p>Your subscription is confirmed. You can close this tab and return to Ardia.</p></main></body></html>",
    )
}

async fn billing_cancel_page() -> Html<&'static str> {
    Html(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Ardia Sync Checkout Canceled</title><style>body{font-family:-apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;background:#0b0c10;color:#f5f6fa;display:grid;place-items:center;min-height:100vh;margin:0}main{max-width:420px;padding:32px;border-radius:16px;background:#141720;border:1px solid #262b38;text-align:center}h1{font-size:20px;margin:0 0 10px}p{font-size:14px;line-height:1.5;color:#a9b0c2;margin:0}</style></head><body><main><h1>Checkout canceled</h1><p>No charge was made. You can close this tab and return to Ardia whenever you’re ready.</p></main></body></html>",
    )
}

#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

fn error_json(status: StatusCode, code: &'static str) -> Response {
    (status, Json(ErrorBody { error: code })).into_response()
}

fn rate_limited(retry_after_secs: u64) -> Response {
    let mut resp = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": "rate_limited", "retry_after": retry_after_secs })),
    )
        .into_response();
    if let Ok(val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
        resp.headers_mut()
            .insert(axum::http::header::RETRY_AFTER, val);
    }
    resp
}

fn store_err_response(err: StoreError) -> Response {
    match err {
        StoreError::ChainNotFound => error_json(StatusCode::NOT_FOUND, "chain_not_found"),
        StoreError::Unauthorized => error_json(StatusCode::UNAUTHORIZED, "unauthorized"),
        StoreError::NotFound => error_json(StatusCode::NOT_FOUND, "not_found"),
        StoreError::PairingBurned => error_json(StatusCode::GONE, "pairing_burned"),
        StoreError::QuotaExceeded => error_json(StatusCode::PAYLOAD_TOO_LARGE, "quota_exceeded"),
        StoreError::CatchUpRequired {
            floor_seq,
            snapshot_id,
            snapshot_seq,
            cutoff_hlc,
        } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "catch_up_required",
                "floor_seq": floor_seq,
                "snapshot_id": snapshot_id,
                "snapshot_seq": snapshot_seq,
                "cutoff_hlc": cutoff_hlc,
            })),
        )
            .into_response(),
        StoreError::SeqReused {
            highest_seq,
            highest_hash,
        } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "seq_reused",
                "highest_seq": highest_seq,
                "highest_hash": highest_hash,
            })),
        )
            .into_response(),
        StoreError::EpochChanged { log_epoch } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "epoch_changed",
                "log_epoch": log_epoch,
            })),
        )
            .into_response(),
        StoreError::Conflict(msg) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "conflict", "message": msg })),
        )
            .into_response(),
        StoreError::Internal(msg) => {
            tracing::error!("relay internal error: {msg}");
            error_json(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
        }
    }
}
