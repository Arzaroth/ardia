use std::collections::HashSet;

use ardia_mobile_store::{SettingKey, SettingValue};
use ardia_mobile_sync::companion::view::ViewSearch;
use ardia_omnibox::engines::{
    CustomSearchEngine, LEGACY_CUSTOM_KEYWORD, all_engines, built_in_engines, custom_engines_from,
    engine_by_id,
};
use ardia_omnibox::safety::{clean_label, is_clean_id};
use ardia_omnibox::site_search::{
    MAX_SITE_SEARCH_KEYWORD, MAX_SITE_SEARCH_NAME, MAX_SITE_SEARCH_URL,
};

use crate::core::Inner;
use crate::error::CoreResult;
use crate::events::CoreEvent;

fn synced_engines(search: &ViewSearch) -> Vec<CustomSearchEngine> {
    let legacy = search.custom_url.as_deref();
    search
        .custom_engines
        .iter()
        .map(|e| (e.id.as_str(), e.name.as_str(), e.keyword.as_str(), &*e.url))
        .chain(legacy.map(|url| (LEGACY_CUSTOM_KEYWORD, "Custom", LEGACY_CUSTOM_KEYWORD, url)))
        .map(|(id, name, keyword, url)| CustomSearchEngine {
            id: id.to_owned(),
            name: clean_label(name, MAX_SITE_SEARCH_NAME),
            keyword: clean_label(keyword, MAX_SITE_SEARCH_KEYWORD),
            url: url.to_owned(),
            brand_color: None,
        })
        .filter(|e| is_clean_id(&e.id) && !e.name.is_empty() && e.url.len() <= MAX_SITE_SEARCH_URL)
        .collect()
}

impl Inner {
    pub(crate) fn learn_engines(&self, search: Option<&ViewSearch>) {
        if search.is_none() {
            let _ = self.reload_engines();
        }
        *self.omnibox.synced.write() = search.map_or_default(synced_engines);
        if let (Some(search), Some(kept)) = (search, self.store.kept_search_engine())
            && !search.custom_engines.iter().any(|e| e.id == kept.id)
            && (search.engines_complete && kept.id != LEGACY_CUSTOM_KEYWORD
                || search.url_cleared && kept.id == LEGACY_CUSTOM_KEYWORD)
        {
            let _ = self.store.unchoose_search_engine(&kept.id);
        }
        let _ = self.reload_engines();
    }

    pub(crate) fn reload_engines(&self) -> CoreResult<()> {
        let mut config = self.omnibox.config.write();
        let SettingValue::Text(chosen) = self.store.setting(SettingKey::SearchEngine) else {
            return Ok(());
        };
        let mut custom = self.store.custom_search_engines();
        let own: HashSet<String> = custom.iter().map(|e| e.id.clone()).collect();
        custom.extend(custom_engines_from(&self.omnibox.synced.read()));
        custom.extend(self.store.kept_search_engine().filter(|e| e.id == chosen));
        let mut seen: HashSet<String> = built_in_engines().into_iter().map(|e| e.id).collect();
        custom.retain(|engine| seen.insert(engine.id.clone()));
        let engines = all_engines(&custom, &[], "");
        let engine = engine_by_id(&engines, &chosen);
        let changed = config.engines != engines || config.engine != engine;
        config.engines = engines;
        config.engine = engine;
        custom.reverse();
        config.custom.clone_from(&custom);
        custom.retain(|engine| !own.contains(&engine.id));
        config.from_mac = custom.iter().map(|e| e.id.clone()).collect();
        *self.omnibox.bangs.write() = None;
        if changed {
            let keys = vec![SettingKey::SearchEngine];
            self.hub.send(CoreEvent::SettingsChanged { keys });
        }
        if config.engine.id == chosen {
            let copy = custom.iter().find(|engine| engine.id == chosen);
            self.store.keep_search_engine(copy)?;
        }
        Ok(())
    }
}
