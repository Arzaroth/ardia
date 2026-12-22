use crate::Millis;

const DAY_MS: f64 = 86_400_000.0;
const DAYS_WHEN_UNKNOWN: f64 = 10.0;
pub(super) const UNUSED_PAGE: f64 = 0.5;
pub(super) const USED_AS_BOOKMARK: f64 = 3.0;
pub(super) const USED_AS_TAB: f64 = 0.75;
const COUNTED_VISITS: f64 = 10.0;
const ANY_TEXT_MATCH: f64 = 120.0;

pub(super) fn visit_age_ms(now: Millis, last: Millis) -> Millis {
    now.saturating_sub(last).max(0)
}

pub(super) fn log_visits(visits: u32) -> f64 {
    (1.0 + f64::from(visits)).log2() * 8.0
}

pub(super) fn days_since(now: Millis, last: Millis) -> f64 {
    if last > 0 {
        visit_age_ms(now, last) as f64 / DAY_MS
    } else {
        DAYS_WHEN_UNKNOWN
    }
}

pub(super) fn recency(now: Millis, last_visit: Millis) -> f64 {
    let day = days_since(now, last_visit);
    let between =
        |from: (f64, f64), to: (f64, f64)| to.1 + (to.0 - day) * (from.1 - to.1) / (to.0 - from.0);
    match day {
        ..=4.0 => 1.0,
        ..=14.0 => between((4.0, 1.0), (14.0, 0.7)),
        ..=31.0 => between((14.0, 0.7), (31.0, 0.5)),
        ..=90.0 => between((31.0, 0.5), (90.0, 0.2)),
        ..=365.0 => between((90.0, 0.2), (365.0, 0.1)),
        _ => 0.1,
    }
}

pub(super) fn visit_weight(visits: u32) -> f64 {
    let visits = f64::from(visits);
    visits.min(COUNTED_VISITS) + (1.0 + visits).log2() / 8.0
}

pub(super) fn page_score(text: f64, use_weight: f64) -> f64 {
    (ANY_TEXT_MATCH + text) * use_weight
}
