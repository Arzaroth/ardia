use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, SyncSender};
use std::time::Duration;

use serde_json::Value;

pub const PREFS_FLUSH_AT_QUIT: Duration = Duration::from_secs(2);
const PREFS_FLUSH_WAIT: Duration = Duration::from_secs(5);
const PREFS_RETRY_AFTER: Duration = Duration::from_secs(1);
const PREFS_RETRY_WHILE_FLUSHING: Duration = Duration::from_millis(50);
const MAX_PREFS_BYTES: u64 = 64 * 1024;

type SavedPrefs = serde_json::Map<String, Value>;

enum PrefWrite {
    Save(SavedPrefs),
    Flush(SyncSender<()>),
}

pub struct Prefs {
    values: SavedPrefs,
    writer: Option<Sender<PrefWrite>>,
    unread: bool,
    given_up: Arc<AtomicBool>,
}

fn read_prefs(path: &Path) -> std::io::Result<SavedPrefs> {
    let read =
        ardia_fs::durable::read_recovering(path, MAX_PREFS_BYTES, crate::state_files::json_object)?;
    Ok(read
        .bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default())
}

struct PrefsFile {
    path: PathBuf,
    unread: bool,
    recovered: SavedPrefs,
    given_up: Arc<AtomicBool>,
}

impl PrefsFile {
    fn save(&mut self, changed: &SavedPrefs) -> std::io::Result<()> {
        if self.unread {
            self.recovered = read_prefs(&self.path)?;
            self.unread = false;
        }
        if self.given_up.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let mut values = self.recovered.clone();
        values.extend(changed.clone());
        ardia_fs::durable::replace(
            &self.path,
            Value::Object(values).to_string().as_bytes(),
            ardia_fs::durable::Options::PLAIN,
        )
    }
}

impl Prefs {
    pub fn open(path: Option<PathBuf>) -> Prefs {
        let read = path
            .as_deref()
            .map_or_else(|| Ok(SavedPrefs::new()), read_prefs);
        if let Err(problem) = &read {
            log::warn!("[updater] couldn't read the update settings: {problem}");
        }
        let unread = read.is_err();
        let given_up = Arc::new(AtomicBool::new(false));
        let writer = path.and_then(|path| {
            let mut file = PrefsFile {
                path,
                unread,
                recovered: SavedPrefs::new(),
                given_up: given_up.clone(),
            };
            spawn_writer(move |changed| file.save(changed), given_up.clone())
        });
        Prefs {
            values: read.unwrap_or_default(),
            writer,
            unread,
            given_up,
        }
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.values.get(key)? {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }

    pub fn is_unread(&self) -> bool {
        self.unread
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        self.values.get(key)?.as_bool()
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if self.values.get(key) == Some(&value) {
            return;
        }
        self.values.insert(key.to_owned(), value);
        if let Some(writer) = &self.writer {
            writer.send(PrefWrite::Save(self.values.clone())).ok();
        }
    }

    pub fn flush(&self) -> bool {
        self.flush_within(PREFS_FLUSH_WAIT)
    }

    pub fn flush_within(&self, wait_at_most: Duration) -> bool {
        let Some(writer) = &self.writer else {
            return true;
        };
        let (done, wait) = std::sync::mpsc::sync_channel(1);
        writer.send(PrefWrite::Flush(done)).is_ok() && wait.recv_timeout(wait_at_most).is_ok()
    }

    pub fn finish_within(&self, wait_at_most: Duration) -> bool {
        let saved = self.flush_within(wait_at_most);
        self.given_up.store(true, Ordering::Release);
        saved
    }
}

fn spawn_writer(
    mut save: impl FnMut(&SavedPrefs) -> std::io::Result<()> + Send + 'static,
    given_up: Arc<AtomicBool>,
) -> Option<Sender<PrefWrite>> {
    let (writer, writes) = std::sync::mpsc::channel::<PrefWrite>();
    let started =
        crate::counted::utility_under("update-settings", crate::counted::token(), move || {
            let mut owed: Option<SavedPrefs> = None;
            let mut flushes: Vec<SyncSender<()>> = Vec::new();
            let mut warned = false;
            loop {
                let next = if owed.is_none() {
                    writes.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else if flushes.is_empty() {
                    writes.recv_timeout(PREFS_RETRY_AFTER)
                } else {
                    writes.recv_timeout(PREFS_RETRY_WHILE_FLUSHING)
                };
                if matches!(next, Err(RecvTimeoutError::Disconnected))
                    || given_up.load(Ordering::Acquire)
                {
                    return;
                }
                for write in next.into_iter().chain(writes.try_iter()) {
                    match write {
                        PrefWrite::Save(values) => owed = Some(values),
                        PrefWrite::Flush(done) => flushes.push(done),
                    }
                }
                match owed.as_ref().map(&mut save) {
                    Some(Err(problem)) => {
                        if !std::mem::replace(&mut warned, true) {
                            log::warn!("[updater] the update settings aren't saved yet: {problem}");
                        }
                    }
                    Some(Ok(())) | None => {
                        owed = None;
                        warned = false;
                        for done in flushes.drain(..) {
                            done.send(()).ok();
                        }
                    }
                }
            }
        });
    match started {
        Ok(()) => Some(writer),
        Err(problem) => {
            log::warn!("[updater] the update settings can't be saved: {problem}");
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod unreadable {
    #[cfg(windows)]
    use std::fs::{File, OpenOptions};
    use std::path::Path;

    #[cfg(windows)]
    pub(crate) fn hold_unreadable(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE;
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_DELETE)
            .open(path)
            .unwrap()
    }

    #[cfg(windows)]
    pub(crate) fn let_read(held: File, _path: &Path) {
        drop(held);
    }

    #[cfg(unix)]
    pub(crate) fn hold_unreadable(path: &Path) -> std::fs::Permissions {
        use std::os::unix::fs::PermissionsExt;
        let readable = std::fs::metadata(path).unwrap().permissions();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        readable
    }

    #[cfg(unix)]
    pub(crate) fn let_read(readable: std::fs::Permissions, path: &Path) {
        std::fs::set_permissions(path, readable).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use parking_lot::Mutex;

    use super::super::PREFS_FILE;
    use super::unreadable::{hold_unreadable, let_read};
    use super::*;

    #[test]
    fn update_settings_are_written_off_the_caller_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        let mut prefs = Prefs::open(Some(path.clone()));
        assert_eq!(prefs.string("ACUpdateChannel"), None);
        for step in 0..50 {
            prefs.set("ACUpdateLastCheckMs", Value::from(step));
        }
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        prefs.set("SUEnableAutomaticChecks", Value::from(false));
        assert!(
            prefs.flush(),
            "every queued setting is saved before the flush returns"
        );
        let reopened = Prefs::open(Some(path.clone()));
        assert_eq!(
            reopened.string("ACUpdateChannel").as_deref(),
            Some("nightly")
        );
        assert_eq!(reopened.flag("SUEnableAutomaticChecks"), Some(false));
        assert_eq!(
            reopened.string("ACUpdateLastCheckMs").as_deref(),
            Some("49"),
            "the last write wins"
        );
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            left,
            vec![std::ffi::OsString::from(PREFS_FILE)],
            "no staging file is left behind"
        );
        std::fs::write(&path, b"[1, 2]").unwrap();
        assert_eq!(Prefs::open(Some(path)).string("ACUpdateChannel"), None);
    }

    #[test]
    fn a_backlog_of_update_settings_is_saved_once_as_its_newest_snapshot() {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let saved = Arc::new(Mutex::new(Vec::<Value>::new()));
        let given_up = Arc::new(AtomicBool::new(false));
        let seen = saved.clone();
        let mut prefs = Prefs {
            values: serde_json::Map::new(),
            writer: spawn_writer(
                move |values| {
                    seen.lock().push(Value::Object(values.clone()));
                    entered_tx.send(()).ok();
                    release_rx.recv().ok();
                    Ok(())
                },
                given_up.clone(),
            ),
            unread: false,
            given_up,
        };
        prefs.set("ACUpdateLastCheckMs", Value::from(0));
        entered_rx.recv().unwrap();
        for step in 1..50 {
            prefs.set("ACUpdateLastCheckMs", Value::from(step));
        }
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        assert!(prefs.flush_within(Duration::from_secs(60)));
        let saved = saved.lock();
        assert_eq!(
            saved.len(),
            2,
            "the writes queued behind a slow save collapse into one"
        );
        assert_eq!(
            saved[1],
            serde_json::json!({"ACUpdateLastCheckMs": 49, "ACUpdateChannel": "nightly"}),
            "only the newest snapshot is written"
        );
    }

    #[test]
    fn a_channel_whose_save_is_refused_is_saved_once_the_file_can_be_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        let mut prefs = Prefs::open(Some(path.clone()));
        let refused = ardia_fs::durable::refuse_writes_to(&path);
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        assert!(
            !prefs.flush_within(Duration::from_millis(20)),
            "a refused save is never reported as saved"
        );
        drop(refused);
        assert!(prefs.flush());
        assert_eq!(
            Prefs::open(Some(path)).string("ACUpdateChannel").as_deref(),
            Some("nightly")
        );
    }

    #[test]
    fn a_save_never_writes_over_settings_it_cant_read_or_after_quitting_gave_up() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        let before = br#"{"ACUpdateChannel":"nightly"}"#;
        std::fs::write(&path, before).unwrap();
        let held = hold_unreadable(&path);
        let given_up = Arc::new(AtomicBool::new(false));
        let mut file = PrefsFile {
            path: path.clone(),
            unread: true,
            recovered: SavedPrefs::new(),
            given_up: given_up.clone(),
        };
        let changed = SavedPrefs::from_iter([("flag".to_owned(), Value::from(true))]);
        assert!(file.save(&changed).is_err());
        let_read(held, &path);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        given_up.store(true, Ordering::Release);
        assert!(file.save(&changed).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        given_up.store(false, Ordering::Release);
        file.save(&changed).unwrap();
        let saved = Prefs::open(Some(path));
        assert_eq!(saved.string("ACUpdateChannel").as_deref(), Some("nightly"));
        assert_eq!(saved.flag("flag"), Some(true));
    }

    #[test]
    fn settings_that_couldnt_be_read_at_launch_are_never_replaced_by_the_next_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        std::fs::write(
            &path,
            br#"{"ACUpdateChannel": "nightly", "ACUpdateLastCheckMs": 1}"#,
        )
        .unwrap();
        let held = hold_unreadable(&path);
        let mut prefs = Prefs::open(Some(path.clone()));
        prefs.set("ACUpdateLastCheckMs", Value::from(2));
        assert!(
            !prefs.flush_within(Duration::from_millis(20)),
            "a change that waits for the file is never reported as saved"
        );
        let_read(held, &path);
        assert!(prefs.flush());
        let reopened = Prefs::open(Some(path));
        assert_eq!(
            reopened.string("ACUpdateChannel").as_deref(),
            Some("nightly")
        );
        assert_eq!(reopened.string("ACUpdateLastCheckMs").as_deref(), Some("2"));
    }
}
