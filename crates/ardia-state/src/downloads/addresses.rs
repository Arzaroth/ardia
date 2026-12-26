use super::{Download, DownloadList, download_profile_folder, is_engine_download_id};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ClearedRange {
    folder: String,
    since: f64,
    until: f64,
}

impl ClearedRange {
    fn covers(&self, download: &Download) -> bool {
        let everything = self.since == f64::NEG_INFINITY && self.until == f64::INFINITY;
        !download.is_private()
            && download_profile_folder(download) == self.folder
            && super::finite_start(download).map_or(everything, |start| {
                (self.since..=self.until).contains(&start)
            })
    }
}

impl Download {
    pub fn address_cleared(&self) -> bool {
        self.url.is_empty()
    }

    pub fn keep_address_cleared(&mut self, shown: Option<&Download>) {
        if shown.is_some_and(Download::address_cleared) {
            self.url.clear();
        }
    }
}

impl DownloadList {
    pub fn begin_clearing_addresses(&mut self, folder: String, since: Option<f64>) -> usize {
        let range = ClearedRange {
            folder,
            since: since.unwrap_or(f64::NEG_INFINITY),
            until: f64::INFINITY,
        };
        let mut count = 0;
        for row in &mut self.items {
            if row.address_cleared() || !range.covers(row) {
                continue;
            }
            Arc::make_mut(row).url.clear();
            count += 1;
            if is_engine_download_id(row.id.as_str()) {
                self.engine_removals
                    .insert(row.id.to_string(), row.profile.clone().unwrap_or_default());
            }
        }
        self.cleared_ranges.push(range);
        count
    }

    pub fn end_clearing_addresses(&mut self, folder: &str, since: Option<f64>, until: f64) {
        let since = since.unwrap_or(f64::NEG_INFINITY);
        let open =
            |r: &ClearedRange| r.folder == folder && r.since == since && r.until == f64::INFINITY;
        let Some(at) = self.cleared_ranges.iter().position(open) else {
            return;
        };
        let mut ended = self.cleared_ranges.remove(at);
        ended.until = until;
        self.cleared_ranges
            .retain(|r| r.folder != folder || r.since < since || r.until > until);
        self.cleared_ranges.push(ended);
    }

    pub(crate) fn clear_late_address(&mut self, download: &mut Download) {
        let ranges = &self.cleared_ranges;
        if download.address_cleared() || !ranges.iter().any(|range| range.covers(download)) {
            return;
        }
        download.url.clear();
        if is_engine_download_id(download.id.as_str()) {
            self.engine_removals.insert(
                download.id.to_string(),
                download.profile.clone().unwrap_or_default(),
            );
        }
    }
}
