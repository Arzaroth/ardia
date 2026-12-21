use ed25519_dalek::VerifyingKey;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const DEFAULT_MAX_ENTRIES: usize = 50_000;
const DEFAULT_TTL: Duration = Duration::from_secs(300);

struct CachedKey {
    key: VerifyingKey,
    expires_at: Instant,
}

#[derive(Default)]
struct KeyState {
    entries: HashMap<(String, String), CachedKey>,
    generation: u64,
    suspended: bool,
}

pub struct PubKeyCache {
    state: RwLock<KeyState>,
    max_entries: usize,
    ttl: Duration,
}

impl Default for PubKeyCache {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_ENTRIES, DEFAULT_TTL)
    }
}

impl PubKeyCache {
    pub fn new(max_entries: usize, ttl: Duration) -> Self {
        PubKeyCache {
            state: RwLock::default(),
            max_entries: max_entries.max(16),
            ttl,
        }
    }

    pub(crate) fn set_listening(&self, listening: bool) {
        let mut state = self.state.write();
        state.generation = state.generation.wrapping_add(1);
        state.suspended = !listening;
        state.entries.clear();
    }

    pub(crate) fn lookup(&self, chain_tag: &str, device_id: &str) -> (Option<VerifyingKey>, u64) {
        let now = Instant::now();
        let state = self.state.read();
        let key = state
            .entries
            .get(&(chain_tag.to_owned(), device_id.to_owned()))
            .filter(|entry| entry.expires_at > now)
            .map(|entry| entry.key);
        (key, state.generation)
    }

    pub(crate) fn insert_if_current(
        &self,
        chain_tag: &str,
        device_id: &str,
        key: VerifyingKey,
        generation: u64,
    ) {
        let now = Instant::now();
        let mut state = self.state.write();
        if state.suspended || state.generation != generation {
            return;
        }
        let guard = &mut state.entries;
        if guard.len() >= self.max_entries {
            guard.retain(|_, v| v.expires_at > now);
            if guard.len() >= self.max_entries {
                guard.clear();
            }
        }
        guard.insert(
            (chain_tag.to_owned(), device_id.to_owned()),
            CachedKey {
                key,
                expires_at: now + self.ttl,
            },
        );
    }

    pub fn evict(&self, chain_tag: &str, device_id: &str) {
        let mut state = self.state.write();
        state.generation = state.generation.wrapping_add(1);
        state
            .entries
            .remove(&(chain_tag.to_owned(), device_id.to_owned()));
    }

    pub fn evict_chain(&self, chain_tag: &str) {
        let mut state = self.state.write();
        state.generation = state.generation.wrapping_add(1);
        state.entries.retain(|(c, _), _| c != chain_tag);
    }

    pub fn len(&self) -> usize {
        self.state.read().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.state.read().entries.is_empty()
    }
}
