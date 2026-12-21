use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::{mpsc, oneshot};

const NOTIFICATION_LIMIT: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Hello {
        relay_url: String,
        server_time_ms: i64,
        log_epoch: i64,
        key_epoch: i64,
        session_id: String,
    },
    Op {
        scope_tag: String,
        server_seq: i64,
        file_id: String,
        device_id: String,
        client_seq: i64,
        sha256: String,
        size_bytes: i64,
        key_epoch: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        inline_b64: Option<String>,
    },
    Compacted {
        scope_tag: String,
        floor_seq: i64,
        snapshot_id: String,
    },
    KeyRotated {
        key_epoch: i64,
    },
    Revoked,
    Goaway {
        jitter_ms: u64,
    },
    Pong {
        server_time_ms: i64,
    },
}

struct SessionHandle {
    conn_id: u64,
    device_id: String,
    session_id: String,
    tx: mpsc::Sender<Arc<ServerFrame>>,
    terminal: oneshot::Sender<ServerFrame>,
}

pub struct Notifications {
    frames: mpsc::Receiver<Arc<ServerFrame>>,
    terminal: oneshot::Receiver<ServerFrame>,
}

impl Notifications {
    pub async fn recv(&mut self) -> Option<Arc<ServerFrame>> {
        tokio::select! {
            biased;
            end = &mut self.terminal => end.ok().map(Arc::new),
            frame = self.frames.recv() => frame,
        }
    }
}

#[derive(Default)]
pub struct Hub {
    next_conn_id: AtomicU64,
    suspended: AtomicBool,
    chains: Mutex<HashMap<String, Vec<SessionHandle>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterError {
    DeviceCloned,
    ListenerUnavailable,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn set_listening(&self, listening: bool) {
        self.suspended.store(!listening, Ordering::Release);
        if !listening {
            self.broadcast_goaway();
        }
    }

    pub fn register(
        &self,
        chain_tag: &str,
        device_id: &str,
        session_id: &str,
        replace_same_session: bool,
    ) -> Result<(u64, Notifications), RegisterError> {
        let mut chains = self.chains.lock();
        if self.suspended.load(Ordering::Acquire) {
            return Err(RegisterError::ListenerUnavailable);
        }
        let list = chains.entry(chain_tag.to_owned()).or_default();
        list.retain(|s| !s.tx.is_closed());
        if let Some(existing) = list.iter().find(|s| s.device_id == device_id) {
            if existing.session_id != session_id && !replace_same_session {
                return Err(RegisterError::DeviceCloned);
            }
            list.retain(|s| s.device_id != device_id);
        }
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, frames) = mpsc::channel(NOTIFICATION_LIMIT);
        let (terminal, end) = oneshot::channel();
        list.push(SessionHandle {
            conn_id,
            device_id: device_id.to_owned(),
            session_id: session_id.to_owned(),
            tx,
            terminal,
        });
        Ok((
            conn_id,
            Notifications {
                frames,
                terminal: end,
            },
        ))
    }

    pub fn unregister(&self, chain_tag: &str, device_id: &str, conn_id: u64) {
        let mut chains = self.chains.lock();
        if let Some(list) = chains.get_mut(chain_tag) {
            list.retain(|s| !(s.device_id == device_id && s.conn_id == conn_id));
            if list.is_empty() {
                chains.remove(chain_tag);
            }
        }
    }

    pub fn broadcast_except(
        &self,
        chain_tag: &str,
        exclude_device: Option<&str>,
        frame: ServerFrame,
    ) {
        let mut chains = self.chains.lock();
        if let Some(list) = chains.get_mut(chain_tag) {
            let frame = Arc::new(frame);
            list.retain(|s| {
                if exclude_device.is_some_and(|d| d == s.device_id) {
                    return !s.tx.is_closed();
                }
                s.tx.try_send(Arc::clone(&frame)).is_ok()
            });
            if list.is_empty() {
                chains.remove(chain_tag);
            }
        }
    }

    pub fn disconnect_device(&self, chain_tag: &str, device_id: &str) {
        let mut chains = self.chains.lock();
        if let Some(list) = chains.get_mut(chain_tag) {
            if let Some(index) = list.iter().position(|s| s.device_id == device_id) {
                let _ = list.swap_remove(index).terminal.send(ServerFrame::Revoked);
            }
            if list.is_empty() {
                chains.remove(chain_tag);
            }
        }
    }

    pub fn disconnect_chain(&self, chain_tag: &str) {
        for handle in self.chains.lock().remove(chain_tag).unwrap_or_default() {
            let _ = handle.terminal.send(ServerFrame::Revoked);
        }
    }

    pub fn broadcast_goaway(&self) {
        let mut chains = self.chains.lock();
        let mut idx = 0u64;
        for list in chains.values_mut() {
            for handle in list.drain(..) {
                let jitter_ms = 250 + (idx % 12) * 200;
                idx += 1;
                let _ = handle.terminal.send(ServerFrame::Goaway { jitter_ms });
            }
        }
        chains.clear();
    }

    pub fn stats(&self) -> (usize, usize) {
        let chains = self.chains.lock();
        let active_chains = chains.len();
        let ws_sessions: usize = chains.values().map(Vec::len).sum();
        (active_chains, ws_sessions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_lagging_sessions_disconnect_and_reconnect_from_the_log() {
        let hub = Hub::new();
        let (old, mut slow) = hub.register("chain", "slow", "one", false).unwrap();
        let (_, mut fast) = hub.register("chain", "fast", "two", false).unwrap();
        for epoch in 0..=NOTIFICATION_LIMIT {
            let key_epoch = epoch as i64;
            hub.broadcast_except("chain", None, ServerFrame::KeyRotated { key_epoch });
            assert!(
                matches!(*fast.recv().await.unwrap(), ServerFrame::KeyRotated { key_epoch: n } if n == key_epoch)
            );
        }
        assert_eq!(hub.stats(), (1, 1));
        assert!(slow.recv().await.is_none());
        let (_, mut fresh) = hub.register("chain", "slow", "three", false).unwrap();
        hub.unregister("chain", "slow", old);
        hub.broadcast_except(
            "chain",
            Some("fast"),
            ServerFrame::KeyRotated { key_epoch: 99 },
        );
        assert!(matches!(
            *fresh.recv().await.unwrap(),
            ServerFrame::KeyRotated { key_epoch: 99 }
        ));
        assert!(fast.frames.is_empty());
    }

    #[tokio::test]
    async fn terminal_events_take_priority_even_at_capacity() {
        let hub = Hub::new();
        let (_, mut first) = hub.register("chain", "a", "one", false).unwrap();
        let (_, mut second) = hub.register("chain", "b", "two", false).unwrap();
        for _ in 0..NOTIFICATION_LIMIT {
            hub.broadcast_except("chain", None, ServerFrame::KeyRotated { key_epoch: 2 });
        }
        hub.disconnect_device("chain", "a");
        hub.broadcast_goaway();
        assert!(matches!(*first.recv().await.unwrap(), ServerFrame::Revoked));
        assert!(matches!(
            *second.recv().await.unwrap(),
            ServerFrame::Goaway { .. }
        ));
        assert_eq!(hub.stats(), (0, 0));
    }
}
