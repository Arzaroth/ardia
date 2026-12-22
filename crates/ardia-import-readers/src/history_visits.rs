use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::AtomicBool;

use super::HistoryEntry;
use super::sqlite::{Row, Snapshot};

pub const PAGE_VISITS: usize = 1000;

pub(crate) struct Visit {
    pub page: Option<i64>,
    pub at: Option<f64>,
    pub shown: bool,
}

pub(crate) fn with_visits(
    db: &Snapshot,
    pages: Vec<(i64, HistoryEntry)>,
    table: &str,
    sql: &str,
    cancel: &AtomicBool,
    visit: impl Fn(&Row<'_>) -> Visit,
) -> Result<Vec<HistoryEntry>, String> {
    let slots: HashMap<i64, usize> = pages
        .iter()
        .enumerate()
        .map(|(slot, (id, _))| (*id, slot))
        .collect();
    let mut found: Vec<Option<Vec<f64>>> = vec![None; pages.len()];
    if db.table_exists(table) {
        db.query_cancellable(sql, cancel, |row| {
            let visit = visit(row);
            if let Some(&slot) = visit.page.and_then(|id| slots.get(&id)) {
                let times = found[slot].get_or_insert_default();
                if visit.shown {
                    times.extend(visit.at);
                }
            }
            true
        })?;
    }
    Ok(newest_first(pages.into_iter().zip(found).map(
        |((_, entry), times)| match times {
            Some(visit_times) => HistoryEntry {
                visit_times,
                ..entry
            },
            None => entry,
        },
    )))
}

pub(crate) fn newest_first(entries: impl IntoIterator<Item = HistoryEntry>) -> Vec<HistoryEntry> {
    let mut pages: Vec<HistoryEntry> = Vec::new();
    let mut slots = HashMap::new();
    for entry in entries {
        match slots.entry(entry.url.clone()) {
            Entry::Occupied(slot) => {
                let page: &mut HistoryEntry = &mut pages[*slot.get()];
                page.visit_times.extend(entry.visit_times);
                if page.title.is_empty() {
                    page.title = entry.title;
                }
            }
            Entry::Vacant(slot) => {
                slot.insert(pages.len());
                pages.push(entry);
            }
        }
    }
    for page in &mut pages {
        page.visit_times.sort_by(f64::total_cmp);
        page.visit_times.dedup();
        let over = page.visit_times.len().saturating_sub(PAGE_VISITS);
        page.visit_times.drain(..over);
    }
    pages.retain(|page| !page.visit_times.is_empty());
    pages.sort_by(|a, b| b.last_visit_ms().total_cmp(&a.last_visit_ms()));
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_pages_merge_and_keep_their_newest_visits() {
        let page = |url: &str, title: &str, visit_times: Vec<f64>| HistoryEntry {
            url: url.into(),
            title: title.into(),
            visit_times,
        };
        let many: Vec<f64> = (1..=PAGE_VISITS + 5).map(|at| at as f64).collect();
        let pages = newest_first([
            page("https://a.example/", "", vec![30.5, 10.0]),
            page("https://none.example/", "None", vec![]),
            page("https://many.example/", "Many", many),
            page("https://a.example/", "A", vec![30.0, 10.0]),
        ]);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].visit_times.len(), PAGE_VISITS);
        assert_eq!(pages[0].visit_times[0], 6.0);
        assert_eq!(pages[1].title, "A");
        assert_eq!(pages[1].visit_times, [10.0, 30.0, 30.5]);
    }
}
