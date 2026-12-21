use std::path::Path;

use serde_json::{Map, Value, json};

use super::{
    CaptureOptions, Client, Consent, Owner, Report, layout, now_ms, properties, read_since,
};

pub fn report_new(
    client: &Client,
    owner: &Owner,
    dir: &Path,
    consent: Option<&Consent>,
    context: &dyn Fn(&Report) -> Map<String, Value>,
) -> usize {
    let since = client.saved_number("crashCursor").unwrap_or(0) as f64;
    let mut reports = read_since(dir, since, owner);
    layout::restore(client, &mut reports, consent);
    let sent = send(client, &reports, consent, context);
    let latest = reports.iter().map(|r| r.file_time).fold(since, f64::max);
    let floor = client.saved_number("crashCursor").unwrap_or(0) as f64;
    if latest > floor {
        client.save_fields(Map::from_iter([(
            "crashCursor".to_owned(),
            json!(latest as i64),
        )]));
    }
    sent
}

pub(super) fn send(
    client: &Client,
    reports: &[Report],
    consent: Option<&Consent>,
    context: &dyn Fn(&Report) -> Map<String, Value>,
) -> usize {
    let now = now_ms();
    let mut sent = 0;
    for report in reports {
        let (mut props, raw) = properties(report, now);
        props.extend(context(report));
        if client.capture(
            "$exception",
            &props,
            consent,
            CaptureOptions {
                urgent: true,
                persist: true,
                raw: Some(raw),
                ..CaptureOptions::default()
            },
        ) {
            sent += 1;
        }
    }
    sent
}
