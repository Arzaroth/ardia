use crate::auth::{generate_pairing_code, hash_pairing_code, now_ms};
use crate::blobs::BlobStore;
use crate::config::RelayConfig;
use crate::pg_pool::PgPool;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub const NOTIFY_INLINE_MAX_BYTES: usize = 5 * 1024;
pub const LATE_UPLOAD_WINDOW_MS: i64 = 10 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopeSummary {
    pub head_seq: i64,
    pub floor_seq: i64,
    pub snapshot_id: Option<String>,
    pub snapshot_seq: i64,
    pub cutoff_hlc: Option<String>,
    pub device_highest_seq: i64,
    pub device_highest_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelloState {
    pub log_epoch: i64,
    pub key_epoch: i64,
    pub quota_bytes: i64,
    pub used_bytes: i64,
    pub wrapped_cdk: Option<String>,
    pub scopes: BTreeMap<String, ScopeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub device_id: String,
    pub ed25519_pub: String,
    pub enrolled_by: Option<String>,
    pub wrapped_cdk: Option<String>,
    pub created_at_ms: i64,
    pub last_seen_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpEntry {
    pub server_seq: i64,
    pub file_id: String,
    pub device_id: String,
    pub client_seq: i64,
    pub sha256: String,
    pub size_bytes: i64,
    pub key_epoch: i64,
    pub created_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullResponse {
    pub log_epoch: i64,
    pub head_seq: i64,
    pub floor_seq: i64,
    pub snapshot_id: Option<String>,
    pub snapshot_seq: i64,
    pub cutoff_hlc: Option<String>,
    pub server_time_ms: i64,
    pub has_more: bool,
    pub ops: Vec<OpEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushInput {
    pub chain_tag: String,
    pub scope_tag: String,
    pub device_id: String,
    pub file_id: String,
    pub client_seq: i64,
    pub expected_prev_seq: Option<i64>,
    pub cursor_seq: Option<i64>,
    pub key_epoch: i64,
    pub sha256: String,
    pub bytes: Vec<u8>,
    pub quota_override: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushResult {
    pub already_have: bool,
    pub server_seq: i64,
    pub file_id: String,
    pub inline_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactInput {
    pub chain_tag: String,
    pub scope_tag: String,
    pub device_id: String,
    pub expected_floor: i64,
    pub new_floor: i64,
    pub snapshot_file_id: String,
    pub cutoff_hlc: Option<String>,
    pub key_epoch: i64,
    pub sha256: String,
    pub bytes: Vec<u8>,
    pub quota_override: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BillingSubscription {
    pub chain_tag: String,
    pub stripe_customer_id: Option<String>,
    pub stripe_subscription_id: Option<String>,
    pub status: String,
    pub tier: String,
    pub current_period_end_ms: i64,
    pub cancel_at_period_end: bool,
    pub quota_bytes: Option<i64>,
    pub max_devices: Option<i32>,
    pub last_event_created: i64,
    pub updated_at_ms: i64,
}

impl BillingSubscription {
    pub fn has_ended(&self) -> bool {
        matches!(self.status.as_str(), "canceled" | "incomplete_expired")
    }

    pub fn accepts_event(&self, subscription_id: &str, created: i64, can_replace: bool) -> bool {
        if created < self.last_event_created {
            return false;
        }
        match self.stripe_subscription_id.as_deref() {
            None => true,
            Some(id) if id == subscription_id => !self.has_ended(),
            Some(_) => can_replace && self.has_ended(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PairConfirmInput {
    pub chain_tag: String,
    pub opener_device_id: String,
    pub slot_id: String,
    pub new_device_id: String,
    pub confirm_bundle: String,
    pub wrapped_cdk: Option<String>,
    pub max_devices_override: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingOpenResult {
    pub slot_id: String,
    pub code: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingJoinResult {
    pub slot_id: String,
    pub opener_payload: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingPollResult {
    pub status: String,
    pub chain_tag: Option<String>,
    pub confirm_bundle: Option<String>,
    pub joiner_device_name: Option<String>,
    pub joiner_ed25519_pub: Option<String>,
    pub joiner_payload: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("chain not found")]
    ChainNotFound,
    #[error("device not authorized")]
    Unauthorized,
    #[error("catch up required")]
    CatchUpRequired {
        floor_seq: i64,
        snapshot_id: Option<String>,
        snapshot_seq: i64,
        cutoff_hlc: Option<String>,
    },
    #[error("sequence reused")]
    SeqReused {
        highest_seq: i64,
        highest_hash: Option<String>,
    },
    #[error("log epoch changed")]
    EpochChanged { log_epoch: i64 },
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("quota exceeded")]
    QuotaExceeded,
    #[error("not found")]
    NotFound,
    #[error("pairing burned")]
    PairingBurned,
    #[error("internal: {0}")]
    Internal(String),
}

#[derive(Clone)]
pub enum RelayStore {
    Memory(Arc<MemoryBackend>),
    Postgres(Arc<PostgresBackend>),
}

pub struct MemoryBackend {
    state: RwLock<MemState>,
    blobs: BlobStore,
    config: RelayConfig,
}

#[derive(Default)]
struct MemState {
    chains: HashMap<String, MemChain>,
    pairing_slots: HashMap<String, MemPairingSlot>,
    pairing_by_hash: HashMap<String, String>,
    billing_subscriptions: HashMap<String, BillingSubscription>,
    deleted_chains: HashMap<String, DeletedChain>,
}

struct DeletedChain {
    deleted_at_ms: i64,
    blobs_purged: bool,
}

struct MemChain {
    recovery_pub: String,
    key_epoch: i64,
    log_epoch: i64,
    wrapped_cdk: Option<String>,
    used_bytes: i64,
    quota_bytes: i64,
    last_active_ms: i64,
    devices: HashMap<String, DeviceRecord>,
    scopes: HashMap<String, MemScope>,
}

#[derive(Default)]
struct MemScope {
    head_seq: i64,
    floor_seq: i64,
    snapshot_id: Option<String>,
    snapshot_seq: i64,
    snapshot_size_bytes: i64,
    cutoff_hlc: Option<String>,
    ops: Vec<MemOp>,
    device_seqs: HashMap<(String, i64), (String, i64, String)>,
}

struct MemOp {
    server_seq: i64,
    file_id: String,
    device_id: String,
    client_seq: i64,
    sha256: String,
    size_bytes: i64,
    key_epoch: i64,
    inline_bytes: Option<Vec<u8>>,
    blob_key: Option<String>,
    created_at_ms: i64,
}

struct MemPairingSlot {
    slot_id: String,
    code_hash: String,
    chain_tag: String,
    opener_device_id: String,
    opener_payload: String,
    joiner_device_name: Option<String>,
    joiner_ed25519_pub: Option<String>,
    joiner_payload: Option<String>,
    confirm_bundle: Option<String>,
    attempts: i32,
    max_attempts: i32,
    expires_at_ms: i64,
    consumed: bool,
}

pub struct PostgresBackend {
    pool: PgPool,
    blobs: BlobStore,
    config: RelayConfig,
    replica_id: String,
}

struct Enrollment<'a> {
    device_id: &'a str,
    ed25519_pub: &'a str,
    enrolled_by: Option<String>,
    wrapped_cdk: Option<String>,
    max_devices_override: Option<usize>,
}

impl MemChain {
    fn enroll(&mut self, entry: Enrollment<'_>, limit: usize) -> Result<(), StoreError> {
        let cap = entry
            .max_devices_override
            .filter(|&n| n > 0)
            .unwrap_or(limit);
        if !self.devices.contains_key(entry.device_id) && self.devices.len() >= cap {
            return Err(StoreError::QuotaExceeded);
        }
        let now = now_ms();
        self.devices.insert(
            entry.device_id.to_owned(),
            DeviceRecord {
                device_id: entry.device_id.to_owned(),
                ed25519_pub: entry.ed25519_pub.to_owned(),
                enrolled_by: entry.enrolled_by,
                wrapped_cdk: entry.wrapped_cdk,
                created_at_ms: now,
                last_seen_ms: now,
            },
        );
        self.last_active_ms = now;
        Ok(())
    }
}

impl PostgresBackend {
    async fn enroll(
        &self,
        tx: &tokio_postgres::Transaction<'_>,
        chain_tag: &str,
        entry: Enrollment<'_>,
    ) -> Result<(), StoreError> {
        let Enrollment {
            device_id: new_device_id,
            ed25519_pub,
            enrolled_by,
            wrapped_cdk,
            max_devices_override,
        } = entry;
        let now = now_ms();
        let exists = tx
            .query_opt(
                "SELECT 1 FROM chains WHERE chain_tag = $1 FOR UPDATE",
                &[&chain_tag],
            )
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?;
        if exists.is_none() {
            return Err(StoreError::ChainNotFound);
        }
        let already = tx
            .query_opt(
                "SELECT 1 FROM devices WHERE chain_tag = $1 AND device_id = $2",
                &[&chain_tag, &new_device_id],
            )
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?;
        if already.is_none() {
            let count: i64 = tx
                .query_one(
                    "SELECT COUNT(*) FROM devices WHERE chain_tag = $1",
                    &[&chain_tag],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?
                .get(0);
            let device_cap = max_devices_override
                .filter(|&n| n > 0)
                .unwrap_or(self.config.max_devices);
            if count as usize >= device_cap {
                return Err(StoreError::QuotaExceeded);
            }
        }
        tx.execute(
            "INSERT INTO devices (chain_tag, device_id, ed25519_pub, enrolled_by, wrapped_cdk, created_at_ms, last_seen_ms) VALUES ($1, $2, $3, $4, $5, $6, $6) ON CONFLICT (chain_tag, device_id) DO UPDATE SET ed25519_pub = EXCLUDED.ed25519_pub, enrolled_by = EXCLUDED.enrolled_by, wrapped_cdk = EXCLUDED.wrapped_cdk, last_seen_ms = EXCLUDED.last_seen_ms",
            &[&chain_tag, &new_device_id, &ed25519_pub, &enrolled_by, &wrapped_cdk, &now],
        )
        .await
        .map_err(|e| StoreError::Internal(e.to_string()))?;
        let ctrl = serde_json::json!({
            "t": "key_changed",
            "o": self.replica_id,
            "c": chain_tag,
            "d": new_device_id,
        })
        .to_string();
        tx.execute("SELECT pg_notify('ardia_sync_ctrl', $1)", &[&ctrl])
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?;
        Ok(())
    }
}

impl RelayStore {
    pub fn memory(blobs: BlobStore, config: RelayConfig) -> Self {
        RelayStore::Memory(Arc::new(MemoryBackend {
            state: RwLock::new(MemState::default()),
            blobs,
            config,
        }))
    }

    pub async fn postgres(
        database_url: &str,
        blobs: BlobStore,
        config: RelayConfig,
        replica_id: String,
    ) -> Result<Self, StoreError> {
        let pool = PgPool::new(database_url.to_owned(), config.pg_pool_size);
        let conn = pool
            .get()
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?;
        let schema = include_str!("../migrations/001_init.sql");
        conn.batch_execute(schema)
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?;
        Ok(RelayStore::Postgres(Arc::new(PostgresBackend {
            pool,
            blobs,
            config,
            replica_id,
        })))
    }

    pub async fn bootstrap_chain(
        &self,
        chain_tag: &str,
        device_id: &str,
        ed25519_pub: &str,
        recovery_pub: &str,
        wrapped_cdk: Option<String>,
        quota_override: Option<i64>,
    ) -> Result<bool, StoreError> {
        let now = now_ms();
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                if state.deleted_chains.contains_key(chain_tag) {
                    return Err(StoreError::ChainNotFound);
                }
                if let Some(chain) = state.chains.get_mut(chain_tag) {
                    if let Some(dev) = chain.devices.get(device_id)
                        && dev.ed25519_pub == ed25519_pub
                    {
                        return Ok(false);
                    }
                    return Err(StoreError::Conflict("chain already exists".to_owned()));
                }
                let mut devices = HashMap::new();
                devices.insert(
                    device_id.to_owned(),
                    DeviceRecord {
                        device_id: device_id.to_owned(),
                        ed25519_pub: ed25519_pub.to_owned(),
                        enrolled_by: None,
                        wrapped_cdk: wrapped_cdk.clone(),
                        created_at_ms: now,
                        last_seen_ms: now,
                    },
                );
                state.chains.insert(
                    chain_tag.to_owned(),
                    MemChain {
                        recovery_pub: recovery_pub.to_owned(),
                        key_epoch: 1,
                        log_epoch: 1,
                        wrapped_cdk,
                        used_bytes: 0,
                        quota_bytes: quota_override
                            .filter(|&q| q > 0)
                            .unwrap_or(mem.config.quota_bytes as i64),
                        last_active_ms: now,
                        devices,
                        scopes: HashMap::new(),
                    },
                );
                Ok(true)
            }
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = tx
                    .query_opt(
                        "SELECT d.ed25519_pub FROM chains c LEFT JOIN devices d ON d.chain_tag = c.chain_tag AND d.device_id = $2 WHERE c.chain_tag = $1 FOR UPDATE OF c",
                        &[&chain_tag, &device_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                if let Some(existing) = row {
                    let existing_pub: Option<String> = existing.get(0);
                    if existing_pub.as_deref() == Some(ed25519_pub) {
                        tx.commit()
                            .await
                            .map_err(|e| StoreError::Internal(e.to_string()))?;
                        return Ok(false);
                    }
                    return Err(StoreError::Conflict("chain already exists".to_owned()));
                }
                let deleted = tx
                    .query_opt(
                        "SELECT 1 FROM deleted_chains WHERE chain_tag = $1",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                if deleted.is_some() {
                    return Err(StoreError::ChainNotFound);
                }
                let quota = quota_override
                    .filter(|&q| q > 0)
                    .unwrap_or(pg.config.quota_bytes as i64);
                tx.execute(
                    "INSERT INTO chains (chain_tag, recovery_pub, key_epoch, log_epoch, wrapped_cdk, used_bytes, quota_bytes, created_at_ms, last_active_ms) VALUES ($1, $2, 1, 1, $3, 0, $4, $5, $5)",
                    &[&chain_tag, &recovery_pub, &wrapped_cdk, &quota, &now],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?;
                tx.execute(
                    "INSERT INTO devices (chain_tag, device_id, ed25519_pub, enrolled_by, wrapped_cdk, created_at_ms, last_seen_ms) VALUES ($1, $2, $3, NULL, $4, $5, $5)",
                    &[&chain_tag, &device_id, &ed25519_pub, &wrapped_cdk, &now],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?;
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(true)
            }
        }
    }

    pub async fn device_public_key(
        &self,
        chain_tag: &str,
        device_id: &str,
    ) -> Result<String, StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                let state = mem.state.read();
                let chain = state
                    .chains
                    .get(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                chain
                    .devices
                    .get(device_id)
                    .map(|d| d.ed25519_pub.clone())
                    .ok_or(StoreError::Unauthorized)
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "SELECT ed25519_pub FROM devices WHERE chain_tag = $1 AND device_id = $2",
                        &[&chain_tag, &device_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                match row {
                    Some(r) => Ok(r.get(0)),
                    None => {
                        let exists = conn
                            .query_opt("SELECT 1 FROM chains WHERE chain_tag = $1", &[&chain_tag])
                            .await
                            .map_err(|e| StoreError::Internal(e.to_string()))?;
                        if exists.is_some() {
                            Err(StoreError::Unauthorized)
                        } else {
                            Err(StoreError::ChainNotFound)
                        }
                    }
                }
            }
        }
    }

    pub async fn recovery_public_key(&self, chain_tag: &str) -> Result<String, StoreError> {
        match self {
            RelayStore::Memory(mem) => mem
                .state
                .read()
                .chains
                .get(chain_tag)
                .map(|c| c.recovery_pub.clone())
                .ok_or(StoreError::ChainNotFound),
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "SELECT recovery_pub FROM chains WHERE chain_tag = $1",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                row.map(|r| r.get(0)).ok_or(StoreError::ChainNotFound)
            }
        }
    }

    pub async fn hello(&self, chain_tag: &str, device_id: &str) -> Result<HelloState, StoreError> {
        let now = now_ms();
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let chain = state
                    .chains
                    .get_mut(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                let device = chain
                    .devices
                    .get_mut(device_id)
                    .ok_or(StoreError::Unauthorized)?;
                device.last_seen_ms = now;
                let wrapped_cdk = device
                    .wrapped_cdk
                    .clone()
                    .or_else(|| chain.wrapped_cdk.clone());
                chain.last_active_ms = now;
                let mut scopes = BTreeMap::new();
                for (tag, scope) in &chain.scopes {
                    let mut highest_seq = 0i64;
                    let mut highest_hash = None;
                    for ((d, cseq), (hash, _, _)) in &scope.device_seqs {
                        if d == device_id && *cseq >= highest_seq {
                            highest_seq = *cseq;
                            highest_hash = Some(hash.clone());
                        }
                    }
                    scopes.insert(
                        tag.clone(),
                        ScopeSummary {
                            head_seq: scope.head_seq,
                            floor_seq: scope.floor_seq,
                            snapshot_id: scope.snapshot_id.clone(),
                            snapshot_seq: scope.snapshot_seq,
                            cutoff_hlc: scope.cutoff_hlc.clone(),
                            device_highest_seq: highest_seq,
                            device_highest_hash: highest_hash,
                        },
                    );
                }
                Ok(HelloState {
                    log_epoch: chain.log_epoch,
                    key_epoch: chain.key_epoch,
                    quota_bytes: chain.quota_bytes,
                    used_bytes: chain.used_bytes,
                    wrapped_cdk,
                    scopes,
                })
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let crow = conn
                    .query_opt(
                        "SELECT log_epoch, key_epoch, quota_bytes, used_bytes, wrapped_cdk FROM chains WHERE chain_tag = $1",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                    .ok_or(StoreError::ChainNotFound)?;
                let drow = conn
                    .query_opt(
                        "UPDATE devices SET last_seen_ms = $3 WHERE chain_tag = $1 AND device_id = $2 RETURNING wrapped_cdk",
                        &[&chain_tag, &device_id, &now],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                    .ok_or(StoreError::Unauthorized)?;
                let _ = conn
                    .execute(
                        "UPDATE chains SET last_active_ms = $2 WHERE chain_tag = $1",
                        &[&chain_tag, &now],
                    )
                    .await;
                let srows = conn
                    .query(
                        "SELECT s.scope_tag, s.head_seq, s.floor_seq, s.snapshot_id, s.snapshot_seq, s.cutoff_hlc, ds.client_seq, ds.sha256 FROM scopes s LEFT JOIN LATERAL (SELECT client_seq, sha256 FROM device_seqs WHERE chain_tag = s.chain_tag AND scope_tag = s.scope_tag AND device_id = $2 ORDER BY client_seq DESC LIMIT 1) ds ON true WHERE s.chain_tag = $1",
                        &[&chain_tag, &device_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let mut scopes = BTreeMap::new();
                for r in srows {
                    let tag: String = r.get(0);
                    scopes.insert(
                        tag,
                        ScopeSummary {
                            head_seq: r.get(1),
                            floor_seq: r.get(2),
                            snapshot_id: r.get(3),
                            snapshot_seq: r.get(4),
                            cutoff_hlc: r.get(5),
                            device_highest_seq: r.get::<_, Option<i64>>(6).unwrap_or(0),
                            device_highest_hash: r.get(7),
                        },
                    );
                }
                let dev_cdk: Option<String> = drow.get(0);
                let chain_cdk: Option<String> = crow.get(4);
                Ok(HelloState {
                    log_epoch: crow.get(0),
                    key_epoch: crow.get(1),
                    quota_bytes: crow.get(2),
                    used_bytes: crow.get(3),
                    wrapped_cdk: dev_cdk.or(chain_cdk),
                    scopes,
                })
            }
        }
    }

    pub async fn push_op(&self, input: PushInput) -> Result<PushResult, StoreError> {
        let now = now_ms();
        let size_bytes = input.bytes.len() as i64;
        match self {
            RelayStore::Memory(mem) => {
                if input.bytes.len() > mem.config.max_blob_bytes {
                    return Err(StoreError::QuotaExceeded);
                }
                let need_blob = input.bytes.len() > mem.config.inline_max_bytes;
                let blob_key = if need_blob {
                    let key = format!("{}/{}/{}", input.chain_tag, input.scope_tag, input.file_id);
                    mem.blobs
                        .put(&key, input.bytes.clone())
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    Some(key)
                } else {
                    None
                };

                let mut state = mem.state.write();
                let chain = state
                    .chains
                    .get_mut(&input.chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                if !chain.devices.contains_key(&input.device_id) {
                    return Err(StoreError::Unauthorized);
                }
                if !chain.scopes.contains_key(&input.scope_tag)
                    && chain.scopes.len() >= mem.config.max_scopes
                {
                    return Err(StoreError::QuotaExceeded);
                }
                let scope = chain.scopes.entry(input.scope_tag.clone()).or_default();

                if let Some((existing_hash, existing_seq, existing_file)) = scope
                    .device_seqs
                    .get(&(input.device_id.clone(), input.client_seq))
                {
                    if existing_hash == &input.sha256 {
                        return Ok(PushResult {
                            already_have: true,
                            server_seq: *existing_seq,
                            file_id: existing_file.clone(),
                            inline_b64: None,
                        });
                    }
                    let (highest_seq, highest_hash) =
                        highest_device_seq(&scope.device_seqs, &input.device_id);
                    return Err(StoreError::SeqReused {
                        highest_seq,
                        highest_hash,
                    });
                }

                if let Some(expected_prev) = input.expected_prev_seq {
                    let (highest_seq, highest_hash) =
                        highest_device_seq(&scope.device_seqs, &input.device_id);
                    if highest_seq != expected_prev {
                        return Err(StoreError::SeqReused {
                            highest_seq,
                            highest_hash,
                        });
                    }
                }

                if let Some(cursor) = input.cursor_seq
                    && cursor < scope.floor_seq
                {
                    return Err(StoreError::CatchUpRequired {
                        floor_seq: scope.floor_seq,
                        snapshot_id: scope.snapshot_id.clone(),
                        snapshot_seq: scope.snapshot_seq,
                        cutoff_hlc: scope.cutoff_hlc.clone(),
                    });
                }

                let effective_quota = input
                    .quota_override
                    .filter(|&q| q > 0)
                    .unwrap_or(chain.quota_bytes);
                if chain.used_bytes + size_bytes > effective_quota {
                    return Err(StoreError::QuotaExceeded);
                }

                scope.head_seq += 1;
                let server_seq = scope.head_seq;
                let inline_b64 = if blob_key.is_none() {
                    Some(STANDARD.encode(&input.bytes))
                } else {
                    None
                };
                scope.ops.push(MemOp {
                    server_seq,
                    file_id: input.file_id.clone(),
                    device_id: input.device_id.clone(),
                    client_seq: input.client_seq,
                    sha256: input.sha256.clone(),
                    size_bytes,
                    key_epoch: input.key_epoch,
                    inline_bytes: if blob_key.is_none() {
                        Some(input.bytes)
                    } else {
                        None
                    },
                    blob_key,
                    created_at_ms: now,
                });
                scope.device_seqs.insert(
                    (input.device_id.clone(), input.client_seq),
                    (input.sha256, server_seq, input.file_id.clone()),
                );
                chain.used_bytes += size_bytes;
                chain.last_active_ms = now;
                if let Some(dev) = chain.devices.get_mut(&input.device_id) {
                    dev.last_seen_ms = now;
                }
                Ok(PushResult {
                    already_have: false,
                    server_seq,
                    file_id: input.file_id,
                    inline_b64,
                })
            }
            RelayStore::Postgres(pg) => {
                if input.bytes.len() > pg.config.max_blob_bytes {
                    return Err(StoreError::QuotaExceeded);
                }
                let need_blob = input.bytes.len() > pg.config.inline_max_bytes;
                let blob_key = if need_blob {
                    let key = format!("{}/{}/{}", input.chain_tag, input.scope_tag, input.file_id);
                    pg.blobs
                        .put(&key, input.bytes.clone())
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    Some(key)
                } else {
                    None
                };

                let tx_result: Result<PushResult, StoreError> = async {
                    let mut conn = pg
                        .pool
                        .get()
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let tx = conn
                        .transaction()
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;

                    let crow = tx
                        .query_opt(
                            "SELECT used_bytes, quota_bytes FROM chains WHERE chain_tag = $1 FOR UPDATE",
                            &[&input.chain_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?
                        .ok_or(StoreError::ChainNotFound)?;

                    let scope_exists = tx
                        .query_opt(
                            "SELECT 1 FROM scopes WHERE chain_tag = $1 AND scope_tag = $2",
                            &[&input.chain_tag, &input.scope_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    if scope_exists.is_none() {
                        let scope_count: i64 = tx
                            .query_one(
                                "SELECT COUNT(*) FROM scopes WHERE chain_tag = $1",
                                &[&input.chain_tag],
                            )
                            .await
                            .map_err(|e| StoreError::Internal(e.to_string()))?
                            .get(0);
                        if scope_count as usize >= pg.config.max_scopes {
                            return Err(StoreError::QuotaExceeded);
                        }
                        tx.execute(
                            "INSERT INTO scopes (chain_tag, scope_tag) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                            &[&input.chain_tag, &input.scope_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    }

                    let existing = tx
                        .query_opt(
                            "SELECT sha256, server_seq, file_id FROM device_seqs WHERE chain_tag = $1 AND scope_tag = $2 AND device_id = $3 AND client_seq = $4",
                            &[&input.chain_tag, &input.scope_tag, &input.device_id, &input.client_seq],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;

                    if let Some(row) = existing {
                        let existing_hash: String = row.get(0);
                        let existing_seq: i64 = row.get(1);
                        let existing_file: String = row.get(2);
                        if existing_hash == input.sha256 {
                            tx.commit()
                                .await
                                .map_err(|e| StoreError::Internal(e.to_string()))?;
                            return Ok(PushResult {
                                already_have: true,
                                server_seq: existing_seq,
                                file_id: existing_file,
                                inline_b64: None,
                            });
                        }
                        let hi = tx
                            .query_opt(
                                "SELECT client_seq, sha256 FROM device_seqs WHERE chain_tag = $1 AND scope_tag = $2 AND device_id = $3 ORDER BY client_seq DESC LIMIT 1",
                                &[&input.chain_tag, &input.scope_tag, &input.device_id],
                            )
                            .await
                            .map_err(|e| StoreError::Internal(e.to_string()))?;
                        return Err(StoreError::SeqReused {
                            highest_seq: hi.as_ref().map_or(0, |r| r.get(0)),
                            highest_hash: hi.map(|r| r.get(1)),
                        });
                    }

                    if let Some(expected_prev) = input.expected_prev_seq {
                        let hi = tx
                            .query_opt(
                                "SELECT client_seq, sha256 FROM device_seqs WHERE chain_tag = $1 AND scope_tag = $2 AND device_id = $3 ORDER BY client_seq DESC LIMIT 1",
                                &[&input.chain_tag, &input.scope_tag, &input.device_id],
                            )
                            .await
                            .map_err(|e| StoreError::Internal(e.to_string()))?;
                        let highest_seq = hi.as_ref().map_or(0, |r| r.get(0));
                        if highest_seq != expected_prev {
                            return Err(StoreError::SeqReused {
                                highest_seq,
                                highest_hash: hi.map(|r| r.get(1)),
                            });
                        }
                    }

                    let srow = tx
                        .query_one(
                            "SELECT floor_seq, snapshot_id, snapshot_seq, cutoff_hlc FROM scopes WHERE chain_tag = $1 AND scope_tag = $2 FOR UPDATE",
                            &[&input.chain_tag, &input.scope_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let floor_seq: i64 = srow.get(0);
                    if let Some(cursor) = input.cursor_seq
                        && cursor < floor_seq
                    {
                        return Err(StoreError::CatchUpRequired {
                            floor_seq,
                            snapshot_id: srow.get(1),
                            snapshot_seq: srow.get(2),
                            cutoff_hlc: srow.get(3),
                        });
                    }

                    let used: i64 = crow.get(0);
                    let stored_quota: i64 = crow.get(1);
                    let quota = input.quota_override.filter(|&q| q > 0).unwrap_or(stored_quota);
                    if used + size_bytes > quota {
                        return Err(StoreError::QuotaExceeded);
                    }

                    let head_row = tx
                        .query_one(
                            "UPDATE scopes SET head_seq = head_seq + 1 WHERE chain_tag = $1 AND scope_tag = $2 RETURNING head_seq",
                            &[&input.chain_tag, &input.scope_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let server_seq: i64 = head_row.get(0);
                    let inline_bytes: Option<&[u8]> = if blob_key.is_none() {
                        Some(&input.bytes)
                    } else {
                        None
                    };
                    tx.execute(
                        "INSERT INTO ops (chain_tag, scope_tag, server_seq, file_id, device_id, client_seq, sha256, size_bytes, key_epoch, inline_bytes, blob_key, created_at_ms) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
                        &[
                            &input.chain_tag,
                            &input.scope_tag,
                            &server_seq,
                            &input.file_id,
                            &input.device_id,
                            &input.client_seq,
                            &input.sha256,
                            &size_bytes,
                            &input.key_epoch,
                            &inline_bytes,
                            &blob_key,
                            &now,
                        ],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                    tx.execute(
                        "INSERT INTO device_seqs (chain_tag, scope_tag, device_id, client_seq, sha256, server_seq, file_id) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                        &[
                            &input.chain_tag,
                            &input.scope_tag,
                            &input.device_id,
                            &input.client_seq,
                            &input.sha256,
                            &server_seq,
                            &input.file_id,
                        ],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                    tx.execute(
                        "UPDATE chains SET used_bytes = used_bytes + $2, last_active_ms = $3 WHERE chain_tag = $1",
                        &[&input.chain_tag, &size_bytes, &now],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;

                    let inline_b64 = if blob_key.is_none() {
                        Some(STANDARD.encode(&input.bytes))
                    } else {
                        None
                    };
                    let notify_b64 = if input.bytes.len() <= NOTIFY_INLINE_MAX_BYTES {
                        inline_b64.as_deref()
                    } else {
                        None
                    };
                    let ping = serde_json::json!({
                        "o": pg.replica_id,
                        "c": input.chain_tag,
                        "s": input.scope_tag,
                        "q": server_seq,
                        "f": input.file_id,
                        "d": input.device_id,
                        "cs": input.client_seq,
                        "h": input.sha256,
                        "sz": size_bytes,
                        "ke": input.key_epoch,
                        "b": notify_b64,
                    })
                    .to_string();
                    let _ = tx
                        .execute("SELECT pg_notify('ardia_sync_op', $1)", &[&ping])
                        .await;
                    tx.commit()
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;

                    Ok(PushResult {
                        already_have: false,
                        server_seq,
                        file_id: input.file_id,
                        inline_b64,
                    })
                }
                .await;

                if let Err(err) = tx_result {
                    if let Some(key) = &blob_key {
                        let _ = pg.blobs.delete(key).await;
                    }
                    return Err(err);
                }
                tx_result
            }
        }
    }

    pub async fn pull_ops(
        &self,
        chain_tag: &str,
        scope_tag: &str,
        since: i64,
        epoch: Option<i64>,
        limit: usize,
    ) -> Result<PullResponse, StoreError> {
        let now = now_ms();
        let cap = limit.clamp(1, 500);
        match self {
            RelayStore::Memory(mem) => {
                let state = mem.state.read();
                let chain = state
                    .chains
                    .get(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                if let Some(ep) = epoch
                    && ep != chain.log_epoch
                {
                    return Err(StoreError::EpochChanged {
                        log_epoch: chain.log_epoch,
                    });
                }
                let Some(scope) = chain.scopes.get(scope_tag) else {
                    return Ok(PullResponse {
                        log_epoch: chain.log_epoch,
                        head_seq: 0,
                        floor_seq: 0,
                        snapshot_id: None,
                        snapshot_seq: 0,
                        cutoff_hlc: None,
                        server_time_ms: now,
                        has_more: false,
                        ops: Vec::new(),
                    });
                };
                if since > 0 && since < scope.floor_seq {
                    return Err(StoreError::CatchUpRequired {
                        floor_seq: scope.floor_seq,
                        snapshot_id: scope.snapshot_id.clone(),
                        snapshot_seq: scope.snapshot_seq,
                        cutoff_hlc: scope.cutoff_hlc.clone(),
                    });
                }
                let mut matching: Vec<&MemOp> = scope
                    .ops
                    .iter()
                    .filter(|op| op.server_seq > since)
                    .collect();
                matching.sort_by_key(|op| op.server_seq);
                let has_more = matching.len() > cap;
                let ops: Vec<OpEntry> = matching
                    .into_iter()
                    .take(cap)
                    .map(|op| OpEntry {
                        server_seq: op.server_seq,
                        file_id: op.file_id.clone(),
                        device_id: op.device_id.clone(),
                        client_seq: op.client_seq,
                        sha256: op.sha256.clone(),
                        size_bytes: op.size_bytes,
                        key_epoch: op.key_epoch,
                        created_at_ms: op.created_at_ms,
                        inline_b64: op.inline_bytes.as_ref().map(|b| STANDARD.encode(b)),
                    })
                    .collect();
                let (ops, has_more) = within_page_budget(ops, has_more);
                Ok(PullResponse {
                    log_epoch: chain.log_epoch,
                    head_seq: scope.head_seq,
                    floor_seq: scope.floor_seq,
                    snapshot_id: scope.snapshot_id.clone(),
                    snapshot_seq: scope.snapshot_seq,
                    cutoff_hlc: scope.cutoff_hlc.clone(),
                    server_time_ms: now,
                    has_more,
                    ops,
                })
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let crow = conn
                    .query_opt(
                        "SELECT log_epoch FROM chains WHERE chain_tag = $1",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                    .ok_or(StoreError::ChainNotFound)?;
                let log_epoch: i64 = crow.get(0);
                if let Some(ep) = epoch
                    && ep != log_epoch
                {
                    return Err(StoreError::EpochChanged { log_epoch });
                }
                let Some(srow) = conn
                    .query_opt(
                        "SELECT head_seq, floor_seq, snapshot_id, snapshot_seq, cutoff_hlc FROM scopes WHERE chain_tag = $1 AND scope_tag = $2",
                        &[&chain_tag, &scope_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                else {
                    return Ok(PullResponse {
                        log_epoch,
                        head_seq: 0,
                        floor_seq: 0,
                        snapshot_id: None,
                        snapshot_seq: 0,
                        cutoff_hlc: None,
                        server_time_ms: now,
                        has_more: false,
                        ops: Vec::new(),
                    });
                };
                let floor_seq: i64 = srow.get(1);
                if since > 0 && since < floor_seq {
                    return Err(StoreError::CatchUpRequired {
                        floor_seq,
                        snapshot_id: srow.get(2),
                        snapshot_seq: srow.get(3),
                        cutoff_hlc: srow.get(4),
                    });
                }
                let query_limit = (cap + 1) as i64;
                let rows = conn
                    .query(
                        "SELECT server_seq, file_id, device_id, client_seq, sha256, size_bytes, key_epoch, created_at_ms, inline_bytes FROM ops WHERE chain_tag = $1 AND scope_tag = $2 AND server_seq > $3 ORDER BY server_seq ASC LIMIT $4",
                        &[&chain_tag, &scope_tag, &since, &query_limit],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let has_more = rows.len() > cap;
                let ops: Vec<OpEntry> = rows
                    .into_iter()
                    .take(cap)
                    .map(|r| {
                        let inline: Option<Vec<u8>> = r.get(8);
                        OpEntry {
                            server_seq: r.get(0),
                            file_id: r.get(1),
                            device_id: r.get(2),
                            client_seq: r.get(3),
                            sha256: r.get(4),
                            size_bytes: r.get(5),
                            key_epoch: r.get(6),
                            created_at_ms: r.get(7),
                            inline_b64: inline.map(|b| STANDARD.encode(b)),
                        }
                    })
                    .collect();
                let (ops, has_more) = within_page_budget(ops, has_more);
                Ok(PullResponse {
                    log_epoch,
                    head_seq: srow.get(0),
                    floor_seq,
                    snapshot_id: srow.get(2),
                    snapshot_seq: srow.get(3),
                    cutoff_hlc: srow.get(4),
                    server_time_ms: now,
                    has_more,
                    ops,
                })
            }
        }
    }

    pub async fn get_blob(
        &self,
        chain_tag: &str,
        scope_tag: &str,
        file_id: &str,
    ) -> Result<Vec<u8>, StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                let found = {
                    let state = mem.state.read();
                    let chain = state
                        .chains
                        .get(chain_tag)
                        .ok_or(StoreError::ChainNotFound)?;
                    let scope = chain.scopes.get(scope_tag).ok_or(StoreError::NotFound)?;
                    if scope.snapshot_id.as_deref() == Some(file_id) {
                        Some((
                            None,
                            Some(format!("{chain_tag}/{scope_tag}/snap-{file_id}")),
                        ))
                    } else {
                        scope
                            .ops
                            .iter()
                            .find(|op| op.file_id == file_id)
                            .map(|op| (op.inline_bytes.clone(), op.blob_key.clone()))
                    }
                };
                match found {
                    Some((Some(bytes), _)) => Ok(bytes),
                    Some((None, Some(key))) => {
                        mem.blobs.get(&key).await.map_err(|_| StoreError::NotFound)
                    }
                    _ => Err(StoreError::NotFound),
                }
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let srow = conn
                    .query_opt(
                        "SELECT snapshot_id FROM scopes WHERE chain_tag = $1 AND scope_tag = $2",
                        &[&chain_tag, &scope_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                if srow
                    .as_ref()
                    .and_then(|r| r.get::<_, Option<String>>(0))
                    .as_deref()
                    == Some(file_id)
                {
                    let key = format!("{chain_tag}/{scope_tag}/snap-{file_id}");
                    return pg.blobs.get(&key).await.map_err(|_| StoreError::NotFound);
                }
                let row = conn
                    .query_opt(
                        "SELECT inline_bytes, blob_key FROM ops WHERE chain_tag = $1 AND scope_tag = $2 AND file_id = $3 LIMIT 1",
                        &[&chain_tag, &scope_tag, &file_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                    .ok_or(StoreError::NotFound)?;
                let inline: Option<Vec<u8>> = row.get(0);
                if let Some(bytes) = inline {
                    return Ok(bytes);
                }
                let blob_key: Option<String> = row.get(1);
                match blob_key {
                    Some(key) => pg.blobs.get(&key).await.map_err(|_| StoreError::NotFound),
                    None => Err(StoreError::NotFound),
                }
            }
        }
    }

    pub async fn compact(&self, input: CompactInput) -> Result<i64, StoreError> {
        let now = now_ms();
        let snap_size = input.bytes.len() as i64;
        let snap_key = format!(
            "{}/{}/snap-{}",
            input.chain_tag, input.scope_tag, input.snapshot_file_id
        );
        match self {
            RelayStore::Memory(mem) => {
                if input.bytes.len() > mem.config.max_blob_bytes {
                    return Err(StoreError::QuotaExceeded);
                }
                mem.blobs
                    .put(&snap_key, input.bytes)
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let removed_blobs: Vec<String>;
                {
                    let mut state = mem.state.write();
                    let chain = state
                        .chains
                        .get_mut(&input.chain_tag)
                        .ok_or(StoreError::ChainNotFound)?;
                    if !chain.devices.contains_key(&input.device_id) {
                        return Err(StoreError::Unauthorized);
                    }
                    let scope = chain
                        .scopes
                        .get_mut(&input.scope_tag)
                        .ok_or(StoreError::NotFound)?;
                    if scope.floor_seq != input.expected_floor
                        || input.new_floor <= scope.floor_seq
                        || input.new_floor > scope.head_seq
                    {
                        return Err(StoreError::Conflict("compaction CAS failed".to_owned()));
                    }
                    let mut freed = scope.snapshot_size_bytes;
                    let mut old_blobs = Vec::new();
                    if let Some(old_snap) = &scope.snapshot_id
                        && old_snap != &input.snapshot_file_id
                    {
                        old_blobs.push(format!(
                            "{}/{}/snap-{old_snap}",
                            input.chain_tag, input.scope_tag
                        ));
                    }
                    scope.ops.retain(|op| {
                        if op.server_seq <= input.new_floor {
                            freed += op.size_bytes;
                            if let Some(bk) = &op.blob_key {
                                old_blobs.push(bk.clone());
                            }
                            false
                        } else {
                            true
                        }
                    });
                    scope.floor_seq = input.new_floor;
                    scope.snapshot_id = Some(input.snapshot_file_id);
                    scope.snapshot_seq = input.new_floor;
                    scope.snapshot_size_bytes = snap_size;
                    scope.cutoff_hlc = input.cutoff_hlc;
                    chain.used_bytes = (chain.used_bytes - freed + snap_size).max(0);
                    chain.last_active_ms = now;
                    removed_blobs = old_blobs;
                }
                for key in removed_blobs {
                    let _ = mem.blobs.delete(&key).await;
                }
                Ok(input.new_floor)
            }
            RelayStore::Postgres(pg) => {
                if input.bytes.len() > pg.config.max_blob_bytes {
                    return Err(StoreError::QuotaExceeded);
                }
                pg.blobs
                    .put(&snap_key, input.bytes)
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx_result: Result<(i64, Vec<String>), StoreError> = async {
                    let mut conn = pg
                        .pool
                        .get()
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let tx = conn
                        .transaction()
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let prev = tx
                        .query_opt(
                            "SELECT floor_seq, head_seq, snapshot_id, snapshot_size_bytes FROM scopes WHERE chain_tag = $1 AND scope_tag = $2 FOR UPDATE",
                            &[&input.chain_tag, &input.scope_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?
                        .ok_or(StoreError::NotFound)?;
                    let cur_floor: i64 = prev.get(0);
                    let cur_head: i64 = prev.get(1);
                    let old_snap: Option<String> = prev.get(2);
                    let old_size: Option<i64> = prev.get(3);
                    let legacy_snapshot = old_snap.is_some() && old_size.is_none();
                    if cur_floor != input.expected_floor
                        || input.new_floor <= cur_floor
                        || input.new_floor > cur_head
                    {
                        return Err(StoreError::Conflict("compaction CAS failed".to_owned()));
                    }
                    tx.execute(
                        "UPDATE scopes SET floor_seq = $3, snapshot_id = $4, snapshot_seq = $3, cutoff_hlc = $5, snapshot_size_bytes = $6 WHERE chain_tag = $1 AND scope_tag = $2",
                        &[
                            &input.chain_tag,
                            &input.scope_tag,
                            &input.new_floor,
                            &input.snapshot_file_id,
                            &input.cutoff_hlc,
                            &snap_size,
                        ],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let deleted_rows = tx
                        .query(
                            "DELETE FROM ops WHERE chain_tag = $1 AND scope_tag = $2 AND server_seq <= $3 RETURNING size_bytes, blob_key",
                            &[&input.chain_tag, &input.scope_tag, &input.new_floor],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    let mut freed = 0i64;
                    let mut old_blobs = Vec::new();
                    if let Some(old_id) = old_snap {
                        let old_key = format!("{}/{}/snap-{old_id}", input.chain_tag, input.scope_tag);
                        freed = match old_size {
                            Some(size) => size,
                            None => pg.blobs.get(&old_key)
                                .await
                                .map_err(|e| StoreError::Internal(e.to_string()))?
                                .len() as i64,
                        };
                        if old_key != snap_key {
                            old_blobs.push(old_key);
                        }
                    }
                    for row in deleted_rows {
                        freed += row.get::<_, i64>(0);
                        if let Some(bk) = row.get::<_, Option<String>>(1) {
                            old_blobs.push(bk);
                        }
                    }
                    tx.execute(
                        "UPDATE chains SET used_bytes = GREATEST(0, used_bytes - $2 + $3), last_active_ms = $4 WHERE chain_tag = $1",
                        &[&input.chain_tag, &freed, &snap_size, &now],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                    if legacy_snapshot {
                        tx.execute(
                            "UPDATE chains SET used_bytes =
                                COALESCE((SELECT SUM(size_bytes) FROM ops WHERE chain_tag = $1), 0) +
                                COALESCE((SELECT SUM(snapshot_size_bytes) FROM scopes WHERE chain_tag = $1), 0)
                             WHERE chain_tag = $1 AND NOT EXISTS (
                                SELECT 1 FROM scopes WHERE chain_tag = $1 AND snapshot_id IS NOT NULL AND snapshot_size_bytes IS NULL
                             )",
                            &[&input.chain_tag],
                        )
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    }
                    let ctrl = serde_json::json!({
                        "t": "compacted",
                        "o": pg.replica_id,
                        "c": input.chain_tag,
                        "d": input.device_id,
                        "s": input.scope_tag,
                        "f": input.new_floor,
                        "id": input.snapshot_file_id,
                    })
                    .to_string();
                    let _ = tx
                        .execute("SELECT pg_notify('ardia_sync_ctrl', $1)", &[&ctrl])
                        .await;
                    tx.commit()
                        .await
                        .map_err(|e| StoreError::Internal(e.to_string()))?;
                    Ok((input.new_floor, old_blobs))
                }
                .await;
                match tx_result {
                    Ok((floor, old_blobs)) => {
                        for key in old_blobs {
                            let _ = pg.blobs.delete(&key).await;
                        }
                        Ok(floor)
                    }
                    Err(err) => {
                        let _ = pg.blobs.delete(&snap_key).await;
                        Err(err)
                    }
                }
            }
        }
    }

    pub async fn remove_files(
        &self,
        chain_tag: &str,
        scope_tag: &str,
        file_ids: &[String],
    ) -> Result<(), StoreError> {
        if file_ids.is_empty() {
            return Ok(());
        }
        match self {
            RelayStore::Memory(mem) => {
                let mut to_delete = Vec::new();
                {
                    let mut state = mem.state.write();
                    let chain = state
                        .chains
                        .get_mut(chain_tag)
                        .ok_or(StoreError::ChainNotFound)?;
                    if let Some(scope) = chain.scopes.get_mut(scope_tag) {
                        let mut freed = 0i64;
                        scope.ops.retain(|op| {
                            if file_ids.iter().any(|id| id == &op.file_id) {
                                freed += op.size_bytes;
                                if let Some(bk) = &op.blob_key {
                                    to_delete.push(bk.clone());
                                }
                                false
                            } else {
                                true
                            }
                        });
                        chain.used_bytes = (chain.used_bytes - freed).max(0);
                    }
                }
                for key in to_delete {
                    let _ = mem.blobs.delete(&key).await;
                }
                Ok(())
            }
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let rows = tx
                    .query(
                        "DELETE FROM ops WHERE chain_tag = $1 AND scope_tag = $2 AND file_id = ANY($3) RETURNING size_bytes, blob_key",
                        &[&chain_tag, &scope_tag, &file_ids],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let mut freed = 0i64;
                let mut to_delete = Vec::new();
                for row in rows {
                    freed += row.get::<_, i64>(0);
                    if let Some(bk) = row.get::<_, Option<String>>(1) {
                        to_delete.push(bk);
                    }
                }
                if freed > 0 {
                    tx.execute(
                        "UPDATE chains SET used_bytes = GREATEST(0, used_bytes - $2) WHERE chain_tag = $1",
                        &[&chain_tag, &freed],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                }
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                for bk in to_delete {
                    let _ = pg.blobs.delete(&bk).await;
                }
                Ok(())
            }
        }
    }

    pub async fn list_devices(&self, chain_tag: &str) -> Result<Vec<DeviceRecord>, StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                let state = mem.state.read();
                let chain = state
                    .chains
                    .get(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                Ok(chain.devices.values().cloned().collect())
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let rows = conn
                    .query(
                        "SELECT device_id, ed25519_pub, enrolled_by, wrapped_cdk, created_at_ms, last_seen_ms FROM devices WHERE chain_tag = $1 ORDER BY created_at_ms ASC",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(rows
                    .into_iter()
                    .map(|r| DeviceRecord {
                        device_id: r.get(0),
                        ed25519_pub: r.get(1),
                        enrolled_by: r.get(2),
                        wrapped_cdk: r.get(3),
                        created_at_ms: r.get(4),
                        last_seen_ms: r.get(5),
                    })
                    .collect())
            }
        }
    }

    pub async fn enroll_device(
        &self,
        chain_tag: &str,
        new_device_id: &str,
        ed25519_pub: &str,
        enrolled_by: Option<String>,
        wrapped_cdk: Option<String>,
        max_devices_override: Option<usize>,
    ) -> Result<(), StoreError> {
        let entry = Enrollment {
            device_id: new_device_id,
            ed25519_pub,
            enrolled_by,
            wrapped_cdk,
            max_devices_override,
        };
        match self {
            RelayStore::Memory(mem) => mem
                .state
                .write()
                .chains
                .get_mut(chain_tag)
                .ok_or(StoreError::ChainNotFound)?
                .enroll(entry, mem.config.max_devices),
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                pg.enroll(&tx, chain_tag, entry).await?;
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(())
            }
        }
    }

    pub async fn revoke_device(
        &self,
        chain_tag: &str,
        target_device_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let chain = state
                    .chains
                    .get_mut(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                if chain.devices.remove(target_device_id).is_none() {
                    return Err(StoreError::NotFound);
                }
                let children = chain
                    .devices
                    .values()
                    .filter(|d| d.enrolled_by.as_deref() == Some(target_device_id))
                    .map(|d| d.device_id.clone())
                    .collect();
                Ok(children)
            }
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let affected = tx
                    .execute(
                        "DELETE FROM devices WHERE chain_tag = $1 AND device_id = $2",
                        &[&chain_tag, &target_device_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                if affected == 0 {
                    return Err(StoreError::NotFound);
                }
                let rows = tx
                    .query(
                        "SELECT device_id FROM devices WHERE chain_tag = $1 AND enrolled_by = $2",
                        &[&chain_tag, &target_device_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let ctrl = serde_json::json!({
                    "t": "revoke",
                    "o": pg.replica_id,
                    "c": chain_tag,
                    "d": target_device_id,
                })
                .to_string();
                let _ = tx
                    .execute("SELECT pg_notify('ardia_sync_ctrl', $1)", &[&ctrl])
                    .await;
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(rows.into_iter().map(|r| r.get(0)).collect())
            }
        }
    }

    pub async fn delete_chain(&self, chain_tag: &str, device_id: &str) -> Result<(), StoreError> {
        let now = now_ms();
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let chain = state
                    .chains
                    .get(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                if !chain.devices.contains_key(device_id) {
                    return Err(StoreError::Unauthorized);
                }
                state.chains.remove(chain_tag);
                state
                    .pairing_slots
                    .retain(|_, slot| slot.chain_tag != chain_tag);
                let MemState {
                    pairing_slots,
                    pairing_by_hash,
                    ..
                } = &mut *state;
                pairing_by_hash.retain(|_, slot| pairing_slots.contains_key(slot));
                state.deleted_chains.insert(
                    chain_tag.to_owned(),
                    DeletedChain {
                        deleted_at_ms: now,
                        blobs_purged: false,
                    },
                );
                Ok(())
            }
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                tx.query_opt(
                    "SELECT 1 FROM chains WHERE chain_tag = $1 FOR UPDATE",
                    &[&chain_tag],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?
                .ok_or(StoreError::ChainNotFound)?;
                tx.query_opt(
                    "SELECT 1 FROM devices WHERE chain_tag = $1 AND device_id = $2",
                    &[&chain_tag, &device_id],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?
                .ok_or(StoreError::Unauthorized)?;
                tx.execute(
                    "INSERT INTO deleted_chains (chain_tag, deleted_at_ms) VALUES ($1, $2)",
                    &[&chain_tag, &now],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?;
                tx.execute(
                    "DELETE FROM device_seqs WHERE chain_tag = $1",
                    &[&chain_tag],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?;
                tx.execute("DELETE FROM chains WHERE chain_tag = $1", &[&chain_tag])
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let ctrl = serde_json::json!({
                    "t": "chain_deleted",
                    "o": pg.replica_id,
                    "c": chain_tag,
                })
                .to_string();
                tx.execute("SELECT pg_notify('ardia_sync_ctrl', $1)", &[&ctrl])
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))
            }
        }
    }

    pub async fn chain_deleted(&self, chain_tag: &str) -> Result<bool, StoreError> {
        match self {
            RelayStore::Memory(mem) => Ok(mem.state.read().deleted_chains.contains_key(chain_tag)),
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "SELECT 1 FROM deleted_chains WHERE chain_tag = $1",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(row.is_some())
            }
        }
    }

    pub async fn purge_deleted_blobs(&self, now: i64) -> Result<(), StoreError> {
        let blobs = match self {
            RelayStore::Memory(mem) => &mem.blobs,
            RelayStore::Postgres(pg) => &pg.blobs,
        };
        let mut failure = None;
        for (chain_tag, deleted_at_ms) in self.unpurged_chains().await? {
            if let Err(err) = blobs.delete_chain(&chain_tag).await {
                failure = Some(StoreError::Internal(err.to_string()));
                continue;
            }
            if now.saturating_sub(deleted_at_ms) >= LATE_UPLOAD_WINDOW_MS {
                self.mark_blobs_purged(&chain_tag).await?;
            }
        }
        failure.map_or(Ok(()), Err)
    }

    async fn unpurged_chains(&self) -> Result<Vec<(String, i64)>, StoreError> {
        match self {
            RelayStore::Memory(mem) => Ok(mem
                .state
                .read()
                .deleted_chains
                .iter()
                .filter(|(_, chain)| !chain.blobs_purged)
                .map(|(tag, chain)| (tag.clone(), chain.deleted_at_ms))
                .collect()),
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let rows = conn
                    .query(
                        "SELECT chain_tag, deleted_at_ms FROM deleted_chains WHERE NOT blobs_purged ORDER BY deleted_at_ms",
                        &[],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(rows.into_iter().map(|r| (r.get(0), r.get(1))).collect())
            }
        }
    }

    async fn mark_blobs_purged(&self, chain_tag: &str) -> Result<(), StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                if let Some(chain) = mem.state.write().deleted_chains.get_mut(chain_tag) {
                    chain.blobs_purged = true;
                }
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                conn.execute(
                    "UPDATE deleted_chains SET blobs_purged = TRUE WHERE chain_tag = $1",
                    &[&chain_tag],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?;
            }
        }
        Ok(())
    }

    pub async fn rotate_key(
        &self,
        chain_tag: &str,
        expected_key_epoch: i64,
        recovery_wrapped_cdk: Option<String>,
        device_wrapped_cdks: HashMap<String, String>,
    ) -> Result<i64, StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let chain = state
                    .chains
                    .get_mut(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                if chain.key_epoch != expected_key_epoch {
                    return Err(StoreError::Conflict("key epoch mismatch".to_owned()));
                }
                chain.key_epoch += 1;
                if let Some(rcdk) = recovery_wrapped_cdk {
                    chain.wrapped_cdk = Some(rcdk);
                }
                for (dev_id, wcdk) in device_wrapped_cdks {
                    if let Some(dev) = chain.devices.get_mut(&dev_id) {
                        dev.wrapped_cdk = Some(wcdk);
                    }
                }
                Ok(chain.key_epoch)
            }
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = tx
                    .query_opt(
                        "UPDATE chains SET key_epoch = key_epoch + 1, wrapped_cdk = COALESCE($3, wrapped_cdk) WHERE chain_tag = $1 AND key_epoch = $2 RETURNING key_epoch",
                        &[&chain_tag, &expected_key_epoch, &recovery_wrapped_cdk],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let Some(row) = row else {
                    return Err(StoreError::Conflict("key epoch mismatch".to_owned()));
                };
                let new_epoch: i64 = row.get(0);
                for (dev_id, wcdk) in device_wrapped_cdks {
                    tx.execute(
                        "UPDATE devices SET wrapped_cdk = $3 WHERE chain_tag = $1 AND device_id = $2",
                        &[&chain_tag, &dev_id, &wcdk],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                }
                let ctrl = serde_json::json!({
                    "t": "key_rotated",
                    "o": pg.replica_id,
                    "c": chain_tag,
                    "ke": new_epoch,
                })
                .to_string();
                let _ = tx
                    .execute("SELECT pg_notify('ardia_sync_ctrl', $1)", &[&ctrl])
                    .await;
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(new_epoch)
            }
        }
    }

    pub async fn bump_log_epoch(&self, chain_tag: &str) -> Result<i64, StoreError> {
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let chain = state
                    .chains
                    .get_mut(chain_tag)
                    .ok_or(StoreError::ChainNotFound)?;
                chain.log_epoch += 1;
                Ok(chain.log_epoch)
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "UPDATE chains SET log_epoch = log_epoch + 1 WHERE chain_tag = $1 RETURNING log_epoch",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                    .ok_or(StoreError::ChainNotFound)?;
                Ok(row.get(0))
            }
        }
    }

    pub async fn pair_open(
        &self,
        chain_tag: &str,
        opener_device_id: &str,
        opener_payload: String,
        ttl_ms: i64,
    ) -> Result<PairingOpenResult, StoreError> {
        let now = now_ms();
        let expires_at_ms = now + ttl_ms.clamp(30_000, 180_000);
        let slot_id = uuid::Uuid::new_v4().to_string();
        let code = generate_pairing_code();
        let code_hash = hash_pairing_code(&code);
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                if !state.chains.contains_key(chain_tag) {
                    return Err(StoreError::ChainNotFound);
                }
                state
                    .pairing_by_hash
                    .insert(code_hash.clone(), slot_id.clone());
                state.pairing_slots.insert(
                    slot_id.clone(),
                    MemPairingSlot {
                        slot_id: slot_id.clone(),
                        code_hash,
                        chain_tag: chain_tag.to_owned(),
                        opener_device_id: opener_device_id.to_owned(),
                        opener_payload,
                        joiner_device_name: None,
                        joiner_ed25519_pub: None,
                        joiner_payload: None,
                        confirm_bundle: None,
                        attempts: 0,
                        max_attempts: 3,
                        expires_at_ms,
                        consumed: false,
                    },
                );
                Ok(PairingOpenResult {
                    slot_id,
                    code,
                    expires_at_ms,
                })
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                conn.execute(
                    "INSERT INTO pairing_slots (slot_id, code_hash, chain_tag, opener_device_id, opener_payload, expires_at_ms) VALUES ($1, $2, $3, $4, $5, $6)",
                    &[&slot_id, &code_hash, &chain_tag, &opener_device_id, &opener_payload, &expires_at_ms],
                )
                .await
                .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(PairingOpenResult {
                    slot_id,
                    code,
                    expires_at_ms,
                })
            }
        }
    }

    pub async fn pair_join(
        &self,
        code: &str,
        joiner_device_name: String,
        joiner_ed25519_pub: String,
        joiner_payload: String,
    ) -> Result<PairingJoinResult, StoreError> {
        let now = now_ms();
        let code_hash = hash_pairing_code(code);
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let Some(slot_id) = state.pairing_by_hash.get(&code_hash).cloned() else {
                    return Err(StoreError::NotFound);
                };
                let Some(slot) = state.pairing_slots.get_mut(&slot_id) else {
                    return Err(StoreError::NotFound);
                };
                if slot.consumed || now > slot.expires_at_ms || slot.attempts >= slot.max_attempts {
                    return Err(StoreError::PairingBurned);
                }
                if slot.joiner_ed25519_pub.is_some() {
                    slot.attempts += 1;
                    return Err(StoreError::PairingBurned);
                }
                slot.attempts += 1;
                slot.joiner_device_name = Some(joiner_device_name);
                slot.joiner_ed25519_pub = Some(joiner_ed25519_pub);
                slot.joiner_payload = Some(joiner_payload);
                Ok(PairingJoinResult {
                    slot_id: slot.slot_id.clone(),
                    opener_payload: slot.opener_payload.clone(),
                    expires_at_ms: slot.expires_at_ms,
                })
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "UPDATE pairing_slots SET attempts = attempts + 1, joiner_device_name = $2, joiner_ed25519_pub = $3, joiner_payload = $4 WHERE code_hash = $1 AND NOT consumed AND expires_at_ms > $5 AND attempts < max_attempts AND joiner_ed25519_pub IS NULL RETURNING slot_id, opener_payload, expires_at_ms",
                        &[&code_hash, &joiner_device_name, &joiner_ed25519_pub, &joiner_payload, &now],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let Some(row) = row else {
                    return Err(StoreError::PairingBurned);
                };
                Ok(PairingJoinResult {
                    slot_id: row.get(0),
                    opener_payload: row.get(1),
                    expires_at_ms: row.get(2),
                })
            }
        }
    }

    pub async fn pair_confirm(&self, input: PairConfirmInput) -> Result<(), StoreError> {
        let now = now_ms();
        let enrollment = |ed25519_pub| Enrollment {
            device_id: &input.new_device_id,
            ed25519_pub,
            enrolled_by: Some(input.opener_device_id.clone()),
            wrapped_cdk: input.wrapped_cdk,
            max_devices_override: input.max_devices_override,
        };
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let MemState {
                    chains,
                    pairing_slots,
                    ..
                } = &mut *state;
                let slot = pairing_slots
                    .get_mut(&input.slot_id)
                    .ok_or(StoreError::NotFound)?;
                if slot.chain_tag != input.chain_tag
                    || slot.opener_device_id != input.opener_device_id
                    || slot.consumed
                    || now >= slot.expires_at_ms
                {
                    return Err(StoreError::Unauthorized);
                }
                if slot.confirm_bundle.is_some() {
                    return Err(StoreError::Conflict("pairing slot unavailable".to_owned()));
                }
                let joiner_pub = slot
                    .joiner_ed25519_pub
                    .as_deref()
                    .ok_or_else(|| StoreError::Conflict("joiner not ready".to_owned()))?;
                chains
                    .get_mut(&input.chain_tag)
                    .ok_or(StoreError::ChainNotFound)?
                    .enroll(enrollment(joiner_pub), mem.config.max_devices)?;
                slot.confirm_bundle = Some(input.confirm_bundle);
                Ok(())
            }
            RelayStore::Postgres(pg) => {
                let mut conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let tx = conn
                    .transaction()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = tx
                    .query_opt(
                        "UPDATE pairing_slots SET confirm_bundle = $4 WHERE slot_id = $1 AND chain_tag = $2 AND opener_device_id = $3 AND NOT consumed AND expires_at_ms > $5 AND joiner_ed25519_pub IS NOT NULL AND confirm_bundle IS NULL RETURNING joiner_ed25519_pub",
                        &[&input.slot_id, &input.chain_tag, &input.opener_device_id, &input.confirm_bundle, &now],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let Some(row) = row else {
                    return Err(StoreError::Conflict("pairing slot unavailable".to_owned()));
                };
                pg.enroll(&tx, &input.chain_tag, enrollment(row.get(0)))
                    .await?;
                tx.commit()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))
            }
        }
    }

    pub async fn pair_poll(
        &self,
        slot_id: &str,
        consume_if_ready: bool,
    ) -> Result<PairingPollResult, StoreError> {
        let now = now_ms();
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                let slot = state
                    .pairing_slots
                    .get_mut(slot_id)
                    .ok_or(StoreError::NotFound)?;
                if now > slot.expires_at_ms {
                    return Err(StoreError::PairingBurned);
                }
                if let Some(bundle) = slot.confirm_bundle.clone() {
                    let chain_tag = slot.chain_tag.clone();
                    let code_hash = slot.code_hash.clone();
                    if consume_if_ready {
                        slot.consumed = true;
                        state.pairing_by_hash.remove(&code_hash);
                        state.pairing_slots.remove(slot_id);
                    }
                    return Ok(PairingPollResult {
                        status: "confirmed".to_owned(),
                        chain_tag: Some(chain_tag),
                        confirm_bundle: Some(bundle),
                        joiner_device_name: None,
                        joiner_ed25519_pub: None,
                        joiner_payload: None,
                    });
                }
                if slot.joiner_ed25519_pub.is_some() {
                    return Ok(PairingPollResult {
                        status: "joined".to_owned(),
                        chain_tag: None,
                        confirm_bundle: None,
                        joiner_device_name: slot.joiner_device_name.clone(),
                        joiner_ed25519_pub: slot.joiner_ed25519_pub.clone(),
                        joiner_payload: slot.joiner_payload.clone(),
                    });
                }
                Ok(PairingPollResult {
                    status: "waiting".to_owned(),
                    chain_tag: None,
                    confirm_bundle: None,
                    joiner_device_name: None,
                    joiner_ed25519_pub: None,
                    joiner_payload: None,
                })
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "SELECT chain_tag, joiner_device_name, joiner_ed25519_pub, joiner_payload, confirm_bundle, expires_at_ms, consumed FROM pairing_slots WHERE slot_id = $1",
                        &[&slot_id],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?
                    .ok_or(StoreError::NotFound)?;
                let expires_at_ms: i64 = row.get(5);
                let consumed: bool = row.get(6);
                if consumed || now > expires_at_ms {
                    return Err(StoreError::PairingBurned);
                }
                let confirm_bundle: Option<String> = row.get(4);
                if let Some(bundle) = confirm_bundle {
                    let chain_tag: String = row.get(0);
                    if consume_if_ready {
                        let _ = conn
                            .execute("DELETE FROM pairing_slots WHERE slot_id = $1", &[&slot_id])
                            .await;
                    }
                    return Ok(PairingPollResult {
                        status: "confirmed".to_owned(),
                        chain_tag: Some(chain_tag),
                        confirm_bundle: Some(bundle),
                        joiner_device_name: None,
                        joiner_ed25519_pub: None,
                        joiner_payload: None,
                    });
                }
                let joiner_pub: Option<String> = row.get(2);
                if joiner_pub.is_some() {
                    return Ok(PairingPollResult {
                        status: "joined".to_owned(),
                        chain_tag: None,
                        confirm_bundle: None,
                        joiner_device_name: row.get(1),
                        joiner_ed25519_pub: joiner_pub,
                        joiner_payload: row.get(3),
                    });
                }
                Ok(PairingPollResult {
                    status: "waiting".to_owned(),
                    chain_tag: None,
                    confirm_bundle: None,
                    joiner_device_name: None,
                    joiner_ed25519_pub: None,
                    joiner_payload: None,
                })
            }
        }
    }

    pub async fn chain_exists(&self, chain_tag: &str) -> Result<bool, StoreError> {
        match self {
            RelayStore::Memory(mem) => Ok(mem.state.read().chains.contains_key(chain_tag)),
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt("SELECT 1 FROM chains WHERE chain_tag = $1", &[&chain_tag])
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(row.is_some())
            }
        }
    }

    pub async fn get_billing_subscription(
        &self,
        chain_tag: &str,
    ) -> Result<Option<BillingSubscription>, StoreError> {
        match self {
            RelayStore::Memory(mem) => Ok(mem
                .state
                .read()
                .billing_subscriptions
                .get(chain_tag)
                .cloned()),
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn
                    .query_opt(
                        "SELECT chain_tag, stripe_customer_id, stripe_subscription_id, status, tier, current_period_end_ms, cancel_at_period_end, quota_bytes, max_devices, last_event_created, updated_at_ms FROM billing_subscriptions WHERE chain_tag = $1",
                        &[&chain_tag],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(row.map(|r| BillingSubscription {
                    chain_tag: r.get(0),
                    stripe_customer_id: r.get(1),
                    stripe_subscription_id: r.get(2),
                    status: r.get(3),
                    tier: r.get(4),
                    current_period_end_ms: r.get(5),
                    cancel_at_period_end: r.get(6),
                    quota_bytes: r.get(7),
                    max_devices: r.get(8),
                    last_event_created: r.get(9),
                    updated_at_ms: r.get(10),
                }))
            }
        }
    }

    pub async fn find_billing_chain_tag(
        &self,
        subscription_id: &str,
    ) -> Result<Option<String>, StoreError> {
        match self {
            RelayStore::Memory(mem) => Ok(mem
                .state
                .read()
                .billing_subscriptions
                .values()
                .find(|b| b.stripe_subscription_id.as_deref() == Some(subscription_id))
                .map(|b| b.chain_tag.clone())),
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let row = conn.query_opt(
                    "SELECT chain_tag FROM billing_subscriptions WHERE stripe_subscription_id = $1 LIMIT 1",
                    &[&subscription_id],
                ).await.map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(row.map(|r| r.get(0)))
            }
        }
    }

    pub async fn upsert_billing_subscription(
        &self,
        mut record: BillingSubscription,
        can_replace: bool,
    ) -> Result<bool, StoreError> {
        let Some(subscription_id) = record.stripe_subscription_id.as_deref() else {
            return Ok(false);
        };
        match self {
            RelayStore::Memory(mem) => {
                let mut state = mem.state.write();
                if let Some(existing) = state.billing_subscriptions.get(&record.chain_tag) {
                    if !existing.accepts_event(
                        subscription_id,
                        record.last_event_created,
                        can_replace,
                    ) {
                        return Ok(false);
                    }
                    if record.stripe_customer_id.is_none() {
                        record.stripe_customer_id = existing.stripe_customer_id.clone();
                    }
                    if record.quota_bytes.is_none() {
                        record.quota_bytes = existing.quota_bytes;
                    }
                    if record.max_devices.is_none() {
                        record.max_devices = existing.max_devices;
                    }
                }
                state
                    .billing_subscriptions
                    .insert(record.chain_tag.clone(), record);
                Ok(true)
            }
            RelayStore::Postgres(pg) => {
                let conn = pg
                    .pool
                    .get()
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                let affected = conn
                    .execute(
                        "INSERT INTO billing_subscriptions (chain_tag, stripe_customer_id, stripe_subscription_id, status, tier, current_period_end_ms, cancel_at_period_end, quota_bytes, max_devices, last_event_created, updated_at_ms) \
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
                         ON CONFLICT (chain_tag) DO UPDATE SET \
                           stripe_customer_id = COALESCE(EXCLUDED.stripe_customer_id, billing_subscriptions.stripe_customer_id), \
                           stripe_subscription_id = EXCLUDED.stripe_subscription_id, \
                           status = EXCLUDED.status, \
                           tier = EXCLUDED.tier, \
                           current_period_end_ms = EXCLUDED.current_period_end_ms, \
                           cancel_at_period_end = EXCLUDED.cancel_at_period_end, \
                           quota_bytes = COALESCE(EXCLUDED.quota_bytes, billing_subscriptions.quota_bytes), \
                           max_devices = COALESCE(EXCLUDED.max_devices, billing_subscriptions.max_devices), \
                           last_event_created = EXCLUDED.last_event_created, \
                           updated_at_ms = EXCLUDED.updated_at_ms \
                         WHERE EXCLUDED.last_event_created >= billing_subscriptions.last_event_created \
                           AND CASE \
                             WHEN billing_subscriptions.stripe_subscription_id IS NULL THEN TRUE \
                             WHEN billing_subscriptions.stripe_subscription_id = EXCLUDED.stripe_subscription_id \
                               THEN billing_subscriptions.status NOT IN ('canceled', 'incomplete_expired') \
                             ELSE $12 AND billing_subscriptions.status IN ('canceled', 'incomplete_expired') \
                           END",
                        &[
                            &record.chain_tag,
                            &record.stripe_customer_id,
                            &record.stripe_subscription_id,
                            &record.status,
                            &record.tier,
                            &record.current_period_end_ms,
                            &record.cancel_at_period_end,
                            &record.quota_bytes,
                            &record.max_devices,
                            &record.last_event_created,
                            &record.updated_at_ms,
                            &can_replace,
                        ],
                    )
                    .await
                    .map_err(|e| StoreError::Internal(e.to_string()))?;
                Ok(affected > 0)
            }
        }
    }
}

pub const PULL_PAGE_INLINE_B64_BYTES: usize = 4 * 1024 * 1024;

fn within_page_budget(mut ops: Vec<OpEntry>, has_more: bool) -> (Vec<OpEntry>, bool) {
    let mut inline = 0usize;
    let mut kept = 0usize;
    for op in &ops {
        let size = op.inline_b64.as_ref().map_or(0, String::len);
        if kept > 0 && inline + size > PULL_PAGE_INLINE_B64_BYTES {
            break;
        }
        inline += size;
        kept += 1;
    }
    let cut = kept < ops.len();
    ops.truncate(kept);
    (ops, has_more || cut)
}

fn highest_device_seq(
    map: &HashMap<(String, i64), (String, i64, String)>,
    device_id: &str,
) -> (i64, Option<String>) {
    let mut highest_seq = 0i64;
    let mut highest_hash = None;
    for ((d, cseq), (hash, _, _)) in map {
        if d == device_id && *cseq >= highest_seq {
            highest_seq = *cseq;
            highest_hash = Some(hash.clone());
        }
    }
    (highest_seq, highest_hash)
}
