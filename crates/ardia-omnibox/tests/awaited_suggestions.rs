use ardia_omnibox::providers::{ProviderRow, ProviderSection};
use ardia_omnibox::suggest::RemoteRows;
use ardia_omnibox::{
    OpenTabRow, PageRow, SuggestOptions, Suggestion, SuggestionIndex, TabId, build_suggestions,
    built_in_engines,
};

const NOW: i64 = 1_790_208_000_000;

#[derive(Clone, Copy, Default)]
struct Typed<'a> {
    website_first: bool,
    open_tabs: bool,
    remote_rows: RemoteRows,
    remote: &'a [String],
    sites: &'a [(String, String)],
    guides: Option<usize>,
    providers: &'a [ProviderSection],
    limit: Option<usize>,
}

fn listed(typed: Typed<'_>) -> Vec<Suggestion> {
    let pages: Vec<_> = (0..typed.guides.unwrap_or(8))
        .map(|n| {
            let url = format!("https://docs.example.com/react-{n}");
            (TabId::new(format!("t{n}")), url, format!("React guide {n}"))
        })
        .collect();
    let rows = pages.iter().zip(0..).map(|((_, url, title), n)| PageRow {
        url,
        title,
        favicon: None,
        visits: 30 - n,
        last_visit: NOW - 1000,
    });
    let tabs: Vec<_> = pages
        .iter()
        .filter(|_| typed.open_tabs)
        .map(|(id, url, title)| OpenTabRow {
            id,
            url,
            title,
            custom_title: None,
            favicon: None,
        })
        .collect();
    let index = SuggestionIndex::build(rows, []);
    let engines = built_in_engines();
    let mut options = SuggestOptions::new(&engines[0], NOW);
    options.website_first = typed.website_first;
    options.remote_rows = typed.remote_rows;
    options.remote = typed.remote;
    options.remote_sites = typed.sites;
    options.providers = typed.providers;
    options.limit = typed.limit.unwrap_or(options.limit);
    build_suggestions("react", &index, &tabs, &options).items
}

fn pages(rows: &[Suggestion]) -> usize {
    rows.iter()
        .filter(|row| matches!(row, Suggestion::Page { .. }))
        .count()
}

#[test]
fn rows_shown_while_suggestions_are_awaited_stay_put_when_they_land_or_fail() {
    let remote = ["react hooks", "react router", "react native", "react query"].map(String::from);
    for website_first in [true, false] {
        let failed = Typed {
            website_first,
            ..Typed::default()
        };
        let awaited = listed(Typed {
            remote_rows: RemoteRows::Awaited,
            ..failed
        });
        let landed = listed(Typed {
            remote: &remote,
            ..failed
        });
        let failed = listed(failed);
        assert_eq!(pages(&awaited), 3, "{awaited:?}");
        assert_eq!(landed[..awaited.len()], awaited);
        assert_eq!(failed[..awaited.len()], awaited);
        assert!(landed.len() > awaited.len() && failed.len() > awaited.len());
        assert!(pages(&failed) > 3, "the pages held back fill the list");
    }
}

#[test]
fn a_provider_row_and_open_tabs_keep_their_place_when_the_wait_ends() {
    let sections = [ProviderSection {
        id: "docs".into(),
        title: "Docs".into(),
        rows: vec![ProviderRow {
            title: "React guide 6 (Docs)".into(),
            url: "https://docs.example.com/react-6".into(),
            subtitle: None,
            icon: None,
        }],
    }];
    for open_tabs in [false, true] {
        let with = |remote_rows| {
            listed(Typed {
                website_first: true,
                open_tabs,
                remote_rows,
                providers: &sections,
                limit: Some(12),
                ..Typed::default()
            })
        };
        let (awaited, settled) = (with(RemoteRows::Awaited), with(RemoteRows::Settled));
        assert_eq!(settled[..awaited.len()], awaited, "open tabs: {open_tabs}");
    }
}

#[test]
fn a_late_answer_goes_below_every_row_already_listed() {
    let remote = ["react hooks", "react router"].map(String::from);
    let sites = [("https://react.dev/".to_owned(), "React".to_owned())];
    let sections = [ProviderSection {
        id: "docs".into(),
        title: "Docs".into(),
        rows: vec![ProviderRow {
            title: "React notes".into(),
            url: "https://notes.example.com/react".into(),
            subtitle: None,
            icon: None,
        }],
    }];
    for guides in [0, 2, 5, 8] {
        for open_tabs in [false, true] {
            for providers in [&sections[..], &[]] {
                let without = Typed {
                    website_first: true,
                    open_tabs,
                    providers,
                    guides: Some(guides),
                    limit: Some(8),
                    ..Typed::default()
                };
                let before = listed(without);
                let after = listed(Typed {
                    remote_rows: RemoteRows::Late,
                    remote: &remote,
                    sites: &sites,
                    ..without
                });
                let case = format!("{guides} guides, open tabs: {open_tabs}");
                assert_eq!(after[..before.len()], before, "{case}");
                if guides < 5 {
                    assert_eq!(after.len(), before.len() + 3, "{case}: {after:?}");
                }
            }
        }
    }
}
