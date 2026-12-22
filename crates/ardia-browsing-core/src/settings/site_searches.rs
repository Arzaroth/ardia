use ardia_omnibox::site_search::{
    CustomSiteSearch, custom_site_searches_from, readable_site_searches,
};
use serde_json::value::{RawValue, to_raw_value};

use super::{LONGEST_SITE_SEARCHES, SettingError};

pub struct StoredSiteSearches {
    entries: Vec<(Box<RawValue>, Option<CustomSiteSearch>)>,
}

impl StoredSiteSearches {
    #[must_use]
    pub fn read(raw: &str) -> Self {
        let listed: Option<Vec<Box<RawValue>>> = (raw.len() <= LONGEST_SITE_SEARCHES)
            .then(|| serde_json::from_str(raw).ok())
            .flatten();
        let stored = listed.unwrap_or_else(|| to_raw_value(raw).into_iter().collect());
        let parsed: Vec<Option<CustomSiteSearch>> = stored
            .iter()
            .map(|entry| serde_json::from_str(entry.get()).ok())
            .collect();
        let readable = readable_site_searches(parsed.iter().map(Option::as_ref));
        Self {
            entries: stored.into_iter().zip(readable).collect(),
        }
    }

    #[must_use]
    pub fn sites(&self) -> Vec<CustomSiteSearch> {
        self.entries
            .iter()
            .filter_map(|(_, site)| site.clone())
            .collect()
    }

    pub fn saving(self, mut sites: Vec<CustomSiteSearch>) -> Result<String, SettingError> {
        if custom_site_searches_from(&sites) != sites {
            return Err(SettingError::InvalidValue);
        }
        let wanted = sites.clone();
        let mut kept = Vec::with_capacity(self.entries.len() + sites.len());
        for (stored, before) in self.entries {
            let Some(before) = before else {
                kept.push((false, stored));
                continue;
            };
            let Some(at) = sites.iter().position(|site| site.id == before.id) else {
                continue;
            };
            let site = sites.remove(at);
            let entry = if site == before {
                stored
            } else {
                written(&site)?
            };
            kept.push((true, entry));
        }
        for site in &sites {
            kept.push((true, written(site)?));
        }
        let in_place = listed(&kept)?;
        let shown = Self::read(&in_place).sites();
        if wanted.iter().all(|site| shown.contains(site)) {
            return Ok(in_place);
        }
        kept.sort_by_key(|(readable, _)| !readable);
        listed(&kept)
    }
}

fn written(site: &CustomSiteSearch) -> Result<Box<RawValue>, SettingError> {
    to_raw_value(site).map_err(|_| SettingError::InvalidValue)
}

fn listed(kept: &[(bool, Box<RawValue>)]) -> Result<String, SettingError> {
    let entries: Vec<&RawValue> = kept.iter().map(|(_, entry)| entry.as_ref()).collect();
    serde_json::to_string(&entries).map_err(|_| SettingError::InvalidValue)
}
