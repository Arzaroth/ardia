use std::ffi::{CStr, CString};
use std::os::fd::{BorrowedFd, RawFd};
use std::time::Duration;

use crate::plugins::os_fs::Published;

pub(crate) mod process {
    pub use super::{live_since as process_live_since, start_token as process_start_token};
}

pub use crate::plugins::os_fs::unix::is_reparse;
pub(crate) use crate::plugins::os_fs::unix::pointer;

fn running(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (read == size && info.pbi_status != libc::SZOMB).then_some(info)
}

pub fn live_since(pid: u32, written_secs: u64) -> bool {
    running(pid).is_some_and(|info| {
        info.pbi_start_tvsec <= written_secs.saturating_add(crate::plugins::os_fs::START_SLACK_SECS)
    })
}

pub fn start_token(pid: u32) -> Option<String> {
    running(pid).map(|info| format!("{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec))
}

const RETIRED_LINK_REMOVAL: &str = "retired plugin link removal";
const LOOKUP_GRACE: Duration = Duration::from_secs(1);

pub(crate) fn discard_staged(dir: BorrowedFd<'_>, staged: &str) {
    let Ok(dir) = dir.try_clone_to_owned() else {
        log::debug!("the retired link {staged} stays: its folder couldn't be kept open");
        return;
    };
    let staged = staged.to_owned();
    crate::counted::schedule_under(RETIRED_LINK_REMOVAL, LOOKUP_GRACE, move || {
        let _ = ardia_fs::atomic::unlink_at(&dir, &staged);
    });
}

pub(crate) fn publish_staged(dir: RawFd, staged: &CStr, name: &str) -> Published {
    let Ok(name) = CString::new(name) else {
        return Published::Failed;
    };
    let exchanged =
        unsafe { libc::renameatx_np(dir, staged.as_ptr(), dir, name.as_ptr(), libc::RENAME_SWAP) }
            == 0;
    if exchanged {
        return Published::Exchanged;
    }
    let unsupported = std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOTSUP);
    if unsupported && unsafe { libc::renameat(dir, staged.as_ptr(), dir, name.as_ptr()) } == 0 {
        Published::Replaced
    } else {
        Published::Failed
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::{LOOKUP_GRACE, pointer};

    fn retired(folder: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| !path.ends_with("current"))
            .collect()
    }

    #[test]
    fn a_swapped_out_link_stays_until_running_lookups_are_done() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        assert!(pointer::swap(folder, "current", "1.0.0"));
        let started = Instant::now();
        assert!(pointer::swap(folder, "current", "2.0.0"));
        assert_eq!(pointer::read(folder, "current").as_deref(), Some("2.0.0"));
        let kept: Vec<_> = retired(folder)
            .iter()
            .filter_map(|link| std::fs::read_link(link).ok())
            .collect();
        if started.elapsed() < LOOKUP_GRACE {
            assert_eq!(kept, [PathBuf::from("1.0.0")]);
        }
        let deadline = started + Duration::from_secs(30);
        while !retired(folder).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(retired(folder), Vec::<PathBuf>::new());
        assert!(started.elapsed() >= LOOKUP_GRACE);
    }
}
