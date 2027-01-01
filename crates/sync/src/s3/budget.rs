use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use super::{READ_RESERVE, SEALED_LIMIT};
use crate::remote::Entry;

const MIB: u64 = 1024 * 1024;
const MAX_EXTRA: Duration = Duration::from_secs(SEALED_LIMIT as u64 / MIB);

#[derive(Default)]
pub(crate) struct Progress {
    waiting: VecDeque<String>,
    last: BTreeMap<String, String>,
}

impl Progress {
    pub(super) fn prioritize(
        &self,
        scope: &str,
        entries: BTreeMap<String, Vec<Entry>>,
    ) -> Vec<(String, Vec<Entry>)> {
        let mut files: Vec<_> = entries.into_iter().collect();
        if let Some(last) = self.last.get(scope) {
            let at = files.partition_point(|(id, _)| id <= last);
            files.rotate_left(at);
        }
        files
    }
}

#[derive(Default)]
pub(super) struct Budget {
    started: bool,
    preferred: Option<String>,
    bytes: u64,
    extra: Duration,
}

impl Budget {
    pub(super) fn begin(&mut self, progress: &mut Progress) {
        if !self.started {
            self.started = true;
            self.preferred = progress.waiting.pop_front();
        }
    }

    pub(super) fn finish(&mut self, scope: &str) {
        if self.preferred.as_deref() == Some(scope) {
            self.preferred = None;
        }
    }

    pub(super) fn admit(
        &mut self,
        progress: &mut Progress,
        scope: &str,
        id: &str,
        size: u64,
        left: Duration,
    ) -> bool {
        if !(1..=SEALED_LIMIT as u64).contains(&size) {
            return true;
        }
        let preferred = self.preferred.as_deref();
        let late = left <= READ_RESERVE;
        if left.is_zero()
            || preferred.is_some_and(|next| next != scope)
            || (late && (preferred != Some(scope) || self.bytes != 0))
            || size > (SEALED_LIMIT as u64).saturating_sub(self.bytes)
        {
            if !progress.waiting.iter().any(|name| name == scope) {
                progress.waiting.push_back(scope.to_owned());
            }
            return false;
        }
        self.bytes += size;
        progress.last.insert(scope.to_owned(), id.to_owned());
        true
    }

    pub(super) fn allowance(&self, bytes: usize) -> Duration {
        Duration::from_millis((bytes as u64).saturating_mul(1000) / MIB)
            .min(MAX_EXTRA.saturating_sub(self.extra))
    }

    pub(super) fn spent(&mut self, elapsed: Duration, allowance: Duration) {
        self.extra = MAX_EXTRA.min(self.extra + elapsed.min(allowance));
    }

    pub(super) fn extra(&self) -> Duration {
        self.extra
    }
}
