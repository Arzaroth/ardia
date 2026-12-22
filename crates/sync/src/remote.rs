use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use state::sync_engine::scope::TransportError;

use super::vault::access::{Access, Left};
use super::{drive, s3};

pub(super) static HTTP: LazyLock<Option<(tokio::runtime::Runtime, reqwest::Client)>> =
    LazyLock::new(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let client = reqwest::Client::builder()
            .redirect_policy(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .ok()?;
        Some((runtime, client))
    });

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub(super) modified: SystemTime,
}

impl Entry {
    pub fn age(&self) -> i64 {
        SystemTime::now()
            .duration_since(self.modified)
            .map_or(0, |age| age.as_millis().min(i64::MAX as u128) as i64)
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum RemoteError {
    #[error(transparent)]
    Left(#[from] Left),
    #[error(transparent)]
    Drive(#[from] drive::Problem),
    #[error(transparent)]
    S3(#[from] s3::Problem),
}

impl RemoteError {
    pub fn marker_not_visible(&self) -> bool {
        matches!(self, RemoteError::Drive(drive::Problem::MarkerNotVisible))
    }
}

impl From<RemoteError> for std::io::Error {
    fn from(value: RemoteError) -> Self {
        match value {
            RemoteError::Left(left) => left.into(),
            RemoteError::Drive(problem) => problem.into(),
            RemoteError::S3(problem) => problem.into(),
        }
    }
}

impl From<RemoteError> for TransportError {
    fn from(value: RemoteError) -> Self {
        match value {
            RemoteError::Left(_) => Self::Cancelled,
            RemoteError::Drive(problem) => problem.into(),
            RemoteError::S3(problem) => problem.into(),
        }
    }
}

pub(super) trait RemoteStore: Send + Sync {
    fn sealed_limit(&self) -> usize;
    fn chains(&self) -> Result<HashSet<String>, RemoteError>;
    fn state(&self, chain: &str) -> Result<bool, RemoteError>;
    fn create_chain(&self, chain: &str) -> Result<(), RemoteError>;
    fn delete_chain(&self, chain: &str) -> Result<(), RemoteError>;
    fn scope(&self, chain: &str, scope: &str) -> Result<BTreeMap<String, Vec<Entry>>, RemoteError>;
    fn candidates(&self, chain: &str, scope: &str, id: &str) -> Result<Vec<Entry>, RemoteError>;
    fn write(
        &self,
        chain: &str,
        scope: &str,
        id: &str,
        data: &[u8],
        access: &Access,
    ) -> Result<(), RemoteError>;
    fn download(&self, row: &Entry) -> Result<Option<Vec<u8>>, RemoteError>;
    fn delete(&self, row: &Entry) -> Result<(), RemoteError>;

    fn begin_read(&self) {}

    fn prioritize(
        &self,
        _scope: &str,
        by_name: BTreeMap<String, Vec<Entry>>,
    ) -> Vec<(String, Vec<Entry>)> {
        by_name.into_iter().collect()
    }

    fn has_read_time(&self) -> bool {
        false
    }

    fn admit_read(&self, _scope: &str, _id: &str, _size: u64) -> bool {
        true
    }

    fn finish_read(&self, _scope: &str) {}

    fn rejected(&self, _row: &Entry) -> bool {
        false
    }

    fn reject_copy(&self, _row: Entry) {}
}

pub(super) fn storage_name(location: &str) -> Option<&'static str> {
    if state::sync_api::google_drive_account(location).is_some() {
        Some("Google Drive")
    } else {
        state::sync_api::s3_location_id(location).map(|_| "S3")
    }
}

impl crate::SyncEngine {
    pub(super) fn remote_store(&self, location: &str) -> Option<Box<dyn RemoteStore>> {
        if let Some(account) = state::sync_api::google_drive_account(location) {
            return Some(Box::new(drive::Drive::new(self.drive_credentials(account))));
        }
        let id = state::sync_api::s3_location_id(location)?;
        Some(Box::new(self.s3_store(id)))
    }

    pub(super) fn forget_remote(&self, location: Option<&str>) {
        if let Some(account) = location.and_then(state::sync_api::google_drive_account) {
            self.drive_credentials(account).forget();
        }
        self.forget_s3(location);
    }
}
