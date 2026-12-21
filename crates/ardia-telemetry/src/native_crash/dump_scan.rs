use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{Client, Consent, PER_PROCESS_KIND, Report, minidump};

const MAX_DUMPS: usize = 512;
const MAX_DUMP_BYTES: u64 = 32 * 1_048_576;
const MAX_SCAN_BYTES: u64 = 256 * 1_048_576;
const PROGRESS_FIELD: &str = "crashDumpProgress";
const MAX_FOLDERS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Progress {
    written_ms: i64,
    name: String,
}

struct Waiting {
    at: Progress,
    path: PathBuf,
    bytes: u64,
}

fn waiting(database: &Path, cutoff_ms: i64, after: &Progress) -> Vec<Waiting> {
    let mut found: Vec<Waiting> = ["pending", "completed", "reports"]
        .iter()
        .filter_map(|folder| std::fs::read_dir(database.join(folder)).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = entry.metadata().ok()?;
            let since_epoch = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?;
            let at = Progress {
                written_ms: i64::try_from(since_epoch.as_millis()).ok()?,
                name: entry.file_name().to_string_lossy().into_owned(),
            };
            let dump = meta.is_file() && path.extension().is_some_and(|kind| kind == "dmp");
            (dump && at.written_ms > cutoff_ms && at > *after).then_some(Waiting {
                at,
                path,
                bytes: meta.len(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.at.cmp(&b.at));
    found
}

#[derive(Debug, Default)]
struct Scan {
    reports: Vec<Report>,
    progress: Progress,
}

fn dump_at(path: &Path, written_ms: i64) -> Option<Report> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = vec![0; size_of::<u32>()];
    file.read_exact(&mut bytes).ok()?;
    if !minidump::begins_a_dump(&bytes) {
        return None;
    }
    file.take(MAX_DUMP_BYTES).read_to_end(&mut bytes).ok()?;
    minidump::parse(&bytes, written_ms as f64)
}

fn read_after(database: &Path, cutoff_ms: i64, after: &Progress) -> Scan {
    let mut progress = after.clone();
    let mut read_bytes = 0_u64;
    let (mut browser, mut helpers) = (VecDeque::new(), VecDeque::new());
    for dump in waiting(database, cutoff_ms, after)
        .into_iter()
        .take(MAX_DUMPS)
    {
        let readable = (1..=MAX_DUMP_BYTES).contains(&dump.bytes);
        if readable {
            read_bytes = read_bytes.saturating_add(dump.bytes);
            if read_bytes > MAX_SCAN_BYTES {
                break;
            }
            if let Some(report) = dump_at(&dump.path, dump.at.written_ms) {
                let kept = if report.process == "browser" {
                    &mut browser
                } else {
                    &mut helpers
                };
                kept.push_back(report);
                if kept.len() > PER_PROCESS_KIND {
                    kept.pop_front();
                }
            }
        }
        progress = dump.at;
    }
    let mut reports: Vec<Report> = browser.into_iter().chain(helpers).collect();
    reports.sort_by(|a, b| a.file_time.total_cmp(&b.file_time));
    Scan { reports, progress }
}

fn folder_key(database: &Path) -> String {
    let hash = database
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

fn saved_folders(client: &Client) -> Map<String, Value> {
    client
        .saved_text(PROGRESS_FIELD)
        .and_then(|saved| serde_json::from_str(&saved).ok())
        .unwrap_or_default()
}

fn progress_in(client: &Client, database: &Path) -> Progress {
    let folders = saved_folders(client);
    let saved = &folders
        .get(&folder_key(database))
        .cloned()
        .unwrap_or_default();
    Progress {
        written_ms: saved["at"].as_i64().unwrap_or(0),
        name: saved["name"].as_str().unwrap_or_default().to_owned(),
    }
}

fn save_progress(client: &Client, database: &Path, progress: &Progress) {
    let folders = with_progress(saved_folders(client), database, progress);
    client.save_fields(Map::from_iter([(
        PROGRESS_FIELD.to_owned(),
        json!(Value::Object(folders).to_string()),
    )]));
}

fn with_progress(
    mut folders: Map<String, Value>,
    database: &Path,
    progress: &Progress,
) -> Map<String, Value> {
    let key = folder_key(database);
    folders.insert(
        key.clone(),
        json!({"at": progress.written_ms, "name": progress.name}),
    );
    while folders.len() > MAX_FOLDERS {
        let stalest = folders
            .iter()
            .filter(|(folder, _)| **folder != key)
            .min_by_key(|(_, saved)| saved["at"].as_i64().unwrap_or(0))
            .map(|(folder, _)| folder.clone());
        let Some(stalest) = stalest else { break };
        folders.remove(&stalest);
    }
    folders
}

const UNKNOWN_VERSION: &str = "unknown";

pub fn report_new_dumps(
    client: &Client,
    database: &Path,
    consent: Option<&Consent>,
    context: &dyn Fn(&Report) -> Map<String, Value>,
) -> usize {
    let cutoff = client.saved_number("crashCursor").unwrap_or(0);
    let before = progress_in(client, database);
    let scan = read_after(database, cutoff, &before);
    let running = client.info().app_version;
    let running_since = client.saved_number("versionSince");
    let sent = super::sending::send(client, &scan.reports, consent, &|report| {
        let mut props = context(report);
        props.insert(
            "crashed_version".into(),
            json!(version_of(report, &running, running_since)),
        );
        props
    });
    if scan.progress > before {
        save_progress(client, database, &scan.progress);
    }
    sent
}

fn version_of(report: &Report, running: &str, running_since: Option<i64>) -> String {
    super::checked(report.app_version.as_deref(), super::version()).unwrap_or_else(|| {
        let ours = running_since.is_some_and(|since| report.time >= since as f64);
        if ours { running } else { UNKNOWN_VERSION }.to_owned()
    })
}

#[cfg(test)]
#[path = "dump_scan/tests.rs"]
mod tests;
