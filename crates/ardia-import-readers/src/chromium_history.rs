use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::history_visits::{Visit, with_visits};
use super::sqlite::Snapshot;
use super::{HistoryEntry, is_web_url, webkit_to_unix_ms};

pub const CANCELLED: &str = "The import was cancelled";

const CHAIN_END: i64 = 0x2000_0000;
const CORE_TRANSITION: i64 = 0xFF;
const AUTO_SUBFRAME: i64 = 3;
const MANUAL_SUBFRAME: i64 = 4;
const KEYWORD_GENERATED: i64 = 10;

fn shown(transition: i64) -> bool {
    transition & CHAIN_END != 0
        && ![AUTO_SUBFRAME, MANUAL_SUBFRAME, KEYWORD_GENERATED]
            .contains(&(transition & CORE_TRANSITION))
}

pub fn read(profile: &Path) -> Result<Vec<HistoryEntry>, String> {
    read_cancellable(profile, &AtomicBool::new(false))
}

pub fn read_cancellable(profile: &Path, cancel: &AtomicBool) -> Result<Vec<HistoryEntry>, String> {
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED.into());
    }
    let file = profile.join("History");
    let db = Snapshot::copying_cancellable(&file, cancel)?;
    if !db.table_exists("urls") {
        return Err("History has no urls table".into());
    }
    let sql = "SELECT id, url, title, last_visit_time FROM urls \
               WHERE hidden = 0 AND last_visit_time > 0 AND (url LIKE 'http://%' OR url LIKE 'https://%') \
               ORDER BY last_visit_time DESC";
    let mut pages = Vec::new();
    let mut seen = 0usize;
    let mut stopped = false;
    db.query_cancellable(sql, cancel, |row| {
        if seen.is_multiple_of(256) && cancel.load(Ordering::Acquire) {
            stopped = true;
            return false;
        }
        seen += 1;
        if let Some(url) = row.text("url").filter(|u| is_web_url(u)) {
            let entry = HistoryEntry {
                url,
                title: row.text("title").unwrap_or_default(),
                visit_times: row
                    .int("last_visit_time")
                    .and_then(webkit_to_unix_ms)
                    .into_iter()
                    .collect(),
                ..HistoryEntry::default()
            };
            pages.push((row.int("id").unwrap_or_default(), entry));
        }
        true
    })?;
    if stopped {
        return Err(CANCELLED.into());
    }
    with_visits(
        &db,
        pages,
        "visits",
        "SELECT * FROM visits",
        cancel,
        |row| Visit {
            page: row.int("url"),
            at: row.int("visit_time").and_then(webkit_to_unix_ms),
            shown: row.int("transition").is_some_and(shown),
            typed: row.int("incremented_omnibox_typed_score") == Some(1),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn chrome_history_reads_web_pages_newest_first_and_leaves_the_file_alone() {
        let profile = fixture("home/Library/Application Support/Google/Chrome/Default");
        let before = std::fs::read(profile.join("History")).unwrap();
        let entries = read(&profile).unwrap();
        assert!(!entries.is_empty());
        assert!(
            entries
                .iter()
                .all(|e| is_web_url(&e.url) && e.last_visit_ms() > 0.0)
        );
        assert!(
            entries
                .windows(2)
                .all(|w| w[0].last_visit_ms() >= w[1].last_visit_ms())
        );
        assert_eq!(std::fs::read(profile.join("History")).unwrap(), before);
        assert!(!profile.join("History-journal").exists());
    }

    #[test]
    fn cancelling_stops_history_reading() {
        let profile = fixture("home/Library/Application Support/Google/Chrome/Default");
        let cancel = AtomicBool::new(true);
        assert_eq!(read_cancellable(&profile, &cancel).unwrap_err(), CANCELLED);
    }

    #[test]
    fn a_history_file_linked_out_of_the_profile_is_never_read() {
        let outside = tempfile::tempdir().unwrap();
        let history = outside.path().join("History");
        super::super::sqlite::write_database(
            &history,
            "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_time INTEGER);\
             INSERT INTO urls VALUES (1, 'https://secret.example/', 'Secret', 1, 0, 13300000000000000);",
        );
        let profile = tempfile::tempdir().unwrap();
        if !super::super::link_file(&history, &profile.path().join("History")) {
            return;
        }
        assert!(super::super::read_regular(&profile.path().join("History"), 1 << 20).is_err());
        assert!(read(profile.path()).is_err());
        assert_eq!(read(outside.path()).unwrap().len(), 1);
    }

    #[test]
    fn cancelling_mid_history_order_by_interrupts_query_and_allows_subsequent_read() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;

        let dir = tempfile::tempdir().unwrap();
        let sql = "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_time INTEGER);\
                   WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000) \
                   INSERT INTO urls SELECT i, 'https://example.com/' || i, 'Page ' || i, 1, 0, \
                   13300000000000000 + ((i * 2654435761) % 3000) * 1000000 FROM n;";
        super::super::sqlite::write_database(&dir.path().join("History"), sql);

        let hits = Arc::new(AtomicUsize::new(0));
        let hook_hits = Arc::clone(&hits);
        let cancel = AtomicBool::new(false);
        let error = super::super::sqlite::with_progress_hook(
            move |flag| {
                if hook_hits.fetch_add(1, Ordering::Relaxed) >= 1 {
                    flag.store(true, Ordering::Release);
                }
            },
            || read_cancellable(dir.path(), &cancel),
        )
        .unwrap_err();
        assert_eq!(error, CANCELLED);
        assert!(hits.load(Ordering::Relaxed) >= 2);

        let entries = read(dir.path()).unwrap();
        assert_eq!(entries.len(), 3000);
        assert!(
            entries
                .windows(2)
                .all(|w| w[0].last_visit_ms() >= w[1].last_visit_ms())
        );
    }
    #[test]
    fn every_visit_comes_over_except_redirects_subframes_and_made_up_ones() {
        const START: i64 = 13_400_000_000_000_000;
        const LINK: i64 = 0x3000_0000;
        const TYPED: i64 = LINK | 1;
        const REDIRECTED_AWAY: i64 = 0x1000_0000;
        const REDIRECT_TARGET: i64 = 0xA000_0000 - (1 << 32);
        let visits = [
            (1, 0, LINK),
            (1, 400, TYPED),
            (1, 9_000_123, REDIRECT_TARGET),
            (1, 10_000_000, LINK | AUTO_SUBFRAME),
            (1, 11_000_000, LINK | MANUAL_SUBFRAME),
            (1, 12_000_000, LINK | KEYWORD_GENERATED),
            (2, 13_000_000, REDIRECTED_AWAY),
            (4, 14_000_000, LINK),
        ]
        .map(|(page, at, transition)| {
            let typed = i32::from(transition == TYPED);
            format!("({page}, {}, {transition}, {typed})", START + at)
        })
        .join(",");
        let dir = tempfile::tempdir().unwrap();
        super::super::sqlite::write_database(
            &dir.path().join("History"),
            &format!(
                "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_time INTEGER);\
                 CREATE TABLE visits(id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER, transition INTEGER, incremented_omnibox_typed_score INTEGER);\
                 INSERT INTO urls VALUES (1, 'https://often.example/', 'Often', 40, 0, {0}), \
                 (2, 'https://redirect.example/', '', 1, 0, {0}), \
                 (3, 'https://pruned.example/', 'Pruned', 7, 0, {1}), \
                 (4, 'https://hidden.example/', '', 1, 1, {0});\
                 INSERT INTO visits(url, visit_time, transition, incremented_omnibox_typed_score) VALUES {visits};",
                START + 12_000_000,
                START - 5_000_000,
            ),
        );
        let at = |micros: i64| webkit_to_unix_ms(START + micros).unwrap();
        let found: Vec<_> = read(dir.path())
            .unwrap()
            .into_iter()
            .map(|page| (page.url, page.visit_times, page.typed_times))
            .collect();
        assert_eq!(
            found,
            [
                (
                    "https://often.example/".to_owned(),
                    vec![at(0), at(400), at(9_000_123)],
                    vec![at(400)]
                ),
                (
                    "https://pruned.example/".to_owned(),
                    vec![at(-5_000_000)],
                    vec![]
                ),
            ]
        );
    }
}
