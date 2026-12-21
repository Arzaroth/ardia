use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::native_crash::minidump::tests::Crash;

fn write(database: &Path, name: &str, bytes: &[u8], at_ms: u64) {
    let path = database.join(name);
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(&path, bytes).expect("dump");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(UNIX_EPOCH + Duration::from_millis(at_ms)))
        .expect("time");
}

fn helper() -> Vec<u8> {
    Crash::of("renderer").bytes()
}

fn times(scan: &Scan) -> Vec<f64> {
    scan.reports.iter().map(|report| report.file_time).collect()
}

fn every_scan(database: &Path) -> Vec<Scan> {
    let mut progress = Progress::default();
    let mut scans = Vec::new();
    loop {
        let scan = read_after(database, 0, &progress);
        if scan.progress == progress {
            return scans;
        }
        progress = scan.progress.clone();
        scans.push(scan);
    }
}

#[test]
fn only_new_dumps_are_read_and_the_newest_five_of_each_kind_kept() {
    let dir = tempfile::tempdir().expect("dir");
    for n in 0..8 {
        write(
            dir.path(),
            &format!("pending/{n}.dmp"),
            &helper(),
            2_000 + n,
        );
    }
    let browser = Crash::windows().bytes();
    write(dir.path(), "reports/old.dmp", &browser, 1_000);
    write(dir.path(), "reports/new.dmp", &browser, 3_000);
    write(dir.path(), "reports/new.meta", b"x", 4_000);
    let scan = read_after(dir.path(), 1_000, &Progress::default());
    assert_eq!(
        times(&scan),
        [2_003.0, 2_004.0, 2_005.0, 2_006.0, 2_007.0, 3_000.0]
    );
    assert!(
        read_after(dir.path(), 1_000, &scan.progress)
            .reports
            .is_empty()
    );
    assert!(
        read_after(dir.path(), 3_000, &Progress::default())
            .reports
            .is_empty()
    );
}

#[test]
fn malformed_dumps_and_helper_crashes_never_hide_a_browser_crash() {
    let mut cut = Crash::linux().bytes();
    cut.truncate(200);
    for in_front in [vec![7; 64], cut, helper()] {
        let dir = tempfile::tempdir().expect("dir");
        write(
            dir.path(),
            "pending/browser.dmp",
            &Crash::linux().bytes(),
            1_000,
        );
        for n in 1..=20 {
            write(
                dir.path(),
                &format!("pending/{n}.dmp"),
                &in_front,
                1_000 + n,
            );
        }
        let scan = read_after(dir.path(), 0, &Progress::default());
        let browsers = scan.reports.iter().filter(|r| r.process == "browser");
        assert_eq!(browsers.count(), 1);
        assert_eq!(scan.progress.written_ms, 1_020);
    }
}

#[test]
fn a_crash_on_either_side_of_a_full_scan_is_sent_exactly_once() {
    let count = MAX_DUMPS as u64;
    for crash_at in [0, count - 1, count, count + 40] {
        let dir = tempfile::tempdir().expect("dir");
        for n in (0..count + 41).filter(|n| *n != crash_at) {
            write(
                dir.path(),
                &format!("pending/{n:04}.dmp"),
                &[7; 8],
                1_000 + n,
            );
        }
        let name = format!("pending/{crash_at:04}.dmp");
        write(dir.path(), &name, &Crash::linux().bytes(), 1_000 + crash_at);
        let scans = every_scan(dir.path());
        assert_eq!(scans.len(), 2);
        let sent: usize = scans.iter().map(|scan| scan.reports.len()).sum();
        assert_eq!(sent, 1, "crash at {crash_at}");
    }
}

#[test]
fn dumps_written_in_the_same_millisecond_survive_a_full_scan() {
    let dir = tempfile::tempdir().expect("dir");
    for n in 0..MAX_DUMPS {
        write(dir.path(), &format!("pending/a{n:04}.dmp"), &[7; 8], 1_000);
    }
    write(dir.path(), "pending/b.dmp", &Crash::linux().bytes(), 1_000);
    let scans = every_scan(dir.path());
    let sent: usize = scans.iter().map(|scan| scan.reports.len()).sum();
    assert_eq!((scans.len(), sent), (2, 1));
}

#[test]
fn remembered_folders_stay_few_and_the_current_one_always_stays() {
    let mut folders = Map::new();
    for n in 0..20 {
        let folder = PathBuf::from(format!("/profile/{n}"));
        let progress = Progress {
            written_ms: 100 - n,
            name: String::new(),
        };
        folders = with_progress(folders, &folder, &progress);
        assert_eq!(folders[&folder_key(&folder)]["at"], 100 - n);
    }
    assert_eq!(folders.len(), MAX_FOLDERS);
}
