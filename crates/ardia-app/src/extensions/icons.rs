use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use ardia_engine::ExtensionActionStates;
use ardia_state::TabId;
use ardia_ui::host_data::ExtensionItem;
use serde_json::Value;

use super::{AppCoordinator, flag, image_of, merge_actions, parse_list, text};

pub(super) fn rows(reply: &Value) -> &[Value] {
    reply
        .get("extensions")
        .unwrap_or(reply)
        .as_array()
        .map_or(&[], Vec::as_slice)
}

pub(super) fn ids_with_flag(reply: &Value, key: &str) -> HashSet<String> {
    rows(reply)
        .iter()
        .filter(|row| flag(row, key))
        .map(|row| text(row, "id"))
        .filter(|id| !id.is_empty())
        .collect()
}

pub(super) async fn parse(
    executor: Option<&gpui::BackgroundExecutor>,
    value: &Value,
) -> Vec<ExtensionItem> {
    if rows(value).iter().any(|row| {
        ["actionIcon", "icon"].iter().any(|key| {
            row.get(*key)
                .and_then(Value::as_str)
                .is_some_and(|uri| uri.starts_with("data:"))
        })
    }) {
        let reply = value.clone();
        if let Ok(items) =
            crate::counted::prepare_in_background(executor, "ardia-extension-list", move || {
                parse_list(&reply, false)
            })
            .await
        {
            return items;
        }
    }
    super::parse_rows(value, false, |_| None)
}

const MAX_ACTION_ICONS: usize = 128;

#[derive(Default)]
pub(crate) struct ActionIconCache {
    by_uri: HashMap<String, (u64, Arc<gpui::Image>)>,
    tick: u64,
}

impl ActionIconCache {
    pub(super) fn get(&mut self, url: &str) -> Option<Arc<gpui::Image>> {
        if !url.starts_with("data:") {
            return None;
        }
        let (seen, existing) = self.by_uri.get_mut(url)?;
        self.tick = self.tick.wrapping_add(1);
        *seen = self.tick;
        Some(Arc::clone(existing))
    }

    pub(super) fn insert_or_get(
        &mut self,
        url: &str,
        image: Arc<gpui::Image>,
    ) -> Arc<gpui::Image> {
        self.insert_or_get_capped(url, image, MAX_ACTION_ICONS)
    }

    fn insert_or_get_capped(
        &mut self,
        url: &str,
        image: Arc<gpui::Image>,
        cap: usize,
    ) -> Arc<gpui::Image> {
        if let Some(existing) = self.get(url) {
            return existing;
        }
        self.tick = self.tick.wrapping_add(1);
        if self.by_uri.len() >= cap
            && let Some(oldest) = self
                .by_uri
                .iter()
                .min_by_key(|(_, (seen, _))| *seen)
                .map(|(key, _)| key.clone())
        {
            self.by_uri.remove(&oldest);
        }
        self.by_uri
            .insert(url.to_owned(), (self.tick, Arc::clone(&image)));
        image
    }
}

#[derive(Default)]
pub(crate) struct TabActions {
    states: ExtensionActionStates,
    icons: OnceLock<HashMap<String, Arc<gpui::Image>>>,
}

impl TabActions {
    fn publish(
        self: &Arc<Self>,
        current: Option<&Arc<Self>>,
        images: HashMap<String, Arc<gpui::Image>>,
    ) -> bool {
        current.is_some_and(|active| Arc::ptr_eq(active, self)) && self.icons.set(images).is_ok()
    }

    pub(super) fn merge(&self, items: &[ExtensionItem]) -> Vec<ExtensionItem> {
        merge_actions(items, &self.states, |id, _| {
            self.icons.get()?.get(id).cloned()
        })
    }
}

impl AppCoordinator {
    pub(super) fn tab_action_states(
        &self,
        tab: &TabId,
        items: &[ExtensionItem],
    ) -> Arc<TabActions> {
        if let Some(known) = self.bridge.lock().runtime(tab).action_states.as_ref() {
            return known.clone();
        }
        let ids: Vec<String> = items
            .iter()
            .filter(|item| item.enabled && item.has_action)
            .map(|item| item.id.clone())
            .collect();
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return Arc::default();
        };
        if ids.is_empty() {
            return Arc::default();
        }
        ardia_telemetry::counts::count("extension_action_state_requests");
        let states = engine
            .extension_action_states(engine_tab, &ids)
            .unwrap_or_else(|problem| {
                ardia_telemetry::counts::count("extension_action_state_failures");
                log::debug!("{tab} has no extension action states: {problem}");
                ExtensionActionStates::new()
            });
        let icons = OnceLock::new();
        let mut needs_decode = false;
        let actions = {
            let mut cached = HashMap::new();
            let mut bridge = self.bridge.lock();
            for (id, state) in &states {
                if let Some(uri) = state.icon.as_deref().filter(|s| s.starts_with("data:")) {
                    if let Some(image) = bridge.extension_action_icons.get(uri) {
                        cached.insert(id.clone(), image);
                    } else {
                        needs_decode = true;
                    }
                }
            }
            if !needs_decode && !cached.is_empty() {
                let _ = icons.set(cached);
            }
            let actions = Arc::new(TabActions { states, icons });
            bridge.runtime_mut(tab).action_states = Some(actions.clone());
            actions
        };
        if needs_decode {
            self.prepare_action_icons(tab, &actions);
        }
        actions
    }

    fn prepare_action_icons(&self, tab: &TabId, actions: &Arc<TabActions>) {
        if !actions
            .states
            .values()
            .any(|s| s.icon.as_deref().is_some_and(|s| s.starts_with("data:")))
        {
            return;
        }
        let pending = Arc::downgrade(actions);
        let icons = crate::counted::prepare_in_background(
            self.background_executor.get(),
            "ardia-action-icons",
            move || {
                let actions = pending.upgrade()?;
                let images: Vec<(String, String, Arc<gpui::Image>)> = actions
                    .states
                    .iter()
                    .filter_map(|(id, state)| {
                        let uri = state.icon.as_deref()?;
                        Some((id.clone(), uri.to_owned(), image_of(uri)?))
                    })
                    .collect();
                Some((actions, images))
            },
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let Ok(Some((actions, images))) = icons.await else {
                return;
            };
            let Some(me) = me.upgrade() else { return };
            let changed = {
                let mut bridge = me.bridge.lock();
                let interned: HashMap<String, Arc<gpui::Image>> = images
                    .into_iter()
                    .map(|(id, uri, image)| {
                        let image = bridge.extension_action_icons.insert_or_get(&uri, image);
                        (id, image)
                    })
                    .collect();
                actions.publish(bridge.runtime(&tab).action_states.as_ref(), interned)
            };
            if changed {
                me.refresh_snapshots();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use serde_json::json;

    const DOT: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    #[test]
    fn list_icons_are_prepared_off_thread_with_the_manifest_fallback() {
        let worker = crate::counted::prepare_in_background(None, "test-extension-icons", || {
            std::thread::current().id()
        });
        assert_ne!(block_on(worker).unwrap(), std::thread::current().id());
        let rows = json!([
            {"id":"a","icon":DOT,"actionIcon":"data:invalid","incognito":true},
            {"id":"b","actionIcon":DOT,"enabled":true},
            {"enabled":true}
        ]);
        for value in [&rows, &json!({"extensions":rows})] {
            let parsed = block_on(parse(None, value));
            assert_eq!(parsed.len(), 2);
            assert!(parsed.iter().all(|item| item.icon.is_some()));
            assert_eq!(
                ids_with_flag(value, "incognito"),
                HashSet::from(["a".into()])
            );
            assert_eq!(ids_with_flag(value, "enabled"), HashSet::from(["b".into()]));
        }
    }

    #[test]
    fn only_the_current_tab_snapshot_can_publish_its_action_icons_once() {
        let item = ExtensionItem {
            id: "a".into(),
            ..Default::default()
        };
        let items = [item];
        let mut state = TabActions::default();
        state.states.entry("a".into()).or_default().icon = Some(DOT.into());
        let current = Arc::new(state);
        let other = Arc::new(TabActions::default());
        let images = HashMap::from([("a".to_owned(), image_of(DOT).unwrap())]);
        assert!(!current.publish(None, images.clone()));
        assert!(!current.publish(Some(&other), images.clone()));
        assert!(current.merge(&items)[0].icon.is_none());
        assert!(current.publish(Some(&current), images));
        assert!(!current.publish(Some(&current), HashMap::new()));
        assert!(current.merge(&items)[0].icon.is_some());
        assert!(other.merge(&items)[0].icon.is_none());
    }

    #[test]
    fn action_icon_cache_reuses_arc_and_evicts_least_recently_used() {
        let mut cache = ActionIconCache::default();
        assert!(cache.get(DOT).is_none());
        assert!(cache.get("https://example.com/icon.png").is_none());
        let first = cache.insert_or_get_capped(DOT, image_of(DOT).unwrap(), 2);
        let cached = cache.get(DOT).unwrap();
        let second = cache.insert_or_get_capped(DOT, image_of(DOT).unwrap(), 2);
        assert!(Arc::ptr_eq(&first, &cached));
        assert!(Arc::ptr_eq(&first, &second));

        let other = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        let third = format!("{other}#v2");
        let _ = cache.insert_or_get_capped(other, image_of(other).unwrap(), 2);
        assert!(cache.get(DOT).is_some());
        let _ = cache.insert_or_get_capped(&third, image_of(other).unwrap(), 2);
        assert!(cache.get(DOT).is_some());
        assert!(cache.get(other).is_none());
    }
}
