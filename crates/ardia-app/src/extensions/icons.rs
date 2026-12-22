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

    pub(super) fn insert_or_get(&mut self, url: &str, image: Arc<gpui::Image>) -> Arc<gpui::Image> {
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
    until_ready: HashMap<String, Arc<gpui::Image>>,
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
            self.icons
                .get()
                .unwrap_or(&self.until_ready)
                .get(id)
                .cloned()
        })
    }
}

impl crate::coordinator::Bridge {
    fn icons_on_screen(&self, tab: &TabId) -> HashMap<String, Arc<gpui::Image>> {
        self.toolbar_snapshots
            .values()
            .find(|(shown, _)| shown.as_ref() == Some(tab))
            .into_iter()
            .flat_map(|(_, list)| list.items.iter())
            .filter_map(|item| Some((item.id.clone(), item.icon.clone()?)))
            .collect()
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
        let mut needs_decode = false;
        let actions = {
            let mut bridge = self.bridge.lock();
            let on_screen = bridge.icons_on_screen(tab);
            let mut icons = HashMap::new();
            for (id, state) in &states {
                let Some(uri) = state.icon.as_deref().filter(|s| s.starts_with("data:")) else {
                    continue;
                };
                let known = bridge.extension_action_icons.get(uri);
                needs_decode |= known.is_none();
                if let Some(image) = known.or_else(|| on_screen.get(id).cloned()) {
                    icons.insert(id.clone(), image);
                }
            }
            let mut actions = TabActions {
                states,
                ..TabActions::default()
            };
            if needs_decode {
                actions.until_ready = icons;
            } else if !icons.is_empty() {
                actions.icons = OnceLock::from(icons);
            }
            let actions = Arc::new(actions);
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

    type IconIds = (Option<u64>, Option<u64>);

    fn dot(colour: &str) -> String {
        format!(
            "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='%23{colour}'/></svg>"
        )
    }

    #[test]
    fn one_extension_changing_its_icon_never_shows_a_packaged_icon_in_between() {
        let world = crate::tab_lifecycle::tests::World::new(1);
        let app = &world.app;
        let window = app.focused_window().expect("a window");
        let (profile, _) = app.extension_profile(&window).expect("a profile");
        let packaged = image_of(&dot("111111")).expect("a packaged icon");
        let item = |id: &str| ExtensionItem {
            id: id.into(),
            icon: Some(packaged.clone()),
            enabled: true,
            has_action: true,
            ..Default::default()
        };
        let items = vec![(item("quiet"), false), (item("busy"), false)];
        app.bridge.lock().extension_lists.insert(profile, items);
        world.engine.set_extension_icon("quiet", &dot("00aa00"));
        world.engine.set_extension_icon("busy", &dot("aa0000"));

        let shown = || {
            app.pump();
            app.poll_parked();
            let list = app.extension_list(&window);
            let icon = |id: &str| {
                let item = list.items.iter().find(|item| item.id == id)?;
                item.icon.as_ref().map(|image| image.id)
            };
            (icon("quiet"), icon("busy"))
        };
        let settle = |done: &dyn Fn(&IconIds) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut seen = vec![shown()];
            while !seen.last().is_some_and(done) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "icons stalled: {seen:?}"
                );
                std::thread::yield_now();
                let next = shown();
                if seen.last() != Some(&next) {
                    seen.push(next);
                }
            }
            seen
        };
        let plain = Some(packaged.id);
        let first = settle(&|(quiet, busy)| {
            quiet.is_some() && *quiet != plain && busy.is_some() && *busy != plain
        });
        let (quiet, mut busy) = *first.last().unwrap();

        let mut now = std::time::Instant::now();
        for colour in ["0000aa", "aa00aa", "00aaaa"] {
            world.engine.set_extension_icon("busy", &dot(colour));
            now += std::time::Duration::from_secs(1);
            app.extension_actions_changed_at(now);
            let before = busy;
            let seen = settle(&|(_, busy)| *busy != before);
            assert!(
                seen.iter().all(|(q, b)| *q == quiet && *b != plain),
                "an icon blinked: packaged {plain:?}, quiet {quiet:?}, seen {seen:?}"
            );
            busy = seen.last().unwrap().1;
        }

        let known = app.extension_list(&window);
        now += std::time::Duration::from_secs(1);
        app.extension_actions_changed_at(now);
        assert_eq!(settle(&|_| true), [(quiet, busy)]);
        assert_eq!(app.extension_list(&window), known, "nothing changed");
    }

    #[test]
    fn another_tab_shows_icons_prepared_for_the_first_at_once() {
        let world = crate::tab_lifecycle::tests::World::new(1);
        let app = &world.app;
        let packaged = image_of(&dot("111111")).expect("a packaged icon");
        let plain = Some(packaged.id);
        world.engine.set_extension_icon("a", &dot("abcdef"));
        let items = [ExtensionItem {
            id: "a".into(),
            icon: Some(packaged),
            enabled: true,
            has_action: true,
            ..Default::default()
        }];
        let shown = |tab: &TabId| {
            let merged = app.tab_action_states(tab, &items).merge(&items);
            merged[0].icon.as_ref().map(|image| image.id)
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while shown(&world.front) == plain {
            assert!(std::time::Instant::now() < deadline, "the icon stalled");
            app.poll_parked();
            std::thread::yield_now();
        }
        let first = shown(&world.front);
        assert_eq!(shown(&world.hidden[0]), first);
    }
}
