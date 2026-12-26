use serde_json::json;

use super::MockBrowserEngine;
use crate::events::EngineEvent;
use crate::types::{BrowsingDataKind, DownloadEvent};

impl MockBrowserEngine {
    pub(super) fn clear_ended_downloads(
        &self,
        dir: &str,
        kinds: &[BrowsingDataKind],
        since_ms: Option<f64>,
    ) {
        if !kinds.contains(&BrowsingDataKind::Downloads) {
            return;
        }
        let handler = |name: &str| self.services.read().get(name).cloned();
        let (Some(list), Some(command)) = (
            handler("ac_downloads_list"),
            handler("ac_downloads_command"),
        ) else {
            return;
        };
        let listed = list(dir, &json!({})).unwrap_or_default();
        for row in listed["downloads"].as_array().into_iter().flatten() {
            let started = row["startTime"].as_f64().unwrap_or_default();
            let kept = row["state"] == "downloading"
                || row["offTheRecord"] == true
                || since_ms.is_some_and(|at| started < at);
            let Some(id) = row["id"].as_str().filter(|_| !kept) else {
                continue;
            };
            if command(dir, &json!({ "command": "remove", "id": id })).is_ok() {
                self.emit(EngineEvent::Download(DownloadEvent::Removed {
                    profile: Some(dir.to_owned()),
                    id: id.to_owned(),
                    off_the_record: false,
                }));
            }
        }
    }
}
