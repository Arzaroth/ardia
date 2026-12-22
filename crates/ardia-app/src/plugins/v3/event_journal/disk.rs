use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use ardia_state::{BrowserState, ProfileId};
use parking_lot::Mutex;

use super::{EventJournal, Inner, drop_addresses, prepare_rewrite_journal};
use crate::plugins::v3::host::storage::{set_private_dir, set_private_file, wipe_profile_storage};
use crate::plugins::v3::journal_mark::{self, Earlier, JournalMark};

#[derive(Default)]
struct DiskWriter {
    path: Option<PathBuf>,
    file: Option<std::fs::File>,
}

impl DiskWriter {
    fn reset(&mut self) {
        self.file = None;
        self.path = None;
    }

    fn append(&mut self, path: &Path, lines: &[String]) {
        if self.path.as_deref() != Some(path) || self.file.is_none() {
            self.reset();
            if let Some(parent) = path.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    return;
                }
                set_private_dir(parent);
            }
            let Ok(file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            else {
                return;
            };
            set_private_file(path);
            self.path = Some(path.to_path_buf());
            self.file = Some(file);
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        for line in lines {
            if writeln!(file, "{line}").is_err() {
                self.reset();
                return;
            }
        }
    }
}

pub(super) enum DiskOp {
    Append {
        path: PathBuf,
        lines: Vec<String>,
    },
    Rewrite {
        path: PathBuf,
        lines: std::vec::IntoIter<String>,
        for_purge: bool,
    },
    WipeProfile {
        data_dir: PathBuf,
        profile: String,
    },
    ForgetMarks(Vec<PathBuf>),
    Settle(u64),
    Flush(mpsc::Sender<()>),
}

#[derive(Clone, Default)]
pub(super) struct Disk {
    pub(super) rewrite_dirty: Arc<AtomicBool>,
    purge_unsynced: Arc<Mutex<Option<PathBuf>>>,
    pub(super) pending_wipes: Arc<Mutex<Vec<(PathBuf, String)>>>,
    pub(super) mark: Option<Arc<JournalMark>>,
}

impl Disk {
    pub(super) fn with_mark(mark: Option<Arc<JournalMark>>) -> Disk {
        Disk {
            mark,
            ..Disk::default()
        }
    }

    fn deletions_landed(&self) -> bool {
        !self.rewrite_dirty.load(Ordering::Acquire)
            && self.purge_synced()
            && self.pending_wipes.lock().is_empty()
    }

    fn purge_synced(&self) -> bool {
        let mut unsynced = self.purge_unsynced.lock();
        if let Some(path) = unsynced.as_ref()
            && ardia_fs::durable::sync_folder_again(path).is_ok()
        {
            *unsynced = None;
        }
        unsynced.is_none()
    }

    pub(super) fn queue(&self, inner: &mut Inner, op: DiskOp) {
        if inner.disk_tx.is_none() {
            let (tx, rx) = mpsc::channel::<DiskOp>();
            let disk = self.clone();
            if crate::counted::thread_under(
                "ardia-plugin-journal",
                crate::counted::token(),
                move || {
                    let mut writer = DiskWriter::default();
                    while let Ok(op) = rx.recv() {
                        run_disk_op(op, &disk, &mut writer);
                    }
                },
            )
            .is_ok()
            {
                inner.disk_tx = Some(tx);
            }
        }
        match inner.disk_tx.as_ref() {
            Some(tx) => {
                let _ = tx.send(op);
            }
            None => self.owe(op),
        }
    }

    fn owe(&self, op: DiskOp) {
        log::warn!(target: "ardia_app::plugins::v3", "the plugin journal couldn't start its writer, so it writes later");
        match op {
            DiskOp::Append { .. } | DiskOp::Rewrite { .. } => {
                self.rewrite_dirty.store(true, Ordering::Release);
            }
            DiskOp::WipeProfile { data_dir, profile } => {
                self.owe_wipe(data_dir, profile);
            }
            DiskOp::ForgetMarks(_) | DiskOp::Settle(_) | DiskOp::Flush(_) => {}
        }
    }

    fn owe_wipe(&self, data_dir: PathBuf, profile: String) {
        let item = (data_dir, profile);
        let mut pending = self.pending_wipes.lock();
        if !pending.contains(&item) {
            pending.push(item);
        }
    }
}

fn retry_pending_wipes(pending_wipes: &Mutex<Vec<(PathBuf, String)>>) {
    let queued = {
        let mut guard = pending_wipes.lock();
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard)
    };
    let mut remaining = Vec::new();
    for (data_dir, profile) in queued {
        let (_, complete) = wipe_profile_storage(&data_dir, &profile);
        if !complete {
            remaining.push((data_dir, profile));
        }
    }
    if !remaining.is_empty() {
        let mut guard = pending_wipes.lock();
        for item in remaining {
            if !guard.contains(&item) {
                guard.push(item);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saved {
    Synced,
    Unsynced,
    Refused,
}

fn save_whole(path: &Path, bytes: &[u8]) -> Saved {
    let options = ardia_fs::durable::Options::PLAIN.private();
    if ardia_fs::durable::replace_durably(path, bytes, options).is_ok() {
        Saved::Synced
    } else if std::fs::read(path).is_ok_and(|now| now == bytes) {
        Saved::Unsynced
    } else {
        Saved::Refused
    }
}

fn run_disk_op(op: DiskOp, disk: &Disk, writer: &mut DiskWriter) {
    retry_pending_wipes(&disk.pending_wipes);
    match op {
        DiskOp::Append { path, lines } => {
            writer.append(&path, &lines);
        }
        DiskOp::Rewrite {
            path,
            lines,
            for_purge,
        } => {
            writer.reset();
            let mut saved = Saved::Refused;
            if let Some(parent) = path.parent()
                && std::fs::create_dir_all(parent).is_ok()
            {
                set_private_dir(parent);
                let mut text = String::new();
                for line in lines {
                    text.push_str(&line);
                    text.push('\n');
                }
                saved = save_whole(&path, text.as_bytes());
            }
            disk.rewrite_dirty
                .store(saved == Saved::Refused, Ordering::Release);
            if for_purge || saved == Saved::Synced {
                *disk.purge_unsynced.lock() = (saved == Saved::Unsynced).then(|| path.clone());
            }
            if saved == Saved::Refused && for_purge {
                let _ = std::fs::remove_file(&path);
            }
        }
        DiskOp::WipeProfile { data_dir, profile } => {
            let (_, complete) = wipe_profile_storage(&data_dir, &profile);
            if !complete {
                disk.owe_wipe(data_dir, profile);
            }
        }
        DiskOp::ForgetMarks(files) => {
            if disk.deletions_landed() {
                journal_mark::remove(&files);
            }
        }
        DiskOp::Settle(deletion) => {
            if disk.deletions_landed()
                && let Some(mark) = &disk.mark
            {
                mark.finished(deletion);
            }
        }
        DiskOp::Flush(done) => {
            let _ = done.send(());
        }
    }
}

impl EventJournal {
    pub fn settle_mark(&self, data_dir: &Path, state: &BrowserState) {
        let Some(mark) = &self.disk.mark else {
            return;
        };
        let mut inner = self.inner.lock();
        if let Some(deletion) = mark.owed()
            && inner.covered == deletion
        {
            self.wipe_missing(&mut inner, mark.deleted_profiles(), data_dir, state);
            self.queue(&mut inner, DiskOp::Settle(deletion));
        }
    }

    pub fn open_at_launch(
        data_dir: &Path,
        persist: bool,
        mark: Option<Arc<JournalMark>>,
        state: Option<&BrowserState>,
    ) -> Self {
        let own = mark.as_ref().map(|mark| mark.file().to_path_buf());
        let journal = Self::open_marked(data_dir, persist, mark);
        if persist {
            journal.finish_earlier(Earlier::read(data_dir, own.as_deref()), data_dir, state);
        }
        journal
    }

    pub(super) fn empty_of_addresses(&self, inner: &mut Inner) {
        drop_addresses(inner);
        if let Some(rewrite) = prepare_rewrite_journal(inner, true) {
            self.queue(inner, rewrite);
        }
    }

    fn wipe_missing(
        &self,
        inner: &mut Inner,
        deleted: BTreeSet<String>,
        data_dir: &Path,
        state: &BrowserState,
    ) {
        for profile in deleted {
            if !state
                .profiles
                .contains_key(&ProfileId::new(profile.as_str()))
            {
                let data_dir = data_dir.to_path_buf();
                self.queue(inner, DiskOp::WipeProfile { data_dir, profile });
            }
        }
    }

    fn finish_earlier(&self, earlier: Earlier, data_dir: &Path, state: Option<&BrowserState>) {
        let mut inner = self.inner.lock();
        if earlier.mark.empty_journal {
            self.empty_of_addresses(&mut inner);
        }
        let Some(state) = state else {
            return;
        };
        self.wipe_missing(&mut inner, earlier.mark.deleted_profiles, data_dir, state);
        if !earlier.files.is_empty() {
            self.queue(&mut inner, DiskOp::ForgetMarks(earlier.files));
        }
    }
}
