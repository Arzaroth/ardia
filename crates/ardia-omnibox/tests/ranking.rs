use ardia_omnibox::{
    PageRow, SuggestOptions, Suggestion, SuggestionIndex, build_suggestions, built_in_engines,
};

const DAY: i64 = 86_400_000;
const NOW: i64 = 20_000 * DAY;
const WANTED: &str = "https://notes.example.org/d/42";
const SUGGESTED: [&str; 4] = ["atlas one", "atlas two", "atlas three", "atlas four"];

struct Page {
    url: String,
    title: &'static str,
    visits: u32,
    days_ago: i64,
}

fn page(url: impl Into<String>, title: &'static str, visits: u32, days_ago: i64) -> Page {
    Page {
        url: url.into(),
        title,
        visits,
        days_ago,
    }
}

fn listed(pages: &[Page]) -> Vec<Suggestion> {
    let rows = pages.iter().map(|page| PageRow {
        url: &page.url,
        title: page.title,
        favicon: None,
        visits: page.visits,
        last_visit: NOW - page.days_ago * DAY,
    });
    let index = SuggestionIndex::build(rows, []);
    let engines = built_in_engines();
    let remote = SUGGESTED.map(str::to_owned);
    let mut options = SuggestOptions::new(&engines[0], NOW);
    options.website_first = false;
    options.prevent_inline = true;
    options.remote = &remote;
    build_suggestions("atlas", &index, &[], &options).items
}

fn page_urls(rows: &[Suggestion]) -> Vec<&str> {
    rows.iter()
        .filter(|row| matches!(row, Suggestion::Page { .. }))
        .filter_map(Suggestion::url)
        .collect()
}

#[test]
fn a_page_used_this_week_leads_old_pages_with_more_visits_wherever_they_match() {
    for (host, path, title) in [
        ("atlas", "", "Atlas home"),
        ("atlas", "", "Home"),
        ("docs", "atlas/", "Atlas guide"),
        ("docs", "atlas/", "The atlas guide"),
        ("docs", "atlas/", "Guide"),
        ("docs", "", "Atlas guide"),
        ("docs", "", "The atlas guide"),
    ] {
        let mut pages: Vec<_> = (0..8)
            .map(|n| {
                let visits = 12 + n % 5;
                let url = format!("https://{host}{n}.example.com/{path}");
                page(url, title, visits, 100 + i64::from(n) * 7)
            })
            .collect();
        pages.push(page(WANTED, "Team atlas", 6, 5));
        let rows = listed(&pages);
        let urls = page_urls(&rows);
        assert_eq!(
            urls.first(),
            Some(&WANTED),
            "{host} {path} {title}: {urls:?}"
        );
    }
}

#[test]
fn more_visits_or_a_later_visit_never_lower_a_page() {
    let visits = [1, 2, 5, 9, 10, 11, 40, 1_000, u32::MAX];
    let ages = [0, 1, 4, 5, 14, 15, 31, 32, 90, 91, 365, 366, 5_000];
    let first = |better: Page, worse: Page| {
        let rows = listed(&[better, worse]);
        page_urls(&rows).first().map(|url| (*url).to_owned())
    };
    let better = "https://better.example.com/";
    let worse = "https://worse.example.com/";
    for (at, &many) in visits.iter().enumerate() {
        for &few in &visits[..=at] {
            for (late_at, &late) in ages.iter().enumerate() {
                for &early in &ages[late_at..] {
                    let lead = first(
                        page(better, "The atlas guide", many, late),
                        page(worse, "The atlas guide", few, early),
                    );
                    assert_eq!(
                        lead.as_deref(),
                        Some(better),
                        "{many} visits {late} days ago against {few} visits {early} days ago"
                    );
                }
            }
        }
    }
}
