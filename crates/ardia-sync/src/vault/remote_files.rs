use super::*;

enum RemoteRead {
    Opened(String),
    Deferred,
    Damaged,
}

impl Vault {
    pub(super) fn read_remote_with<F>(
        &self,
        remote: &dyn RemoteStore,
        scope: &str,
        is_known: &F,
    ) -> Result<Listing, TransportError>
    where
        F: Fn(&str) -> bool,
    {
        let chain = self.keys.chain_tag();
        if !remote.state(chain)? {
            return Err(TransportError::ChainMissing);
        }
        let scope = self.keys.scope_tag(scope);
        let mut listing = Listing::default();
        let scope_key = format!("{chain}.{scope}");
        remote.begin_read();
        for (id, candidates) in remote.prioritize(&scope_key, remote.scope(chain, &scope)?) {
            listing.present.push(id.clone());
            if is_known(&id) {
                continue;
            }
            let age = candidates.iter().map(|row| row.age()).min().unwrap_or(0);
            let result = if candidates.iter().all(|row| remote.rejected(row)) {
                RemoteRead::Damaged
            } else {
                match self.open_remote_copies(remote, &scope_key, candidates, &scope, &id)? {
                    RemoteRead::Damaged if remote.has_read_time() => self.open_remote_copies(
                        remote,
                        &scope_key,
                        remote.candidates(chain, &scope, &id)?,
                        &scope,
                        &id,
                    )?,
                    result => result,
                }
            };
            match result {
                RemoteRead::Opened(payload) => listing.files.push((id, payload)),
                RemoteRead::Deferred => listing.pending.push(id),
                RemoteRead::Damaged => listing.damaged.push((id, age)),
            }
        }
        remote.finish_read(&scope_key);
        Ok(listing)
    }

    fn open_remote_copies(
        &self,
        remote: &dyn RemoteStore,
        scope_key: &str,
        candidates: Vec<Entry>,
        scope: &str,
        id: &str,
    ) -> Result<RemoteRead, TransportError> {
        for row in candidates {
            if remote.rejected(&row) {
                continue;
            }
            if !remote.admit_read(scope_key, id, row.size) {
                return Ok(RemoteRead::Deferred);
            }
            if let Some(sealed) = remote.download(&row)?
                && let Ok(payload) = self.keys.open(&sealed, scope, id)
                && let Some(payload) = hide_legacy_passwords(&payload, &self.keys)
            {
                return Ok(RemoteRead::Opened(payload));
            }
            remote.reject_copy(row);
        }
        Ok(RemoteRead::Damaged)
    }

    pub(super) fn write_to_remote(
        &self,
        remote: &dyn RemoteStore,
        scope_tag: &str,
        id: &str,
        sealed: &[u8],
    ) -> Result<(), TransportError> {
        let chain = self.keys.chain_tag();
        if !remote.state(chain)? {
            return Err(TransportError::ChainMissing);
        }
        remote
            .write(chain, scope_tag, id, sealed)
            .map_err(Into::into)
    }

    pub(super) fn remove_from_remote(
        &self,
        remote: &dyn RemoteStore,
        scope: &str,
        ids: &[String],
    ) -> Result<(), TransportError> {
        let chain = self.keys.chain_tag();
        let scope = self.keys.scope_tag(scope);
        let covered: HashSet<_> = ids.iter().map(String::as_str).collect();
        for (id, copies) in remote.scope(chain, &scope)? {
            if covered.contains(id.as_str()) {
                for row in copies {
                    remote.delete(&row)?;
                }
            }
        }
        Ok(())
    }
}
