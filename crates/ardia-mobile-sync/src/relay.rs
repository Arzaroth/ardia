mod http;
mod live;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ardia_sync_core::is_tag;
use ardia_sync_core::vault::{Name, classify, file_name};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use parking_lot::Mutex;
use reqwest::{Method, StatusCode};
use serde::Deserialize;

use crate::{FolderEntry, FolderError, SyncError, SyncFolder, SyncKeys};
pub use http::checked_origin;
use http::{Http, digest};
pub use live::{LiveRelay, LiveWatch};

const MAX_BLOB: u64 = 8 * 1024 * 1024;
const MAX_PAGE: u64 = 5 * 1024 * 1024;
const MAX_METADATA: u64 = 256 * 1024;
const MAX_FILES: usize = 100_000;
const MAX_INLINE_CACHE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RelayRefusal {
    #[error("This device is no longer enrolled with the sync relay.")]
    Revoked,
    #[error("An active Ardia Sync subscription is required to upload changes.")]
    PaymentRequired,
}

pub struct RelayFolder {
    chain: String,
    session: Mutex<Session>,
}

struct Session {
    http: Http,
    hello: Option<Hello>,
    cursors: BTreeMap<String, u64>,
    scopes: BTreeMap<String, ScopeFiles>,
}

#[derive(Deserialize)]
struct Hello {
    log_epoch: u64,
    key_epoch: u64,
    scopes: BTreeMap<String, Head>,
}

#[derive(Default, Deserialize)]
struct Head {
    device_highest_seq: u64,
}

#[derive(Deserialize)]
struct Page {
    log_epoch: u64,
    floor_seq: u64,
    head_seq: u64,
    snapshot_id: Option<String>,
    has_more: bool,
    ops: Vec<Op>,
}

#[derive(Deserialize)]
struct Op {
    server_seq: u64,
    file_id: String,
    size_bytes: u64,
    sha256: String,
    inline_b64: Option<String>,
}

#[derive(Deserialize)]
struct Push {
    server_seq: u64,
    file_id: String,
}

#[derive(Deserialize)]
struct Removed {
    ok: bool,
}

#[derive(Default)]
struct ScopeFiles {
    files: BTreeMap<String, File>,
    cached: usize,
    snapshot: Option<String>,
    floor: u64,
    head: u64,
}

struct File {
    size: u64,
    hash: Option<String>,
    inline: Option<Vec<u8>>,
}

fn invalid() -> FolderError {
    FolderError::Io("The sync relay returned an invalid response.".into())
}

fn directory(name: &str) -> FolderEntry {
    FolderEntry {
        name: name.into(),
        directory: true,
        size: 0,
        modified_ms: None,
        downloaded: true,
    }
}

impl RelayFolder {
    pub fn new(
        origin: &str,
        device_id: &str,
        root: &[u8],
        signing_seed: &[u8],
    ) -> Result<Self, SyncError> {
        let chain = SyncKeys::from_secret(root)?.chain_tag().to_owned();
        let http = Http::new(origin, &chain, device_id, signing_seed)?;
        Ok(Self {
            chain,
            session: Mutex::new(Session {
                http,
                hello: None,
                cursors: BTreeMap::new(),
                scopes: BTreeMap::new(),
            }),
        })
    }

    pub fn verify_enrollment(&self) -> Result<(), SyncError> {
        self.session.lock().hello()?;
        Ok(())
    }

    pub fn live(&self) -> LiveRelay {
        self.session.lock().http.live()
    }

    pub(crate) fn leave(&self) -> Result<(), FolderError> {
        let mut session = self.session.lock();
        let path = format!("devices/{}", session.http.device_id);
        let reply = session
            .http
            .request(&Method::DELETE, &path, &[], &[], MAX_METADATA)?;
        if (reply.status == StatusCode::UNAUTHORIZED && reply.error_is("unauthorized"))
            || (reply.status == StatusCode::NOT_FOUND && reply.error_is("not_found"))
        {
            return Ok(());
        }
        if !reply.decode::<Removed>()?.ok {
            return Err(invalid());
        }
        Ok(())
    }

    fn file<'a>(&self, path: &'a str) -> Result<(&'a str, String), FolderError> {
        let Some((scope, name)) = path
            .strip_prefix(&self.chain)
            .and_then(|rest| rest.strip_prefix('/'))
            .and_then(|rest| rest.split_once('/'))
        else {
            return Err(FolderError::Missing);
        };
        match classify(name) {
            Name::File(id) if is_tag(scope) => Ok((scope, id)),
            _ => Err(FolderError::Missing),
        }
    }
}

impl SyncFolder for RelayFolder {
    fn relay(&self) -> Option<&Self> {
        Some(self)
    }

    fn requires_complete_reads(&self) -> bool {
        true
    }

    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError> {
        let mut session = self.session.lock();
        if path.is_empty() {
            return match session.hello() {
                Ok(_) => Ok(vec![directory(&self.chain)]),
                Err(FolderError::Missing) => Ok(Vec::new()),
                Err(error) => Err(error),
            };
        }
        if path == self.chain {
            return Ok(session
                .hello()?
                .scopes
                .keys()
                .map(|s| directory(s))
                .collect());
        }
        match path.split_once('/') {
            Some((chain, scope)) if chain == self.chain && is_tag(scope) => session.list(scope),
            _ => Err(FolderError::Missing),
        }
    }

    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError> {
        let (scope, id) = self.file(path)?;
        self.session.lock().read(scope, &id, max_bytes)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError> {
        let (scope, id) = self.file(path)?;
        if bytes.len() as u64 > MAX_BLOB {
            return Err(FolderError::TooLarge);
        }
        self.session.lock().push(scope, &id, bytes)
    }

    fn create_directory(&self, path: &str) -> Result<(), FolderError> {
        if path == self.chain {
            self.session.lock().hello()?;
            return Ok(());
        }
        if path
            .split_once('/')
            .is_some_and(|(chain, scope)| chain == self.chain && is_tag(scope))
        {
            return Ok(());
        }
        Err(FolderError::Missing)
    }

    fn remove(&self, path: &str) -> Result<(), FolderError> {
        let (scope, id) = self.file(path)?;
        let mut session = self.session.lock();
        let body = serde_json::json!({ "file_ids": [id] }).to_string();
        let removed: Removed = session
            .http
            .request(
                &Method::DELETE,
                &format!("scopes/{scope}/ops"),
                body.as_bytes(),
                &[],
                MAX_METADATA,
            )?
            .decode()?;
        if !removed.ok {
            return Err(invalid());
        }
        if let Some(files) = session.scopes.get_mut(scope) {
            files.files.remove(&id);
        }
        Ok(())
    }
}

impl Session {
    fn hello(&mut self) -> Result<&mut Hello, FolderError> {
        let reply = self
            .http
            .request(&Method::GET, "hello", &[], &[], MAX_METADATA)?;
        if reply.status == StatusCode::NOT_FOUND && reply.error_is("chain_not_found") {
            self.hello = None;
            self.cursors.clear();
            self.scopes.clear();
            return Err(FolderError::Missing);
        }
        let hello: Hello = reply.decode()?;
        if hello.log_epoch == 0
            || hello.key_epoch == 0
            || hello.scopes.keys().any(|tag| !is_tag(tag))
        {
            return Err(invalid());
        }
        if self
            .hello
            .as_ref()
            .is_some_and(|prev| prev.log_epoch != hello.log_epoch)
        {
            self.cursors.clear();
            self.scopes.clear();
        }
        Ok(self.hello.insert(hello))
    }

    fn current(&mut self) -> Result<&mut Hello, FolderError> {
        if self.hello.is_none() {
            self.hello()?;
        }
        self.hello.as_mut().ok_or_else(invalid)
    }

    fn list(&mut self, scope: &str) -> Result<Vec<FolderEntry>, FolderError> {
        let started = Instant::now();
        let path = format!("scopes/{scope}/ops");
        let mut epoch = self.current()?.log_epoch;
        for files in self.scopes.values_mut() {
            files.forget_bytes();
        }
        let mut files = self.scopes.remove(scope).unwrap_or_default();
        let mut since = files.head;
        let mut resuming = since > 0;
        let mut restarted = false;
        loop {
            if started.elapsed() >= Duration::from_secs(45) {
                return Err(FolderError::TimedOut);
            }
            let query = format!("{path}?since={since}&epoch={epoch}&limit=200");
            let reply = self
                .http
                .request(&Method::GET, &query, &[], &[], MAX_PAGE)?;
            if !restarted
                && reply.status == StatusCode::CONFLICT
                && (reply.error_is("epoch_changed") || reply.error_is("catch_up_required"))
            {
                epoch = self.hello()?.log_epoch;
                since = 0;
                files = ScopeFiles::default();
                resuming = false;
                restarted = true;
                continue;
            }
            let page: Page = reply.decode()?;
            if resuming {
                resuming = false;
                if page.head_seq < since
                    || page.floor_seq != files.floor
                    || page.snapshot_id != files.snapshot
                {
                    since = 0;
                    files = ScopeFiles::default();
                    continue;
                }
            }
            if page.log_epoch != epoch
                || i64::try_from(page.head_seq).is_err()
                || page.head_seq < since
                || page.floor_seq > page.head_seq
                || page.ops.len() > 200
                || (page.has_more && page.ops.is_empty())
                || (page.floor_seq > 0 && page.snapshot_id.is_none())
            {
                return Err(invalid());
            }
            if since == 0 {
                files.floor = page.floor_seq;
                files.snapshot.clone_from(&page.snapshot_id);
                if let Some(id) = page.snapshot_id {
                    files.insert(
                        id,
                        File {
                            size: MAX_BLOB,
                            hash: None,
                            inline: None,
                        },
                    )?;
                }
            } else if page.floor_seq > since
                || page
                    .snapshot_id
                    .as_ref()
                    .is_some_and(|id| files.snapshot.as_ref() != Some(id))
            {
                return Err(invalid());
            }
            for op in page.ops {
                if op.server_seq <= since
                    || op.server_seq <= page.floor_seq
                    || op.server_seq > page.head_seq
                {
                    return Err(invalid());
                }
                since = op.server_seq;
                files.add(op)?;
            }
            if !page.has_more {
                self.cursors.insert(scope.to_owned(), page.head_seq);
                files.head = page.head_seq;
                let entries = files
                    .files
                    .iter()
                    .map(|(id, file)| FolderEntry {
                        name: file_name(id),
                        directory: false,
                        size: file.size,
                        modified_ms: None,
                        downloaded: true,
                    })
                    .collect();
                self.scopes.insert(scope.to_owned(), files);
                return Ok(entries);
            }
        }
    }

    fn read(&mut self, scope: &str, id: &str, limit: u64) -> Result<Vec<u8>, FolderError> {
        let read = self.read_listed(scope, id, limit);
        if matches!(&read, Err(error) if *error != FolderError::TooLarge) {
            self.scopes.remove(scope);
        }
        read
    }

    fn read_listed(&mut self, scope: &str, id: &str, limit: u64) -> Result<Vec<u8>, FolderError> {
        let file = self.scopes.get(scope).and_then(|s| s.files.get(id));
        if let Some(file) = file {
            if file.hash.is_some() && file.size > limit {
                return Err(FolderError::TooLarge);
            }
            if let Some(bytes) = &file.inline {
                return Ok(bytes.clone());
            }
        }
        let path = format!("scopes/{scope}/blobs/{id}");
        let bytes = self
            .http
            .request(&Method::GET, &path, &[], &[], limit)?
            .bytes()?;
        if let Some(file) = file {
            file.verify(&bytes)?;
        }
        Ok(bytes)
    }

    fn push(&mut self, scope: &str, id: &str, body: &[u8]) -> Result<(), FolderError> {
        let hello = self.current()?;
        let previous = hello.scopes.get(scope).map_or(0, |h| h.device_highest_seq);
        let key_epoch = hello.key_epoch;
        let seq = previous.checked_add(1).ok_or_else(invalid)?;
        let cursor = self.cursors.get(scope).copied().unwrap_or(0);
        let headers = [
            ("x-ardia-file-id", id.to_owned()),
            ("x-ardia-client-seq", seq.to_string()),
            ("x-ardia-key-epoch", key_epoch.to_string()),
            ("x-ardia-cursor-seq", cursor.to_string()),
        ];
        let path = format!("scopes/{scope}/ops");
        let reply = self
            .http
            .request(&Method::POST, &path, body, &headers, MAX_METADATA)?;
        if reply.status == StatusCode::CONFLICT && !reply.error_is("catch_up_required") {
            self.hello = None;
            self.cursors.remove(scope);
        }
        let pushed: Push = reply.decode()?;
        if pushed.file_id != id || pushed.server_seq == 0 {
            return Err(invalid());
        }
        self.current()?
            .scopes
            .entry(scope.to_owned())
            .or_default()
            .device_highest_seq = seq;
        Ok(())
    }
}

impl ScopeFiles {
    fn forget_bytes(&mut self) {
        self.cached = 0;
        for file in self.files.values_mut() {
            file.inline = None;
        }
    }

    fn insert(&mut self, id: String, file: File) -> Result<(), FolderError> {
        if self.files.len() >= MAX_FILES {
            return Err(FolderError::TooLarge);
        }
        if !is_tag(&id) || self.files.insert(id, file).is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    fn add(&mut self, op: Op) -> Result<(), FolderError> {
        if op.size_bytes > MAX_BLOB {
            return Err(FolderError::TooLarge);
        }
        if op.sha256.len() != 64 || !op.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let mut file = File {
            size: op.size_bytes,
            hash: Some(op.sha256),
            inline: None,
        };
        if let Some(encoded) = op.inline_b64 {
            let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
            file.verify(&bytes)?;
            if self.cached + bytes.len() <= MAX_INLINE_CACHE {
                self.cached += bytes.len();
                file.inline = Some(bytes);
            }
        }
        self.insert(op.file_id, file)
    }
}

impl File {
    fn verify(&self, bytes: &[u8]) -> Result<(), FolderError> {
        if self
            .hash
            .as_ref()
            .is_some_and(|hash| self.size != bytes.len() as u64 || digest(bytes) != *hash)
        {
            return Err(invalid());
        }
        Ok(())
    }
}
