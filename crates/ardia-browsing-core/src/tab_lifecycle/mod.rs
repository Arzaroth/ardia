pub mod position;
pub mod selection;

mod ops;

use crate::archive::AutoArchiveInterval;
pub use position::{POSITION_STEP, end_position, position_between};
pub use selection::{CloseSide, ReopenFallback, after_close, after_reopen};

pub const DEFAULT_UNDO_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecyclePolicy {
    pub close_side: CloseSide,
    pub reopen_fallback: ReopenFallback,
    pub undo_limit: usize,
}

impl LifecyclePolicy {
    #[must_use]
    pub const fn desktop() -> Self {
        Self {
            close_side: CloseSide::Above,
            reopen_fallback: ReopenFallback::First,
            undo_limit: DEFAULT_UNDO_LIMIT,
        }
    }

    #[must_use]
    pub const fn mobile() -> Self {
        Self {
            close_side: CloseSide::Below,
            reopen_fallback: ReopenFallback::Last,
            undo_limit: DEFAULT_UNDO_LIMIT,
        }
    }
}

impl Default for LifecyclePolicy {
    fn default() -> Self {
        Self::mobile()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabScope {
    Regular,
    Private,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabEntry {
    pub id: String,
    pub position: f64,
    pub last_active_ms: i64,
    pub space_id: Option<String>,
    pub scope: TabScope,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceFilter {
    pub current: Option<String>,
    pub default_id: Option<String>,
    pub known: Vec<String>,
}

impl SpaceFilter {
    #[must_use]
    pub fn is_split(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| self.known.contains(current))
    }

    #[must_use]
    pub fn space_of<'a>(&'a self, space_id: Option<&'a String>) -> Option<&'a String> {
        match space_id {
            Some(id) if self.known.contains(id) => Some(id),
            _ => self.default_id.as_ref(),
        }
    }

    #[must_use]
    pub fn belongs(&self, space_id: Option<&String>) -> bool {
        !self.is_split() || self.space_of(space_id) == self.current.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UndoEntry {
    pub id: String,
    pub position: f64,
    pub last_active_ms: i64,
    pub space_id: Option<String>,
    pub was_selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReopenedTab {
    pub id: String,
    pub position: f64,
    pub last_active_ms: i64,
    pub space_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTab {
    pub id: String,
    pub scope: TabScope,
    pub after: Option<String>,
    pub space_id: Option<String>,
    pub selecting: bool,
    pub now: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TabCommand {
    Open(OpenTab),
    Select {
        id: Option<String>,
        now: i64,
    },
    Close {
        ids: Vec<String>,
        scope: TabScope,
        undoable: bool,
        now: i64,
    },
    ReopenLast {
        now: i64,
    },
    ReopenById {
        id: String,
        now: i64,
    },
    RestoreArchived {
        id: String,
        space_id: Option<String>,
        now: i64,
    },
    MoveBefore {
        id: String,
        before: Option<String>,
    },
    MoveToSpace {
        ids: Vec<String>,
        space_id: Option<String>,
    },
    SetSpaceFilter {
        filter: SpaceFilter,
    },
    AutoArchive {
        interval: AutoArchiveInterval,
        now: i64,
    },
    ForgetAll,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabTransition {
    pub opened: Option<TabEntry>,
    pub selected_id: Option<String>,
    pub touched: Vec<(String, i64)>,
    pub archived: Vec<(String, i64)>,
    pub ended_pages: Vec<String>,
    pub reopened: Vec<ReopenedTab>,
    pub repositioned: Vec<(String, f64)>,
    pub reassigned_space: Vec<(String, Option<String>)>,
    pub removed_open: Vec<String>,
    pub clear_archived: bool,
    pub changed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabLifecycle {
    pub open: Vec<TabEntry>,
    pub privates: Vec<TabEntry>,
    pub selected_id: Option<String>,
    pub undo: Vec<Vec<UndoEntry>>,
    pub space_filter: SpaceFilter,
    pub policy: LifecyclePolicy,
}

impl TabLifecycle {
    #[must_use]
    pub fn new(policy: LifecyclePolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    pub fn space_tabs(&self) -> impl Iterator<Item = &TabEntry> {
        self.open
            .iter()
            .filter(|tab| self.space_filter.belongs(tab.space_id.as_ref()))
    }

    #[must_use]
    pub fn is_private(&self, id: &str) -> bool {
        self.privates.iter().any(|tab| tab.id == id)
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&TabEntry> {
        self.open
            .iter()
            .chain(self.privates.iter())
            .find(|tab| tab.id == id)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn assert_invariants(lc: &TabLifecycle) {
        let mut seen = HashSet::new();
        for list in [&lc.open, &lc.privates] {
            for pair in list.windows(2) {
                assert!(pair[0].position <= pair[1].position);
            }
            for tab in list {
                assert!(seen.insert(tab.id.as_str()));
            }
        }
        if let Some(selected) = lc.selected_id.as_deref() {
            assert!(
                lc.open.iter().any(|tab| tab.id == selected)
                    || lc.privates.iter().any(|tab| tab.id == selected)
            );
        }
        assert!(lc.undo.len() <= lc.policy.undo_limit);
        for group in &lc.undo {
            assert_ne!(group.as_slice(), []);
        }
    }

    #[test]
    fn desktop_and_mobile_policies_diverge_only_where_configured() {
        for (policy, expected_close, expected_reopen) in [
            (LifecyclePolicy::desktop(), "a", "b"),
            (LifecyclePolicy::mobile(), "c", "c"),
        ] {
            let mut lc = TabLifecycle::new(policy);
            for (i, id) in [(0i64, "a"), (1, "b"), (2, "c")] {
                lc.apply(TabCommand::Open(OpenTab {
                    id: id.into(),
                    scope: TabScope::Regular,
                    after: None,
                    space_id: None,
                    selecting: true,
                    now: i * 10,
                }));
            }
            lc.apply(TabCommand::Select {
                id: Some("b".into()),
                now: 50,
            });
            let closed = lc.apply(TabCommand::Close {
                ids: vec!["b".into()],
                scope: TabScope::Regular,
                undoable: true,
                now: 60,
            });
            assert_eq!(closed.selected_id.as_deref(), Some(expected_close));
            assert_eq!(closed.ended_pages, vec!["b"]);
            assert_invariants(&lc);

            lc.apply(TabCommand::Close {
                ids: vec!["b".into(), "c".into()],
                scope: TabScope::Regular,
                undoable: true,
                now: 70,
            });
            lc.undo.push(vec![
                UndoEntry {
                    id: "b".into(),
                    position: 1024.0,
                    last_active_ms: 10,
                    space_id: None,
                    was_selected: false,
                },
                UndoEntry {
                    id: "c".into(),
                    position: 2048.0,
                    last_active_ms: 20,
                    space_id: None,
                    was_selected: false,
                },
            ]);
            let reopened = lc.apply(TabCommand::ReopenLast { now: 80 });
            assert_eq!(reopened.selected_id.as_deref(), Some(expected_reopen));
            assert_invariants(&lc);
        }
    }

    #[test]
    fn exhaustive_short_command_sequences_preserve_all_invariants() {
        let ids = ["t0", "t1", "t2"];
        for policy in [LifecyclePolicy::desktop(), LifecyclePolicy::mobile()] {
            for op0 in 0..5u8 {
                for op1 in 0..7u8 {
                    for op2 in 0..7u8 {
                        let mut lc = TabLifecycle::new(policy);
                        let mut clock = 100i64;
                        for (step, op) in [op0, op1, op2].into_iter().enumerate() {
                            clock += 10;
                            let id = ids[step % ids.len()].to_owned();
                            let cmd = match op {
                                0 => TabCommand::Open(OpenTab {
                                    id,
                                    scope: TabScope::Regular,
                                    after: lc.selected_id.clone(),
                                    space_id: None,
                                    selecting: true,
                                    now: clock,
                                }),
                                1 => TabCommand::Open(OpenTab {
                                    id,
                                    scope: TabScope::Private,
                                    after: None,
                                    space_id: None,
                                    selecting: true,
                                    now: clock,
                                }),
                                2 => TabCommand::Close {
                                    ids: vec![ids[0].to_owned()],
                                    scope: TabScope::Regular,
                                    undoable: true,
                                    now: clock,
                                },
                                3 => TabCommand::Close {
                                    ids: vec![ids[0].to_owned()],
                                    scope: TabScope::Private,
                                    undoable: false,
                                    now: clock,
                                },
                                4 => TabCommand::ReopenLast { now: clock },
                                5 => TabCommand::MoveBefore {
                                    id: ids[0].to_owned(),
                                    before: Some(ids[1].to_owned()),
                                },
                                _ => TabCommand::ForgetAll,
                            };
                            lc.apply(cmd);
                            assert_invariants(&lc);
                        }
                    }
                }
            }
        }
    }
}
