use std::sync::atomic::Ordering;

use crate::{Delta, Store, StoreEvent, StoreResult, check_id, history, rows, settings};

const DELETED_SPACE_PREFIX: &str = "space.deleted.";

impl Store {
    pub fn clear_deleted_space(
        &self,
        space: &str,
        record: &str,
        fallback: Option<&str>,
        now: i64,
    ) -> StoreResult<()> {
        check_id(space)?;
        let receipt = format!("{DELETED_SPACE_PREFIX}{space}");
        let revision = {
            let mut data = self.tabs.write();
            let mut next = data.clone();
            let mut delta = Delta::default();
            next.close_space(space, fallback, now, &mut delta);
            let (space, record) = (space.to_owned(), record.to_owned());
            let cleared = self.db.write(move |tx| {
                if settings::read_meta(tx, &receipt)?.as_ref() == Some(&record) {
                    return Ok(false);
                }
                for tab in &delta.put {
                    rows::put_tab(tx, tab)?;
                }
                history::delete_space(tx, &space)?;
                settings::write_meta(tx, &receipt, &record)?;
                Ok(true)
            })?;
            if !cleared {
                return Ok(());
            }
            *data = next;
            self.revision
                .fetch_add(1, Ordering::AcqRel)
                .saturating_add(1)
        };
        self.emit(StoreEvent::TabsChanged {
            revision,
            change: None,
        });
        self.emit(StoreEvent::HistoryChanged {
            change: history::HistoryChange::Reset,
        });
        Ok(())
    }
}
