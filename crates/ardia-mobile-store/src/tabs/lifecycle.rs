use std::collections::{HashMap, HashSet};

use ardia_browsing_core::tab_lifecycle::{
    LifecyclePolicy, ReopenedTab, TabCommand, TabEntry, TabLifecycle, TabScope, TabTransition,
    UndoEntry,
};

use super::{ClosedTab, Delta, Tab, TabsData, by_position, insert_sorted};

impl TabsData {
    pub(super) fn to_lifecycle(&self) -> TabLifecycle {
        TabLifecycle {
            open: self
                .open
                .iter()
                .map(|tab| TabEntry {
                    id: tab.id.clone(),
                    position: tab.position,
                    last_active_ms: tab.last_active_ms,
                    space_id: tab.space_id.clone(),
                    scope: TabScope::Regular,
                })
                .collect(),
            privates: self
                .privates
                .iter()
                .map(|tab| TabEntry {
                    id: tab.id.clone(),
                    position: tab.position,
                    last_active_ms: tab.last_active_ms,
                    space_id: None,
                    scope: TabScope::Private,
                })
                .collect(),
            selected_id: self.selected_id.clone(),
            undo: self
                .undo
                .iter()
                .map(|group| {
                    group
                        .iter()
                        .map(|closed| UndoEntry {
                            id: closed.tab.id.clone(),
                            position: closed.tab.position,
                            last_active_ms: closed.tab.last_active_ms,
                            space_id: closed.tab.space_id.clone(),
                            was_selected: closed.was_selected,
                        })
                        .collect()
                })
                .collect(),
            space_filter: self.spaces.clone(),
            policy: LifecyclePolicy::mobile(),
        }
    }

    pub(super) fn run_lifecycle(
        &mut self,
        command: TabCommand,
        delta: &mut Delta,
    ) -> TabTransition {
        self.run_lifecycle_with_tab(command, None, delta)
    }

    pub(super) fn run_lifecycle_with_tab(
        &mut self,
        command: TabCommand,
        restored: Option<Tab>,
        delta: &mut Delta,
    ) -> TabTransition {
        let mut lifecycle = self.to_lifecycle();
        let transition = lifecycle.apply(command);
        self.apply_transition(&lifecycle, &transition, restored, delta);
        transition
    }

    fn apply_transition(
        &mut self,
        lifecycle: &TabLifecycle,
        transition: &TabTransition,
        restored: Option<Tab>,
        delta: &mut Delta,
    ) {
        if transition.clear_archived {
            self.apply_forget_all(transition, delta);
            return;
        }

        let mut undo_lookup = self.build_undo_lookup();
        if !transition.archived.is_empty() {
            self.apply_archived(&transition.archived, &mut undo_lookup, delta);
        }
        if !transition.ended_pages.is_empty() {
            let ended_set: HashSet<&str> =
                transition.ended_pages.iter().map(String::as_str).collect();
            self.privates
                .retain(|tab| !ended_set.contains(tab.id.as_str()));
            delta
                .ended_pages
                .extend(transition.ended_pages.iter().cloned());
        }
        if !transition.reopened.is_empty() {
            self.apply_reopened(&transition.reopened, restored, &undo_lookup, delta);
        }
        if !transition.repositioned.is_empty() {
            self.apply_repositioned(&transition.repositioned, delta);
            reorder_by_entries(&mut self.open, &lifecycle.open);
            reorder_by_entries(&mut self.privates, &lifecycle.privates);
        }
        if !transition.reassigned_space.is_empty() {
            self.apply_reassigned_space(&transition.reassigned_space, delta);
        }

        self.spaces = lifecycle.space_filter.clone();
        self.sync_undo(&lifecycle.undo, &undo_lookup);
        for (id, ts) in &transition.touched {
            self.touch(id, *ts, delta);
        }
        self.selected_id.clone_from(&transition.selected_id);
    }

    fn apply_forget_all(&mut self, transition: &TabTransition, delta: &mut Delta) {
        delta.remove.extend(transition.removed_open.iter().cloned());
        delta
            .ended_pages
            .extend(transition.ended_pages.iter().cloned());
        delta.clear_archived = true;
        self.open.clear();
        self.privates.clear();
        self.selected_id = None;
        self.undo.clear();
        if let Some(archive) = &mut self.archive {
            archive.clear();
        }
        self.archived_count = 0;
    }

    fn build_undo_lookup(&self) -> HashMap<String, Tab> {
        let mut lookup = HashMap::new();
        for group in &self.undo {
            for closed in group {
                lookup.insert(closed.tab.id.clone(), closed.tab.clone());
            }
        }
        lookup
    }

    fn apply_archived(
        &mut self,
        archived_ids: &[(String, i64)],
        undo_lookup: &mut HashMap<String, Tab>,
        delta: &mut Delta,
    ) {
        let archived_map: HashMap<&str, i64> = archived_ids
            .iter()
            .map(|(id, ts)| (id.as_str(), *ts))
            .collect();
        let closing: Vec<Tab> = self
            .open
            .iter()
            .filter(|tab| archived_map.contains_key(tab.id.as_str()))
            .cloned()
            .collect();
        for tab in &closing {
            undo_lookup.insert(tab.id.clone(), tab.clone());
        }
        self.open
            .retain(|tab| !archived_map.contains_key(tab.id.as_str()));
        let archived: Vec<Tab> = closing
            .iter()
            .map(|tab| Tab {
                archived_at_ms: archived_map.get(tab.id.as_str()).copied(),
                ..tab.clone()
            })
            .collect();
        for tab in &archived {
            delta.put(tab);
        }
        if let Some(archive) = &mut self.archive {
            let mut merged = archived.clone();
            merged.append(archive);
            merged.sort_by(|a, b| {
                b.archived_at_ms
                    .unwrap_or(0)
                    .cmp(&a.archived_at_ms.unwrap_or(0))
            });
            *archive = merged;
        }
        self.archived_count = self
            .archived_count
            .saturating_add(u64::try_from(archived.len()).unwrap_or(u64::MAX));
    }

    fn apply_reopened(
        &mut self,
        reopened: &[ReopenedTab],
        mut restored: Option<Tab>,
        undo_lookup: &HashMap<String, Tab>,
        delta: &mut Delta,
    ) {
        for item in reopened {
            let base = restored
                .take()
                .filter(|tab| tab.id == item.id)
                .or_else(|| {
                    self.archive
                        .iter()
                        .flatten()
                        .find(|tab| tab.id == item.id)
                        .cloned()
                })
                .or_else(|| undo_lookup.get(&item.id).cloned());
            let Some(current) = base else {
                continue;
            };
            let tab = Tab {
                archived_at_ms: None,
                last_active_ms: item.last_active_ms,
                position: item.position,
                is_private: false,
                ..current
            };
            self.unarchive(&tab.id);
            delta.put(&tab);
            insert_sorted(&mut self.open, tab);
        }
    }

    fn apply_reassigned_space(
        &mut self,
        reassigned_space: &[(String, Option<String>)],
        delta: &mut Delta,
    ) {
        let reassigned: HashMap<&str, &Option<String>> = reassigned_space
            .iter()
            .map(|(id, space)| (id.as_str(), space))
            .collect();
        for tab in &mut self.open {
            if let Some(space) = reassigned.get(tab.id.as_str()) {
                tab.space_id = (*space).clone();
                delta.put(tab);
            }
        }
    }

    fn sync_undo(&mut self, groups: &[Vec<UndoEntry>], undo_lookup: &HashMap<String, Tab>) {
        self.undo = groups
            .iter()
            .filter_map(|group| {
                let mapped: Vec<ClosedTab> = group
                    .iter()
                    .filter_map(|entry| {
                        undo_lookup.get(&entry.id).map(|tab| ClosedTab {
                            tab: tab.clone(),
                            was_selected: entry.was_selected,
                        })
                    })
                    .collect();
                (!mapped.is_empty()).then_some(mapped)
            })
            .collect();
    }

    pub(super) fn apply_repositioned(&mut self, repositioned: &[(String, f64)], delta: &mut Delta) {
        let mut open_moved = false;
        let mut private_moved = false;
        for (id, pos) in repositioned {
            if let Some(tab) = self.open.iter_mut().find(|tab| &tab.id == id) {
                tab.position = *pos;
                let copy = tab.clone();
                delta.put(&copy);
                open_moved = true;
            } else if let Some(tab) = self.privates.iter_mut().find(|tab| &tab.id == id) {
                tab.position = *pos;
                private_moved = true;
            }
        }
        if open_moved {
            self.open.sort_by(by_position);
        }
        if private_moved {
            self.privates.sort_by(by_position);
        }
    }
}

fn reorder_by_entries(tabs: &mut [Tab], entries: &[TabEntry]) {
    let rank: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| (entry.id.as_str(), i))
        .collect();
    tabs.sort_by_key(|tab| rank.get(tab.id.as_str()).copied().unwrap_or(usize::MAX));
}
