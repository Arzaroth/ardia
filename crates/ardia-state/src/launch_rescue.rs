use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};

use crate::persistence::session::{LoadOptions, LoadReport, SESSION, SessionFiles};
use crate::persistence::{DataDir, Limits, PersistError};
use crate::store::{BrowserStore, load_state, now_ms};

pub const RECOVERY_FOLDER: &str = "Recovery";
pub const TRIED: &str = "launch-rescue.json";
const UNFINISHED_STARTS: &str = "launch-starts.txt";
const GUARD_HAS_SETTLED_AFTER: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardNote {
    pub set_aside: bool,
    pub settled_before: bool,
}

impl GuardNote {
    pub fn from_facts(facts: &Value) -> Option<GuardNote> {
        if facts.get("profileHeldByAnother")?.as_bool()? {
            return None;
        }
        Some(GuardNote {
            set_aside: facts.get("restoreStateSetAside")?.as_bool()?,
            settled_before: facts.get("unfinishedStartsBefore")?.as_u64()? == 0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan<'a> {
    AsUsual,
    LeaveUnloaded,
    Reopen(&'a str),
}

fn plan<'a>(
    note: GuardNote,
    tried: Option<&str>,
    newest: Option<&'a str>,
    session_saved: bool,
) -> Plan<'a> {
    let Some(newest) = newest.filter(|_| !note.settled_before) else {
        return Plan::AsUsual;
    };
    match tried {
        Some(tried) if note.set_aside || tried != newest => Plan::AsUsual,
        Some(_) if session_saved => Plan::LeaveUnloaded,
        None if session_saved => Plan::AsUsual,
        _ => Plan::Reopen(newest),
    }
}

fn is_stamp(name: &str) -> bool {
    let bytes = name.as_bytes();
    let shaped = bytes.len() == 15
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    let within = |at: usize, low: u8, high: u8| {
        let value = (bytes[at] - b'0') * 10 + (bytes[at + 1] - b'0');
        (low..=high).contains(&value)
    };
    shaped
        && within(4, 1, 12)
        && within(6, 1, 31)
        && within(9, 0, 23)
        && within(11, 0, 59)
        && within(13, 0, 59)
}

fn newest_set_aside(dir: &DataDir) -> Option<String> {
    let recovery = dir.root().join(RECOVERY_FOLDER);
    if !fs::symlink_metadata(&recovery).is_ok_and(|found| found.is_dir()) {
        return None;
    }
    fs::read_dir(&recovery)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_stamp(name))
        .filter(|name| fs::symlink_metadata(recovery.join(name).join(SESSION)).is_ok())
        .max()
}

fn read_up_to_the_limit(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(Limits::SESSION.max_bytes as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn set_aside_session(dir: &DataDir, stamp: &str) -> Option<Vec<u8>> {
    let path = dir.root().join(RECOVERY_FOLDER).join(stamp).join(SESSION);
    fs::symlink_metadata(&path)
        .is_ok_and(|found| found.is_file())
        .then(|| read_up_to_the_limit(&path).unwrap_or_default())
}

fn tried(dir: &DataDir) -> Option<String> {
    match dir.read_json(TRIED, Limits::DOCUMENT) {
        Ok(None) => None,
        Ok(Some(doc)) => Some(doc["setAside"].as_str().unwrap_or_default().to_owned()),
        Err(_) => Some(String::new()),
    }
}

fn reopen(dir: &DataDir, stamp: &str) -> Result<bool, PersistError> {
    let Some(session) = set_aside_session(dir, stamp) else {
        return Ok(false);
    };
    dir.write_atomic(TRIED, json!({ "setAside": stamp }).to_string().as_bytes())?;
    SessionFiles::new(dir.clone(), SESSION.to_owned())
        .write_session(&String::from_utf8(session).unwrap_or_default(), now_ms())
}

fn forget_the_try(dir: &DataDir) -> Result<(), PersistError> {
    if dir.exists(TRIED) {
        dir.remove(TRIED)?;
    }
    Ok(())
}

fn forget_if_settled(dir: &DataDir) -> Result<(), PersistError> {
    match dir.read(UNFINISHED_STARTS, 16)? {
        Some(count) if count.trim_ascii() == b"0" => forget_the_try(dir),
        _ => Ok(()),
    }
}

fn forget_later(dir: DataDir, wait: Duration) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("ardia-launch-settled".into())
        .spawn(ardia_platform::scheduling::background(move || {
            std::thread::sleep(wait);
            let _ = forget_if_settled(&dir);
        }))
}

fn prepare(dir: &DataDir, note: GuardNote) -> Result<bool, PersistError> {
    if note.settled_before {
        return forget_the_try(dir).map(|()| false);
    }
    let newest = newest_set_aside(dir);
    let tried = tried(dir);
    match plan(
        note,
        tried.as_deref(),
        newest.as_deref(),
        dir.exists(SESSION),
    ) {
        Plan::AsUsual => Ok(false),
        Plan::LeaveUnloaded => Ok(true),
        Plan::Reopen(stamp) => reopen(dir, stamp),
    }
}

pub struct Opened {
    pub store: BrowserStore,
    pub report: LoadReport,
    pub tabs_unloaded: bool,
    pub problem: Option<PersistError>,
}

pub fn open(dir: DataDir, options: LoadOptions, note: Option<GuardNote>) -> io::Result<Opened> {
    let prepared = note.map_or(Ok(false), |note| prepare(&dir, note));
    let tabs_unloaded = matches!(prepared, Ok(true));
    let problem = prepared.err();
    if note.is_some() && dir.exists(TRIED) {
        let _ = forget_later(dir.clone(), GUARD_HAS_SETTLED_AFTER);
    }
    if !tabs_unloaded {
        let (store, report) = BrowserStore::open(dir, options)?;
        return Ok(Opened {
            store,
            report,
            tabs_unloaded,
            problem,
        });
    }
    let (as_chosen, _, _) = load_state(&dir, options, now_ms());
    let (store, report) = BrowserStore::open(
        dir,
        LoadOptions {
            restore_tabs_unloaded: Some(true),
            ..options
        },
    )?;
    store.edit(|opened| {
        let mut state = opened.clone();
        Arc::make_mut(&mut state.settings).restore_tabs_unloaded =
            as_chosen.settings.restore_tabs_unloaded;
        Some((state, ()))
    });
    Ok(Opened {
        store,
        report,
        tabs_unloaded,
        problem,
    })
}

#[cfg(test)]
mod tests;
