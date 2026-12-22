use super::Suggestion;
use crate::engines::SearchEngine;
use std::collections::HashSet;

const MOST_SEARCHES: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemoteRows {
    #[default]
    Settled,
    Awaited,
    Late,
}

#[derive(Default)]
pub(super) struct Answer {
    pub(super) sites: Vec<Suggestion>,
    pub(super) searches: Vec<Suggestion>,
}

impl RemoteRows {
    pub(super) fn placed(
        self,
        sites: Vec<Suggestion>,
        searches: Vec<Suggestion>,
    ) -> (Answer, Answer) {
        let answer = Answer { sites, searches };
        match self {
            Self::Late => (Answer::default(), answer),
            Self::Settled | Self::Awaited => (answer, Answer::default()),
        }
    }
}

pub(super) fn remote_searches(
    remote: &[String],
    query: &str,
    engine: &SearchEngine,
) -> Vec<Suggestion> {
    let mut seen = HashSet::from([query.trim().to_lowercase()]);
    remote
        .iter()
        .map(|r| r.trim())
        .filter(|r| !r.is_empty() && seen.insert(r.to_lowercase()))
        .take(MOST_SEARCHES)
        .map(|remote| Suggestion::Search {
            query: remote.to_owned(),
            url: engine.search_url(remote),
            engine: engine.name.clone(),
            suggested: true,
            bang: false,
        })
        .collect()
}
