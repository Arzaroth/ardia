mod engine;
mod listing;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod removal_tests;
mod sign;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use state::sync_api::{S3Field, S3Form, S3Refusal};
use state::sync_engine::scope::TransportError;
use state::sync_engine::sync_core::is_tag;
use url::Url;
use zeroize::Zeroizing;

use super::keys::KeyStore;
use super::remote::{Entry, HTTP, RemoteError, RemoteStore};
use super::vault::access::Access;
use super::vault_parallel::map_parallel_until;
use listing::{Page, error_code, parse_page};
use sign::{EMPTY_PAYLOAD_SHA256, Request, Signer, canonical_query, sha256_hex, uri_encode};

pub(super) const SEALED_LIMIT: usize = 64 * 1024 * 1024;
const LISTING_LIMIT: usize = 4 * 1024 * 1024;
const CYCLE_LIMIT: Duration = Duration::from_secs(24);
const READ_RESERVE: Duration = Duration::from_secs(13);
const DELETE_WORKERS: usize = 16;
const ROOT: &str = "ardia-sync-v1/";
const MARKER: &str = "chain";
const MAX_PAGES: usize = 10_000;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(super) enum Problem {
    #[error("Your S3 storage is unavailable. Check your connection and try again.")]
    Unavailable,
    #[error("Your S3 storage refused these keys. Check the access key and secret.")]
    Access,
    #[error(
        "Ardia can’t read the keys for your S3 storage. Unlock your system keyring, or turn sync off and set up S3 storage again."
    )]
    NoKeys,
    #[error("That S3 bucket doesn’t exist.")]
    NoBucket,
    #[error("Your S3 storage expects a different region.")]
    WrongRegion,
    #[error("Your S3 storage is limiting sync requests.")]
    Limited,
    #[error("Your S3 storage returned an incomplete sync response.")]
    Invalid,
    #[error("This sync file is too large for S3 sync.")]
    TooLarge,
}

impl From<Problem> for S3Refusal {
    fn from(value: Problem) -> Self {
        let fields: &[S3Field] = match value {
            Problem::Access => &[S3Field::AccessKeyId, S3Field::SecretAccessKey],
            Problem::NoBucket => &[S3Field::Bucket],
            Problem::WrongRegion => &[S3Field::Region],
            Problem::Unavailable
            | Problem::NoKeys
            | Problem::Limited
            | Problem::Invalid
            | Problem::TooLarge => &[],
        };
        Self::new(value.to_string(), fields)
    }
}

impl From<Problem> for std::io::Error {
    fn from(value: Problem) -> Self {
        Self::other(value)
    }
}

impl From<Problem> for TransportError {
    fn from(value: Problem) -> Self {
        Self::Unreadable(value.to_string())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct S3Settings {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key_id: String,
}

impl S3Settings {
    pub fn from_form(form: &S3Form) -> Result<Self, S3Refusal> {
        let bad_endpoint = || {
            S3Refusal::new(
                "Enter the storage endpoint as a full https:// address.",
                &[S3Field::Endpoint],
            )
        };
        let endpoint = Url::parse(form.endpoint.trim()).map_err(|_| bad_endpoint())?;
        let loopback = matches!(endpoint.host(), Some(url::Host::Domain("localhost")))
            || matches!(endpoint.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(endpoint.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback());
        let secure = endpoint.scheme() == "https" || (endpoint.scheme() == "http" && loopback);
        if !secure
            || endpoint.host().is_none()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
        {
            return Err(bad_endpoint());
        }
        let region = form.region.trim();
        if region.is_empty()
            || !region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(S3Refusal::new(
                "Enter the bucket’s region, or auto for Cloudflare R2.",
                &[S3Field::Region],
            ));
        }
        let bucket = form.bucket.trim();
        let bucket_ok = (3..=63).contains(&bucket.len())
            && bucket
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
            && !bucket.starts_with(['-', '.'])
            && !bucket.ends_with(['-', '.']);
        if !bucket_ok {
            return Err(S3Refusal::new(
                "Enter a bucket name: 3 to 63 lowercase letters, digits, dots or dashes.",
                &[S3Field::Bucket],
            ));
        }
        let prefix = form.prefix.trim().trim_matches('/');
        if prefix.len() > 256
            || !prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
            || prefix.split('/').any(|part| part == "." || part == "..")
            || prefix.contains("//")
        {
            return Err(S3Refusal::new(
                "A folder in the bucket can use letters, digits, dashes, dots and slashes.",
                &[S3Field::Prefix],
            ));
        }
        let access_key_id = form.access_key_id.trim();
        if access_key_id.is_empty() || access_key_id.chars().any(char::is_whitespace) {
            return Err(S3Refusal::new(
                "Enter the access key ID.",
                &[S3Field::AccessKeyId],
            ));
        }
        if form.secret_access_key.0.trim().is_empty() {
            return Err(S3Refusal::new(
                "Enter the secret access key.",
                &[S3Field::SecretAccessKey],
            ));
        }
        Ok(S3Settings {
            endpoint: endpoint.as_str().trim_end_matches('/').to_owned(),
            region: region.to_owned(),
            bucket: bucket.to_owned(),
            prefix: if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}/")
            },
            access_key_id: access_key_id.to_owned(),
        })
    }

    fn path(data_dir: &Path, id: &str) -> Option<PathBuf> {
        is_tag(id).then(|| data_dir.join(format!("sync-s3-{id}.json")))
    }

    pub fn load(data_dir: &Path, id: &str) -> std::io::Result<Option<Self>> {
        let Some(path) = Self::path(data_dir, id) else {
            return Ok(None);
        };
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(problem) => Err(problem),
        }
    }

    pub fn same_place(&self, other: &Self) -> bool {
        (&self.endpoint, &self.bucket, &self.prefix)
            == (&other.endpoint, &other.bucket, &other.prefix)
    }

    pub fn save(&self, data_dir: &Path, id: &str) -> Result<(), String> {
        let path = Self::path(data_dir, id).ok_or("invalid S3 location")?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, bytes)
            .and_then(|_| std::fs::rename(&partial, &path))
            .map_err(|e| e.to_string())
    }

    pub fn forget(data_dir: &Path, id: &str) -> std::io::Result<()> {
        let Some(path) = Self::path(data_dir, id) else {
            return Ok(());
        };
        match std::fs::remove_file(path) {
            Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => Err(problem),
            _ => Ok(()),
        }
    }
}

pub(super) fn secret_account(id: &str) -> String {
    format!("s3-{id}")
}

pub(super) enum Saved {
    Ready(S3Settings, Zeroizing<String>),
    Unreadable,
    Gone,
}

impl Saved {
    pub fn find(data_dir: &Path, key_store: &dyn KeyStore, id: &str) -> Self {
        let settings = match S3Settings::load(data_dir, id) {
            Ok(Some(settings)) => settings,
            Ok(None) => return Saved::Gone,
            Err(problem) => {
                log::warn!("[sync] the S3 settings couldn't be read: {problem}");
                return Saved::Unreadable;
            }
        };
        let account = secret_account(id);
        if !key_store.reachable(&account) {
            return Saved::Unreadable;
        }
        match key_store.lookup(&account) {
            Err(problem) => {
                log::warn!("[sync] the S3 keys couldn't be read: {problem}");
                Saved::Unreadable
            }
            Ok(stored) => stored
                .and_then(|secret| String::from_utf8(secret.to_vec()).ok())
                .filter(|secret| !secret.is_empty())
                .map_or(Saved::Gone, |secret| {
                    Saved::Ready(settings, Zeroizing::new(secret))
                }),
        }
    }
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

pub(super) struct S3 {
    settings: S3Settings,
    secret: Option<Zeroizing<String>>,
    at: Instant,
}

impl S3 {
    pub fn new(settings: S3Settings, secret: Zeroizing<String>) -> Self {
        Self {
            settings,
            secret: Some(secret),
            at: Instant::now() + CYCLE_LIMIT,
        }
    }

    pub fn without_keys() -> Self {
        Self {
            settings: S3Settings::default(),
            secret: None,
            at: Instant::now(),
        }
    }

    pub fn has_keys(&self) -> bool {
        self.secret.is_some()
    }

    fn root(&self) -> String {
        format!("{}{ROOT}", self.settings.prefix)
    }

    fn chain_dir(&self, chain: &str) -> String {
        format!("{}{chain}/", self.root())
    }

    fn marker(&self, chain: &str) -> String {
        format!("{}{MARKER}", self.chain_dir(chain))
    }

    fn object(&self, chain: &str, scope: &str, id: &str) -> String {
        format!("{}{scope}/{id}", self.chain_dir(chain))
    }

    pub fn check(&self) -> Result<(), Problem> {
        let reply = self.send(
            Method::GET,
            None,
            vec![
                ("list-type".into(), "2".into()),
                ("max-keys".into(), "1".into()),
                ("prefix".into(), self.root()),
            ],
            Vec::new(),
            LISTING_LIMIT,
        )?;
        match reply.status {
            StatusCode::OK => parse_page(&String::from_utf8_lossy(&reply.body))
                .map(|_| ())
                .ok_or(Problem::Invalid),
            _ => Err(failure(&reply)),
        }
    }

    fn list(&self, prefix: &str, folders: bool) -> Result<Page, Problem> {
        let mut all = Page::default();
        let mut token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut query = vec![
                ("list-type".to_owned(), "2".to_owned()),
                ("prefix".to_owned(), prefix.to_owned()),
            ];
            if folders {
                query.push(("delimiter".into(), "/".into()));
            }
            if let Some(token) = &token {
                query.push(("continuation-token".into(), token.clone()));
            }
            let reply = self.send(Method::GET, None, query, Vec::new(), LISTING_LIMIT)?;
            if reply.status != StatusCode::OK {
                return Err(failure(&reply));
            }
            let page = parse_page(&String::from_utf8_lossy(&reply.body)).ok_or(Problem::Invalid)?;
            let asked_for = |key: &String| {
                key.starts_with(prefix) && !key.split('/').any(|part| matches!(part, "." | ".."))
            };
            if !page.objects.iter().map(|o| &o.key).all(asked_for)
                || !page.prefixes.iter().all(asked_for)
            {
                return Err(Problem::Invalid);
            }
            all.objects.extend(page.objects);
            all.prefixes.extend(page.prefixes);
            match page.next {
                None => return Ok(all),
                Some(next) if token.as_deref() == Some(next.as_str()) => {
                    return Err(Problem::Invalid);
                }
                next => token = next,
            }
        }
        Err(Problem::Invalid)
    }

    fn send(
        &self,
        method: Method,
        key: Option<&str>,
        query: Vec<(String, String)>,
        body: Vec<u8>,
        cap: usize,
    ) -> Result<Reply, Problem> {
        let secret = self.secret.as_ref().ok_or(Problem::NoKeys)?;
        let remaining = self
            .at
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(12));
        if remaining.is_zero() {
            return Err(Problem::Unavailable);
        }
        let mut url = Url::parse(&self.settings.endpoint).map_err(|_| Problem::Unavailable)?;
        let mut path = format!(
            "{}/{}",
            url.path().trim_end_matches('/'),
            uri_encode(&self.settings.bucket, false)
        );
        if let Some(key) = key {
            path.push('/');
            path.push_str(&uri_encode(key, true));
        }
        url.set_path(&path);
        let query_text = canonical_query(&query);
        url.set_query((!query_text.is_empty()).then_some(query_text.as_str()));
        let host = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_owned(),
            _ => return Err(Problem::Unavailable),
        };
        let payload_sha256 = if body.is_empty() {
            EMPTY_PAYLOAD_SHA256.to_owned()
        } else {
            sha256_hex(&body)
        };
        let amz_date = jiff::Timestamp::now()
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string();
        let headers = vec![
            ("host".to_owned(), host),
            ("x-amz-content-sha256".to_owned(), payload_sha256.clone()),
            ("x-amz-date".to_owned(), amz_date.clone()),
        ];
        let authorization = Signer {
            access_key_id: &self.settings.access_key_id,
            secret_access_key: secret,
            region: &self.settings.region,
            amz_date: &amz_date,
        }
        .authorization(&Request {
            method: method.as_str(),
            canonical_uri: url.path(),
            query: &query,
            headers: &headers,
            payload_sha256: &payload_sha256,
        });
        let head = method == Method::HEAD;
        let (runtime, client) = HTTP.as_ref().ok_or(Problem::Unavailable)?;
        let mut request = client
            .request(method, url)
            .timeout(remaining)
            .header("authorization", authorization);
        for (name, value) in headers.iter().filter(|(name, _)| name != "host") {
            request = request.header(name.as_str(), value.as_str());
        }
        if !body.is_empty() {
            request = request
                .header("content-type", "application/octet-stream")
                .body(body);
        }
        runtime.block_on(async move {
            let mut answer = request.send().await.map_err(|_| Problem::Unavailable)?;
            let status = answer.status();
            let cap = if status.is_success() { cap } else { 32 * 1024 };
            if !head && answer.content_length().is_some_and(|len| len > cap as u64) {
                return Err(Problem::Invalid);
            }
            let mut body = Vec::new();
            while let Some(chunk) = answer.chunk().await.map_err(|_| Problem::Unavailable)? {
                if body.len() + chunk.len() > cap {
                    return Err(Problem::Invalid);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(Reply { status, body })
        })
    }

    fn head(&self, key: &str) -> Result<bool, Problem> {
        let reply = self.send(Method::HEAD, Some(key), Vec::new(), Vec::new(), 0)?;
        match reply.status {
            StatusCode::OK => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            _ => Err(failure(&reply)),
        }
    }

    fn put(&self, key: &str, data: &[u8]) -> Result<(), Problem> {
        if data.len() > SEALED_LIMIT {
            return Err(Problem::TooLarge);
        }
        let reply = self.send(Method::PUT, Some(key), Vec::new(), data.to_vec(), 32 * 1024)?;
        match reply.status {
            StatusCode::OK => Ok(()),
            _ => Err(failure(&reply)),
        }
    }

    fn remove(&self, key: &str) -> Result<(), Problem> {
        let reply = self.send(Method::DELETE, Some(key), Vec::new(), Vec::new(), 32 * 1024)?;
        match reply.status {
            StatusCode::OK | StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => Ok(()),
            _ => Err(failure(&reply)),
        }
    }

    fn entries(&self, prefix: &str) -> Result<BTreeMap<String, Vec<Entry>>, Problem> {
        let mut found: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        for object in self.list(prefix, false)?.objects {
            let Some(id) = object.key.strip_prefix(prefix) else {
                continue;
            };
            if !is_tag(id) {
                continue;
            }
            found.entry(id.to_owned()).or_default().push(Entry {
                id: object.key.clone(),
                name: id.to_owned(),
                size: object.size,
                modified: object.modified,
            });
        }
        Ok(found)
    }
}

fn failure(reply: &Reply) -> Problem {
    let code = error_code(&String::from_utf8_lossy(&reply.body));
    match (reply.status, code.as_deref()) {
        (_, Some("NoSuchBucket")) => Problem::NoBucket,
        (
            _,
            Some(
                "AuthorizationHeaderMalformed"
                | "InvalidRegion"
                | "IllegalLocationConstraintException",
            ),
        ) => Problem::WrongRegion,
        (_, Some("SlowDown"))
        | (StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE, _) => Problem::Limited,
        (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN, _) => Problem::Access,
        (status, _) if status.is_server_error() => Problem::Unavailable,
        _ => Problem::Invalid,
    }
}

impl S3 {
    fn remove_records(&self, chain: &str, marker: &str) -> Result<(), Problem> {
        let mut keys: Vec<String> = self
            .list(&self.chain_dir(chain), false)?
            .objects
            .into_iter()
            .map(|object| object.key)
            .collect();
        keys.retain(|key| key != marker);
        map_parallel_until(
            &keys,
            2,
            DELETE_WORKERS,
            |key| self.remove(key),
            |removed| removed.is_err(),
        )
        .into_iter()
        .collect()
    }
}

impl RemoteStore for S3 {
    fn sealed_limit(&self) -> usize {
        SEALED_LIMIT
    }

    fn chains(&self) -> Result<HashSet<String>, RemoteError> {
        let root = self.root();
        let mut chains = HashSet::new();
        for prefix in self.list(&root, true)?.prefixes {
            let Some(chain) = prefix
                .strip_prefix(root.as_str())
                .and_then(|rest| rest.strip_suffix('/'))
            else {
                continue;
            };
            if is_tag(chain) && self.head(&self.marker(chain))? {
                chains.insert(chain.to_owned());
            }
        }
        Ok(chains)
    }

    fn state(&self, chain: &str) -> Result<bool, RemoteError> {
        Ok(self.head(&self.marker(chain))?)
    }

    fn create_chain(&self, chain: &str) -> Result<(), RemoteError> {
        Ok(self.put(&self.marker(chain), chain.as_bytes())?)
    }

    fn delete_chain(&self, chain: &str) -> Result<(), RemoteError> {
        let marker = self.marker(chain);
        self.remove_records(chain, &marker)?;
        self.remove(&marker)?;
        Ok(self.remove_records(chain, &marker)?)
    }

    fn scope(&self, chain: &str, scope: &str) -> Result<BTreeMap<String, Vec<Entry>>, RemoteError> {
        Ok(self.entries(&format!("{}{scope}/", self.chain_dir(chain)))?)
    }

    fn candidates(&self, chain: &str, scope: &str, id: &str) -> Result<Vec<Entry>, RemoteError> {
        let key = self.object(chain, scope, id);
        Ok(self
            .scope(chain, scope)?
            .remove(id)
            .unwrap_or_default()
            .into_iter()
            .filter(|row| row.id == key)
            .collect())
    }

    fn write(
        &self,
        chain: &str,
        scope: &str,
        id: &str,
        data: &[u8],
        access: &Access,
    ) -> Result<(), RemoteError> {
        access.change(|| {
            self.put(&self.object(chain, scope, id), data)
                .map_err(Into::into)
        })
    }

    fn download(&self, row: &Entry) -> Result<Option<Vec<u8>>, RemoteError> {
        if !(1..=SEALED_LIMIT as u64).contains(&row.size) {
            return Ok(None);
        }
        let reply = self.send(
            Method::GET,
            Some(&row.id),
            Vec::new(),
            Vec::new(),
            row.size as usize,
        )?;
        match reply.status {
            StatusCode::OK => Ok((reply.body.len() as u64 == row.size).then_some(reply.body)),
            StatusCode::NOT_FOUND => Ok(None),
            _ => Err(failure(&reply).into()),
        }
    }

    fn delete(&self, row: &Entry) -> Result<(), RemoteError> {
        Ok(self.remove(&row.id)?)
    }

    fn admit_read(&self, _scope: &str, _id: &str, _size: u64) -> bool {
        self.at.saturating_duration_since(Instant::now()) > READ_RESERVE
    }
}
