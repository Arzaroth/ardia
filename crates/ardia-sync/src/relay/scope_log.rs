use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Method;
use serde::Deserialize;

use super::{PushReply, Relay, RelayError, ScopeMirror, classify_error, sha256_hex};

pub struct PullResult {
    pub fetched: Vec<(String, Vec<u8>)>,
    pub present: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PulledOp {
    pub server_seq: i64,
    pub file_id: String,
    pub device_id: String,
    pub client_seq: i64,
    pub sha256: String,
    pub size_bytes: i64,
    pub key_epoch: i64,
    pub created_at_ms: i64,
    pub inline_b64: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullReply {
    pub log_epoch: i64,
    pub head_seq: i64,
    pub floor_seq: i64,
    pub snapshot_id: Option<String>,
    pub snapshot_seq: i64,
    pub cutoff_hlc: Option<String>,
    pub server_time_ms: i64,
    pub has_more: bool,
    pub ops: Vec<PulledOp>,
}

#[derive(Clone)]
pub(super) struct Upload {
    payload_sha: String,
    client_seq: i64,
    file_id: String,
    sealed: Arc<Vec<u8>>,
}

impl Relay {
    pub fn upload(
        &self,
        scope_tag: &str,
        payload: &[u8],
        seal: impl FnOnce(&str) -> Result<Vec<u8>, RelayError>,
    ) -> Result<String, RelayError> {
        let payload_sha = sha256_hex(payload);
        let unresolved = self
            .state
            .lock()
            .unresolved_uploads
            .get(scope_tag)
            .filter(|upload| upload.payload_sha == payload_sha)
            .cloned();
        let upload = match unresolved {
            Some(upload) => upload,
            None => {
                let file_id = ardia_state::sync_engine::sync_core::new_file_id()
                    .map_err(|_| RelayError::Unavailable)?;
                let sealed = Arc::new(seal(&file_id)?);
                let mut st = self.state.lock();
                let seq = st.client_seqs.entry(scope_tag.to_owned()).or_insert(0);
                *seq += 1;
                let upload = Upload {
                    payload_sha,
                    client_seq: *seq,
                    file_id,
                    sealed,
                };
                st.unresolved_uploads
                    .insert(scope_tag.to_owned(), upload.clone());
                upload
            }
        };
        let pushed = self.push_sealed(scope_tag, &upload);
        if matches!(pushed, Ok(_) | Err(RelayError::SeqReused { .. })) {
            self.state.lock().unresolved_uploads.remove(scope_tag);
        }
        if let Ok(reply) = &pushed {
            let mut st = self.state.lock();
            if let Some(prev) = st.scope_cursors.get(scope_tag).copied() {
                if reply.server_seq == prev + 1 {
                    st.scope_cursors
                        .insert(scope_tag.to_owned(), reply.server_seq);
                    if let Some(mirror) = st.scope_mirrors.get_mut(scope_tag) {
                        mirror.files.insert(reply.server_seq, reply.file_id.clone());
                        mirror.ws_pending.remove(&reply.server_seq);
                    }
                } else if reply.server_seq > prev + 1
                    && let Some(mirror) = st.scope_mirrors.get_mut(scope_tag)
                {
                    mirror.dirty = true;
                }
            }
        }
        pushed.map(|reply| reply.file_id)
    }

    fn push_sealed(&self, scope_tag: &str, upload: &Upload) -> Result<PushReply, RelayError> {
        let (key_epoch, cursor) = {
            let st = self.state.lock();
            (st.key_epoch, st.scope_cursors.get(scope_tag).copied())
        };
        let sha = sha256_hex(&upload.sealed);
        let path = format!("/v1/chains/{}/scopes/{scope_tag}/ops", self.chain_tag);
        let seq_str = upload.client_seq.to_string();
        let epoch_str = key_epoch.to_string();
        let cursor_str = cursor.map(|c| c.to_string());
        let mut extra = vec![
            ("x-ardia-file-id", upload.file_id.as_str()),
            ("x-ardia-client-seq", seq_str.as_str()),
            ("x-ardia-key-epoch", epoch_str.as_str()),
            ("x-ardia-sha256", sha.as_str()),
        ];
        if let Some(c) = cursor_str.as_deref() {
            extra.push(("x-ardia-cursor-seq", c));
        }
        let resp = self.signed_request(
            Method::POST,
            &path,
            "",
            upload.sealed.to_vec(),
            &extra,
            None,
        )?;
        if resp.status.is_success() {
            return serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid);
        }
        let err = classify_error(resp.status, &resp.body, &resp.retry_after);
        if let RelayError::SeqReused { highest_seq, .. } = &err {
            let mut st = self.state.lock();
            st.client_seqs
                .insert(scope_tag.to_owned(), *highest_seq as i64);
        }
        Err(err)
    }

    fn try_ws_fast_pull<F>(&self, scope_tag: &str, is_known: &F) -> Option<PullResult>
    where
        F: Fn(&str) -> bool,
    {
        if !self.ws_connected() {
            return None;
        }
        let mut st = self.state.lock();
        let mut cursor = *st.scope_cursors.get(scope_tag)?;
        let mirror = st.scope_mirrors.get_mut(scope_tag)?;
        if mirror.dirty
            || mirror
                .snapshot_id
                .iter()
                .chain(mirror.files.values())
                .any(|id| !is_known(id))
        {
            return None;
        }
        let mut fetched = Vec::new();
        while let Some((&seq, _)) = mirror.ws_pending.first_key_value() {
            if seq <= cursor {
                mirror.ws_pending.pop_first();
                continue;
            }
            if seq != cursor + 1 {
                mirror.dirty = true;
                return None;
            }
            let (seq, (file_id, bytes)) = mirror.ws_pending.pop_first()?;
            cursor = seq;
            mirror.files.insert(seq, file_id.clone());
            if !is_known(&file_id) {
                fetched.push((file_id, bytes));
            }
        }
        let present = mirror.present_ids();
        st.scope_cursors.insert(scope_tag.to_owned(), cursor);
        Some(PullResult { fetched, present })
    }

    pub fn pull_scope(
        &self,
        scope_tag: &str,
        known_ids: &std::collections::HashSet<String>,
    ) -> Result<PullResult, RelayError> {
        self.pull_scope_with(scope_tag, |id| known_ids.contains(id))
    }

    pub fn pull_scope_with<F>(&self, scope_tag: &str, is_known: F) -> Result<PullResult, RelayError>
    where
        F: Fn(&str) -> bool,
    {
        if let Some(fast) = self.try_ws_fast_pull(scope_tag, &is_known) {
            return Ok(fast);
        }
        let (mut since, mut epoch, mut working) = {
            let st = self.state.lock();
            let saved = st.scope_cursors.get(scope_tag).copied().unwrap_or(0);
            let working = st.scope_mirrors.get(scope_tag).cloned().unwrap_or_default();
            (saved, st.log_epoch, working)
        };
        let mut previous_cursor = since;
        let mut fetched: Vec<(String, Vec<u8>)> = Vec::new();
        let path = format!("/v1/chains/{}/scopes/{scope_tag}/ops", self.chain_tag);

        loop {
            let query = match epoch {
                Some(ep) => format!("since={since}&epoch={ep}&limit=200"),
                None => format!("since={since}&limit=200"),
            };
            let resp = self.signed_request(Method::GET, &path, &query, Vec::new(), &[], None)?;
            if !resp.status.is_success() {
                let err = classify_error(resp.status, &resp.body, &resp.retry_after);
                match err {
                    RelayError::EpochChanged { log_epoch } => {
                        let mut st = self.state.lock();
                        st.log_epoch = Some(log_epoch);
                        st.scope_cursors.remove(scope_tag);
                        st.scope_mirrors.remove(scope_tag);
                        drop(st);
                        epoch = Some(log_epoch);
                        since = 0;
                        previous_cursor = 0;
                        working = ScopeMirror::default();
                        fetched.clear();
                        continue;
                    }
                    RelayError::CatchUpRequired {
                        snapshot_id: Some(snap_id),
                        floor_seq,
                        ..
                    } => {
                        let floor = floor_seq as i64;
                        working.floor_seq = floor;
                        working.files.retain(|&seq, _| seq > floor);
                        working.snapshot_id = Some(snap_id.clone());
                        if !is_known(&snap_id) {
                            let bytes = self.get_blob(scope_tag, &snap_id)?;
                            fetched.push((snap_id, bytes));
                        }
                        since = floor;
                        continue;
                    }
                    other => return Err(other),
                }
            }
            let reply: PullReply =
                serde_json::from_slice(&resp.body).map_err(|_| RelayError::Invalid)?;
            self.state.lock().log_epoch = Some(reply.log_epoch);
            if reply.floor_seq > working.floor_seq {
                working.floor_seq = reply.floor_seq;
                working.files.retain(|&seq, _| seq > reply.floor_seq);
            }
            working.snapshot_id = reply.snapshot_id.clone();
            if let Some(snap_id) = reply.snapshot_id.as_ref()
                && !is_known(snap_id)
                && !fetched.iter().any(|(id, _)| id == snap_id)
            {
                let bytes = self.get_blob(scope_tag, snap_id)?;
                fetched.push((snap_id.clone(), bytes));
            }
            for op in &reply.ops {
                working.files.insert(op.server_seq, op.file_id.clone());
                since = since.max(op.server_seq);
                if is_known(&op.file_id) {
                    continue;
                }
                let cached = self
                    .state
                    .lock()
                    .inline_cache
                    .remove(&(scope_tag.to_owned(), op.file_id.clone()));
                let bytes = if let Some(b) = cached {
                    b
                } else if let Some(b64) = &op.inline_b64 {
                    STANDARD.decode(b64).map_err(|_| RelayError::Invalid)?
                } else {
                    self.get_blob(scope_tag, &op.file_id)?
                };
                fetched.push((op.file_id.clone(), bytes));
            }
            if !reply.has_more {
                for (_, id) in working.files.range(..=previous_cursor) {
                    if working.snapshot_id.as_ref() != Some(id) && !is_known(id) {
                        fetched.push((id.clone(), self.get_blob(scope_tag, id)?));
                    }
                }
                let final_cursor = reply.head_seq.max(since);
                let present = working.present_ids();
                let mut st = self.state.lock();
                if let Some(existing) = st.scope_mirrors.get(scope_tag) {
                    for (&seq, entry) in &existing.ws_pending {
                        if seq > final_cursor {
                            working.ws_pending.insert(seq, entry.clone());
                        }
                    }
                }
                working.ws_pending.retain(|&seq, _| seq > final_cursor);
                working.dirty = false;
                st.scope_cursors.insert(scope_tag.to_owned(), final_cursor);
                st.scope_mirrors.insert(scope_tag.to_owned(), working);
                return Ok(PullResult { fetched, present });
            }
        }
    }

    pub fn get_blob(&self, scope_tag: &str, file_id: &str) -> Result<Vec<u8>, RelayError> {
        let path = format!(
            "/v1/chains/{}/scopes/{scope_tag}/blobs/{file_id}",
            self.chain_tag
        );
        let resp = self.signed_request(Method::GET, &path, "", Vec::new(), &[], None)?;
        if resp.status.is_success() {
            Ok(resp.body)
        } else {
            Err(classify_error(resp.status, &resp.body, &resp.retry_after))
        }
    }
}
