use std::time::Duration;

use ardia_state::{Action, TabId};
use ardia_ui::host::ReplaceNote;
use ardia_ui::host_data::HostTopics;
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::page_world::{PageWorld, evaluate_in_world};

pub const REPLACE_DEADLINE: Duration = Duration::from_millis(4000);

const REMEMBER_DEADLINE: Duration = Duration::from_millis(250);
const WORLD: &str = "Ardia Find";
const PAGE: &str = include_str!("find_replace/page.js");

struct WaitingSearch {
    query: String,
    steps: Vec<bool>,
}

#[derive(Default)]
pub(crate) struct FindField {
    world: Option<i64>,
    asked: bool,
    waiting: Option<WaitingSearch>,
}

fn page_call(op: &str, args: &[Value]) -> String {
    let args = args
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("({}).{op}({args})", PAGE.trim_end())
}

pub fn replace_script(query: &str, replacement: &str, all: bool) -> String {
    page_call("replace", &[json!(query), json!(replacement), json!(all)])
}

pub fn replace_outcome(answer: &Value) -> (bool, u32) {
    let value = answer.pointer("/result/value");
    let field = value
        .and_then(|v| v.get("field"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let count = value
        .and_then(|v| v.get("count"))
        .and_then(Value::as_u64)
        .map_or(0, |c| u32::try_from(c).unwrap_or(u32::MAX));
    (field, count)
}

impl AppCoordinator {
    fn remember_field(
        &self,
        tab: &TabId,
        fresh: bool,
        deadline: Duration,
    ) -> LocalBoxFuture<'static, Option<i64>> {
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return futures::future::ready(None).boxed_local();
        };
        let known = self.bridge.lock().runtime(tab).find_field.world;
        let world = PageWorld {
            name: WORLD,
            deadline,
        };
        let script = page_call("remember", &[json!(fresh)]);
        let me = self.weak();
        let tab = tab.clone();
        async move {
            let (_, used) =
                evaluate_in_world(engine.as_ref(), engine_tab, known, world, &script).await;
            if let Some(me) = me.upgrade()
                && me.engine_tab(&tab) == Some(engine_tab)
            {
                me.bridge.lock().runtime_mut(&tab).find_field.world = used;
            }
            used
        }
        .boxed_local()
    }

    pub(crate) fn find_after_keeping_the_field(&self, tab: TabId, query: String, forward: bool) {
        let replacing = self.store.read(|state| {
            state
                .tab(tab.as_str())
                .is_some_and(|listed| listed.live.find.replace)
        });
        let fresh = {
            let mut bridge = self.bridge.lock();
            let field = &mut bridge.runtime_mut(&tab).find_field;
            let fresh = !std::mem::replace(&mut field.asked, true);
            match &mut field.waiting {
                Some(waiting) if waiting.query == query => {
                    waiting.steps.push(forward);
                    return;
                }
                Some(waiting) => {
                    waiting.query = query;
                    waiting.steps = vec![forward];
                    return;
                }
                None if fresh || replacing => {
                    field.waiting = Some(WaitingSearch {
                        query: query.clone(),
                        steps: vec![forward],
                    });
                }
                None => {}
            }
            fresh
        };
        if !fresh && !replacing {
            self.with_engine_tab(&tab, "find", |engine, id| engine.find(id, &query, forward));
            return;
        }
        let remembered = self.remember_field(&tab, fresh, REMEMBER_DEADLINE);
        let me = self.weak();
        self.spawn(async move {
            let _ = remembered.await;
            if let Some(me) = me.upgrade() {
                me.run_waiting_search(&tab);
            }
        });
    }

    fn run_waiting_search(&self, tab: &TabId) {
        let Some(find) = self.store.read(|state| {
            state
                .tab(tab.as_str())
                .map(|listed| listed.live.find.clone())
        }) else {
            return;
        };
        let waiting = self
            .bridge
            .lock()
            .runtime_mut(tab)
            .find_field
            .waiting
            .take();
        let Some(search) = waiting.filter(|search| find.open && find.query == search.query) else {
            return;
        };
        for forward in search.steps {
            self.with_engine_tab(tab, "find", |engine, id| {
                engine.find(id, &search.query, forward)
            });
        }
    }

    pub(crate) fn forget_find_field(&self, tab: &TabId) {
        self.bridge.lock().runtime_mut(tab).find_field.asked = false;
    }

    pub(crate) fn note_find_closed(&self, action: &Action) {
        if let Action::SetFind { tab, find } = action
            && !find.open
        {
            self.forget_find_field(tab);
        }
    }

    pub fn replace_in_tab(&self, tab: TabId, query: String, replacement: String, all: bool) {
        if query.is_empty() {
            return;
        }
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(&tab)) else {
            return;
        };
        let world = self.remember_field(&tab, false, REPLACE_DEADLINE);
        let me = self.weak();
        self.spawn(async move {
            let reply = engine.devtools_call(
                engine_tab,
                "Runtime.evaluate",
                Some(json!({
                    "expression": replace_script(&query, &replacement, all),
                    "contextId": world.await,
                    "returnByValue": true,
                    "userGesture": true,
                })),
                REPLACE_DEADLINE,
            );
            let (field, count) = match reply.await {
                Ok(answer) if answer.get("exceptionDetails").is_none() => replace_outcome(&answer),
                Ok(_) => (false, 0),
                Err(problem) => {
                    log::debug!("replace didn't run: {problem}");
                    (false, 0)
                }
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let note = ReplaceNote::of(field, count, all, ardia_state::store::now_ms());
            me.bridge.lock().runtime_mut(&tab).replace_note = note;
            me.signal.emit(HostTopics::PAGE);
            if let (Some(engine), Some(engine_tab)) = (me.engine(), me.engine_tab(&tab))
                && let Err(problem) = engine.find(engine_tab, &query, true)
            {
                log::debug!("find after replace failed: {problem}");
            }
        });
    }

    pub fn replace_note_of(&self, tab: &TabId) -> Option<ReplaceNote> {
        self.bridge.lock().runtime(tab).replace_note.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_quotes_its_arguments() {
        let script = replace_script("a\"b", "c\nd", true);
        assert!(script.ends_with(r#").replace("a\"b", "c\nd", true)"#));
    }

    #[test]
    fn outcomes_read_the_returned_value() {
        let answer = json!({ "result": { "value": { "field": true, "count": 3 } } });
        assert_eq!(replace_outcome(&answer), (true, 3));
        assert_eq!(replace_outcome(&json!({})), (false, 0));
    }
}
