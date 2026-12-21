pub mod auth;
pub mod billing;
pub mod blobs;
pub mod cache;
pub mod config;
pub mod http;
pub mod hub;
pub mod pg_pool;
pub mod rate;
pub mod store;

use crate::blobs::BlobStore;
use crate::cache::PubKeyCache;
use crate::config::RelayConfig;
use crate::http::{AppState, router};
use crate::hub::{Hub, ServerFrame};
use crate::store::RelayStore;
use futures::StreamExt;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_postgres::AsyncMessage;

pub async fn build_state(config: RelayConfig) -> Result<AppState, Box<dyn std::error::Error>> {
    let blobs = match &config.objects_url {
        Some(url) => BlobStore::seaweed(url.clone())?,
        None => BlobStore::memory(),
    };
    let hub = Arc::new(Hub::new());
    let pubkey_cache = Arc::new(PubKeyCache::default());
    let replica_id = uuid::Uuid::new_v4().to_string();
    let store = match &config.database_url {
        Some(url) => {
            spawn_pg_notify_listener(
                url.clone(),
                replica_id.clone(),
                Arc::clone(&hub),
                Arc::clone(&pubkey_cache),
            );
            RelayStore::postgres(url, blobs, config.clone(), replica_id).await?
        }
        None => RelayStore::memory(blobs, config.clone()),
    };
    spawn_deleted_blob_purge(store.clone());
    Ok(AppState::with_cache(config, store, hub, pubkey_cache))
}

fn spawn_deleted_blob_purge(store: RelayStore) {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(std::time::Duration::from_secs(60));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            if let Err(err) = store.purge_deleted_blobs(crate::auth::now_ms()).await {
                tracing::warn!("deleted sync data purge will retry: {err}");
            }
        }
    });
}

fn spawn_pg_notify_listener(
    database_url: String,
    replica_id: String,
    hub: Arc<Hub>,
    pubkey_cache: Arc<PubKeyCache>,
) {
    hub.set_listening(false);
    pubkey_cache.set_listening(false);
    tokio::spawn(async move {
        loop {
            if let Err(err) = listen_once(&database_url, &replica_id, &hub, &pubkey_cache).await {
                tracing::warn!("postgres notify listener reconnect: {err}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

struct Subscription<'a> {
    hub: &'a Hub,
    keys: &'a PubKeyCache,
}

impl<'a> Subscription<'a> {
    fn active(hub: &'a Hub, keys: &'a PubKeyCache) -> Self {
        keys.set_listening(true);
        hub.set_listening(true);
        Self { hub, keys }
    }
}

impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        self.keys.set_listening(false);
        self.hub.set_listening(false);
    }
}

async fn listen_once(
    database_url: &str,
    replica_id: &str,
    hub: &Hub,
    pubkey_cache: &PubKeyCache,
) -> Result<(), tokio_postgres::Error> {
    let (client, mut connection) =
        tokio_postgres::connect(database_url, tokio_postgres::NoTls).await?;
    let listen = client.batch_execute("LISTEN ardia_sync_op; LISTEN ardia_sync_ctrl;");
    tokio::pin!(listen);
    let mut stream = futures::stream::poll_fn(move |cx| connection.poll_message(cx));
    let mut subscription = None;
    loop {
        let message = tokio::select! {
            result = &mut listen, if subscription.is_none() => {
                result?;
                subscription = Some(Subscription::active(hub, pubkey_cache));
                continue;
            }
            event = stream.next() => match event {
                Some(message) => message?,
                None => return Ok(()),
            },
        };
        let AsyncMessage::Notification(notification) = message else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(notification.payload()) else {
            continue;
        };
        if val.get("o").and_then(|v| v.as_str()) == Some(replica_id) {
            continue;
        }
        match notification.channel() {
            "ardia_sync_op" => dispatch_op_notify(hub, &val),
            "ardia_sync_ctrl" => dispatch_ctrl_notify(hub, pubkey_cache, &val),
            _ => {}
        }
    }
}

fn dispatch_op_notify(hub: &Hub, val: &serde_json::Value) {
    if let (Some(chain_tag), Some(scope_tag), Some(server_seq), Some(file_id), Some(device_id)) = (
        val.get("c").and_then(|v| v.as_str()),
        val.get("s").and_then(|v| v.as_str()),
        val.get("q").and_then(|v| v.as_i64()),
        val.get("f").and_then(|v| v.as_str()),
        val.get("d").and_then(|v| v.as_str()),
    ) {
        hub.broadcast_except(
            chain_tag,
            Some(device_id),
            ServerFrame::Op {
                scope_tag: scope_tag.to_owned(),
                server_seq,
                file_id: file_id.to_owned(),
                device_id: device_id.to_owned(),
                client_seq: val.get("cs").and_then(|v| v.as_i64()).unwrap_or(0),
                sha256: val
                    .get("h")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                size_bytes: val.get("sz").and_then(|v| v.as_i64()).unwrap_or(0),
                key_epoch: val.get("ke").and_then(|v| v.as_i64()).unwrap_or(1),
                inline_b64: val.get("b").and_then(|v| v.as_str()).map(str::to_owned),
            },
        );
    }
}

fn dispatch_ctrl_notify(hub: &Hub, pubkey_cache: &PubKeyCache, val: &serde_json::Value) {
    let Some(kind) = val.get("t").and_then(|v| v.as_str()) else {
        return;
    };
    let Some(chain_tag) = val.get("c").and_then(|v| v.as_str()) else {
        return;
    };
    match kind {
        "revoke" => {
            if let Some(device_id) = val.get("d").and_then(|v| v.as_str()) {
                pubkey_cache.evict(chain_tag, device_id);
                hub.disconnect_device(chain_tag, device_id);
            }
        }
        "chain_deleted" => {
            pubkey_cache.evict_chain(chain_tag);
            hub.disconnect_chain(chain_tag);
        }
        "key_changed" => {
            if let Some(device_id) = val.get("d").and_then(|v| v.as_str()) {
                pubkey_cache.evict(chain_tag, device_id);
            }
        }
        "key_rotated" => {
            if let Some(key_epoch) = val.get("ke").and_then(|v| v.as_i64()) {
                hub.broadcast_except(chain_tag, None, ServerFrame::KeyRotated { key_epoch });
            }
        }
        "compacted" => {
            if let (Some(scope_tag), Some(floor_seq), Some(snapshot_id)) = (
                val.get("s").and_then(|v| v.as_str()),
                val.get("f").and_then(|v| v.as_i64()),
                val.get("id").and_then(|v| v.as_str()),
            ) {
                let exclude = val.get("d").and_then(|v| v.as_str());
                hub.broadcast_except(
                    chain_tag,
                    exclude,
                    ServerFrame::Compacted {
                        scope_tag: scope_tag.to_owned(),
                        floor_seq,
                        snapshot_id: snapshot_id.to_owned(),
                    },
                );
            }
        }
        _ => {}
    }
}

pub async fn bind_and_serve(
    state: AppState,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), std::io::Error> {
    let bind_addr = format!("{}:{}", state.config.host, state.config.port);
    let listener = TcpListener::bind(&bind_addr).await?;
    let addr = listener.local_addr()?;
    let app = router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    Ok((addr, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::RegisterError;
    use ed25519_dalek::SigningKey;

    #[tokio::test]
    async fn notification_gap_invalidates_sessions_and_pending_key_reads() {
        let hub = Hub::new();
        let keys = PubKeyCache::default();
        let key = SigningKey::from_bytes(&[1; 32]).verifying_key();
        let listener = Subscription::active(&hub, &keys);
        let (_, before) = keys.lookup("chain", "phone");
        keys.insert_if_current("chain", "phone", key, before);
        assert_eq!(keys.lookup("chain", "phone").0, Some(key));
        let (id, mut old) = hub.register("chain", "phone", "session", false).unwrap();
        hub.broadcast_except("chain", None, ServerFrame::KeyRotated { key_epoch: 2 });
        drop(listener);
        assert!(matches!(
            *old.recv().await.unwrap(),
            ServerFrame::Goaway { .. }
        ));
        assert!(keys.is_empty());
        assert_eq!(hub.stats(), (0, 0));
        assert!(matches!(
            hub.register("chain", "phone", "session", false),
            Err(RegisterError::ListenerUnavailable)
        ));
        let (_, during) = keys.lookup("chain", "phone");
        keys.insert_if_current("chain", "phone", key, during);
        assert!(keys.is_empty());

        let _resumed = Subscription::active(&hub, &keys);
        for generation in [before, during] {
            keys.insert_if_current("chain", "phone", key, generation);
            assert!(keys.is_empty());
        }
        let (_, current) = keys.lookup("chain", "phone");
        keys.insert_if_current("chain", "phone", key, current);
        let (_, mut fresh) = hub.register("chain", "phone", "next", false).unwrap();
        hub.unregister("chain", "phone", id);
        assert_eq!(hub.stats(), (1, 1));
        dispatch_ctrl_notify(
            &hub,
            &keys,
            &serde_json::json!({"t":"revoke","c":"chain","d":"phone"}),
        );
        assert!(matches!(*fresh.recv().await.unwrap(), ServerFrame::Revoked));
        keys.insert_if_current("chain", "phone", key, current);
        assert!(keys.is_empty());
    }
}
