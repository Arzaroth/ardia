use std::collections::HashSet;

use crate::{Store, StoreResult};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListedIcons {
    pub sites: Vec<String>,
    pub icons: Vec<String>,
}

fn site_of(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#', '\\']).next()?;
    url.get(..scheme.len() + "://".len() + host.len())
}

impl Store {
    pub fn listed_icons<'a>(
        &self,
        synced: impl IntoIterator<Item = &'a str>,
    ) -> StoreResult<ListedIcons> {
        self.flush()?;
        let mut sites: HashSet<String> = synced
            .into_iter()
            .filter_map(site_of)
            .map(str::to_owned)
            .collect();
        self.db.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT DISTINCT url FROM visits \
                 UNION ALL SELECT url FROM bookmarks WHERE url IS NOT NULL",
            )?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let url: String = row.get(0)?;
                if let Some(site) = site_of(&url)
                    && !sites.contains(site)
                {
                    sites.insert(site.to_owned());
                }
            }
            Ok(())
        })?;
        let icons = self.with_tabs(|tabs| {
            sites.extend(
                tabs.open
                    .iter()
                    .filter_map(|tab| site_of(&tab.url))
                    .map(str::to_owned),
            );
            tabs.open
                .iter()
                .filter_map(|tab| tab.favicon_url.clone())
                .collect()
        });
        Ok(ListedIcons {
            sites: sites.into_iter().collect(),
            icons,
        })
    }
}
