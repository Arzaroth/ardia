use super::windows_login::{
    windows_run_command, windows_run_value_matches, windows_startup_approved_disabled,
};
use super::*;
use crate::platform::linux_login::{
    linux_autostart_dir, linux_escape_exec, linux_is_flatpak, linux_login_executable,
    linux_parse_exec_executable,
};
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;

#[test]
fn login_item_is_isolated_for_scratch_and_custom_data_dir_instances() {
    assert!(!login_item_isolated(false, None));
    assert!(!login_item_isolated(false, Some(OsStr::new(""))));
    assert!(login_item_isolated(true, None));
    assert!(login_item_isolated(
        false,
        Some(OsStr::new("/tmp/ardia-scratch"))
    ));
    assert!(login_item_isolated(
        true,
        Some(OsStr::new("/tmp/ardia-scratch"))
    ));
}

#[test]
fn linux_autostart_dir_prefers_absolute_xdg_config_home_then_home() {
    assert_eq!(
        linux_autostart_dir(
            Some(OsStr::new("/custom/config")),
            Some(OsStr::new("/home/alice")),
        ),
        Some(PathBuf::from("/custom/config").join("autostart"))
    );
    assert_eq!(
        linux_autostart_dir(
            Some(OsStr::new("relative/config")),
            Some(OsStr::new("/home/alice")),
        ),
        Some(
            PathBuf::from("/home/alice")
                .join(".config")
                .join("autostart")
        )
    );
    assert_eq!(
        linux_autostart_dir(Some(OsStr::new("")), Some(OsStr::new("/home/alice"))),
        Some(
            PathBuf::from("/home/alice")
                .join(".config")
                .join("autostart")
        )
    );
    assert_eq!(
        linux_autostart_dir(None, Some(OsStr::new("relative-home"))),
        None
    );
    assert_eq!(linux_autostart_dir(None, None), None);
}

#[test]
fn linux_escape_exec_quotes_special_chars_and_rejects_control_or_relative_paths() {
    assert_eq!(
        linux_escape_exec("/usr/bin/ardia").as_deref(),
        Some("/usr/bin/ardia")
    );
    assert_eq!(
        linux_escape_exec("/opt/My Ardia/ardia").as_deref(),
        Some("\"/opt/My Ardia/ardia\"")
    );
    assert_eq!(
        linux_escape_exec("/opt/100%/ardia").as_deref(),
        Some("/opt/100%%/ardia")
    );
    assert_eq!(
        linux_escape_exec(r#"/opt/a"b$c`d\e/ardia"#).as_deref(),
        Some(r#""/opt/a\\"b\\$c\\`d\\\\e/ardia""#)
    );
    for invalid in [
        "",
        "relative/ardia",
        "/opt/a=b/ardia",
        "/usr/bin/ardia=1",
        "/usr/bin/ardia\nHidden=false",
        "/usr/bin/ardia\rExec=evil",
        "/usr/bin/ardia\0bad",
        "/usr/bin/ardia\tbad",
        "/usr/bin/ardia\x7fbad",
    ] {
        assert_eq!(linux_escape_exec(invalid), None, "{invalid:?}");
    }
}

#[test]
fn linux_flatpak_detection_checks_env_and_marker() {
    assert!(!linux_is_flatpak(None, false));
    assert!(!linux_is_flatpak(Some(OsStr::new("")), false));
    assert!(linux_is_flatpak(Some(OsStr::new("dev.ardia.Ardia")), false));
    assert!(linux_is_flatpak(None, true));
    assert!(linux_is_flatpak(Some(OsStr::new("dev.ardia.Ardia")), true));
}

#[test]
fn linux_login_executable_prefers_appimage_then_launcher_then_current_exe() {
    let root = tempfile::tempdir().expect("tempdir");
    let bin = root.path().join("ardia");
    let launcher = root.path().join("ardia-launch");
    std::fs::write(&bin, "binary").expect("write bin");
    std::fs::write(&launcher, "#!/bin/sh\n").expect("write launcher");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o644))
            .expect("chmod non-exec");
        assert_eq!(linux_login_executable(None, Some(&bin)), Some(bin.clone()));
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755))
            .expect("chmod exec");
    }

    assert_eq!(
        linux_login_executable(
            Some(OsStr::new("/home/alice/Applications/Ardia.AppImage")),
            Some(&bin),
        ),
        Some(PathBuf::from("/home/alice/Applications/Ardia.AppImage"))
    );
    assert_eq!(
        linux_login_executable(Some(OsStr::new("relative.AppImage")), Some(&bin)),
        Some(launcher.clone())
    );
    assert_eq!(
        linux_login_executable(Some(OsStr::new("")), Some(&bin)),
        Some(launcher.clone())
    );
    assert_eq!(linux_login_executable(None, Some(&bin)), Some(launcher));

    let standalone_dir = root.path().join("standalone");
    std::fs::create_dir_all(&standalone_dir).expect("mkdir");
    let standalone = standalone_dir.join("ardia");
    assert_eq!(
        linux_login_executable(None, Some(&standalone)),
        Some(standalone)
    );
    assert_eq!(linux_login_executable(None, None), None);
}

#[test]
fn linux_parse_exec_executable_round_trips_and_rejects_malformed_values() {
    for path in [
        "/usr/bin/ardia",
        "/opt/My Ardia/ardia",
        "/opt/100%/ardia",
        r#"/opt/a"b$c`d\e/ardia"#,
        "/opt/a'b/ardia",
    ] {
        let escaped = linux_escape_exec(path).expect("escape");
        assert_eq!(
            linux_parse_exec_executable(&escaped).as_deref(),
            Some(path),
            "{path:?} -> {escaped:?}"
        );
    }
    assert_eq!(
        linux_parse_exec_executable("/usr/bin/ardia %U").as_deref(),
        Some("/usr/bin/ardia")
    );
    for invalid in [
        "",
        "ardia",
        "/usr/bin/ardia --other",
        "\"/opt/Ardia/ardia\"extra",
        "\"/opt/Ardia/ardia",
        "/opt/100%/ardia",
        "/opt/a=b/ardia",
        r"/opt/bad\x/ardia",
    ] {
        assert_eq!(linux_parse_exec_executable(invalid), None, "{invalid:?}");
    }
}

#[cfg(unix)]
#[test]
fn linux_autostart_round_trips_atomically_and_honors_hidden_and_disable() {
    use crate::platform::linux_login::{
        LINUX_AUTOSTART_FILE, linux_login_item_in, linux_set_open_at_login_in,
    };
    use std::path::Path;

    let root = tempfile::tempdir().expect("tempdir");
    let autostart = root.path().join("autostart");
    let bin_dir = root.path().join("Ardia Browser");
    std::fs::create_dir_all(&bin_dir).expect("mkdir bin_dir");
    let exe_path = bin_dir.join("ardia");
    std::fs::write(&exe_path, "#!/bin/sh\n").expect("write exe");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod exe");
    }
    let exe = exe_path.as_path();
    let expected_exec = format!(
        "Exec={}\n",
        linux_escape_exec(exe.to_str().expect("utf8 exe")).expect("escape exe")
    );

    assert_eq!(
        linux_login_item_in(&autostart, exe),
        LoginItem::NotRegistered
    );
    assert!(linux_set_open_at_login_in(&autostart, exe, false));

    assert!(linux_set_open_at_login_in(&autostart, exe, true));
    assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);
    assert!(linux_set_open_at_login_in(&autostart, exe, true));
    assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);
    assert_eq!(
        linux_login_item_in(&autostart, Path::new("/opt/Other Browser/ardia")),
        LoginItem::NotRegistered
    );
    assert_eq!(
        linux_login_item_in(&autostart, Path::new("/opt/bad=path/ardia")),
        LoginItem::NotFound
    );

    let entry_path = autostart.join(LINUX_AUTOSTART_FILE);
    let text = std::fs::read_to_string(&entry_path).expect("desktop entry");
    assert!(text.contains("[Desktop Entry]\n"));
    assert!(text.contains("Type=Application\n"));
    assert!(text.contains("Name=Ardia\n"));
    assert!(text.contains(&expected_exec));
    assert!(text.contains("StartupNotify=false\n"));
    assert!(text.contains("X-GNOME-Autostart-enabled=true\n"));

    let entries: Vec<_> = std::fs::read_dir(&autostart)
        .expect("read_dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(entries, vec![OsStr::new(LINUX_AUTOSTART_FILE)]);

    std::fs::write(&entry_path, format!("{text}Hidden=true\n")).expect("write hidden");
    assert_eq!(
        linux_login_item_in(&autostart, exe),
        LoginItem::NotRegistered
    );

    std::fs::write(
        &entry_path,
        text.replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false",
        ),
    )
    .expect("write gnome disabled");
    assert_eq!(
        linux_login_item_in(&autostart, exe),
        LoginItem::NotRegistered
    );

    std::fs::write(
        &entry_path,
        text.replace(
            &expected_exec,
            "Exec=/tmp/.mount_stale/usr/lib/ardia/ardia\n",
        ),
    )
    .expect("write stale exec");
    assert_eq!(
        linux_login_item_in(&autostart, exe),
        LoginItem::NotRegistered
    );

    std::fs::write(
        &entry_path,
        text.replace(&expected_exec, "Exec=/usr/bin/unrelated-app\n"),
    )
    .expect("write unrelated exec");
    assert_eq!(
        linux_login_item_in(&autostart, exe),
        LoginItem::NotRegistered
    );

    std::fs::write(&entry_path, format!("{text}\n[Other Group]\nHidden=true\n"))
        .expect("write other group");
    assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);

    assert!(!linux_set_open_at_login_in(
        &autostart,
        Path::new("/bad\npath/ardia"),
        true,
    ));
    assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);

    assert!(linux_set_open_at_login_in(&autostart, exe, false));
    assert!(!entry_path.exists());
    assert_eq!(
        linux_login_item_in(&autostart, exe),
        LoginItem::NotRegistered
    );
    assert!(linux_set_open_at_login_in(&autostart, exe, false));

    let missing_appimage = root.path().join("Ardia.AppImage");
    std::fs::write(&missing_appimage, "#!/bin/sh\n").expect("write appimage");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o644))
            .expect("chmod non-exec appimage");
        assert!(!linux_set_open_at_login_in(
            &autostart,
            &missing_appimage,
            true
        ));
        std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o755))
            .expect("chmod exec appimage");
    }
    assert!(linux_set_open_at_login_in(
        &autostart,
        &missing_appimage,
        true
    ));
    assert_eq!(
        linux_login_item_in(&autostart, &missing_appimage),
        LoginItem::Enabled
    );
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o644))
            .expect("chmod non-exec after register");
        assert_eq!(
            linux_login_item_in(&autostart, &missing_appimage),
            LoginItem::NotRegistered
        );
        std::fs::set_permissions(&missing_appimage, std::fs::Permissions::from_mode(0o755))
            .expect("restore exec");
    }
    std::fs::remove_file(&missing_appimage).expect("delete appimage");
    assert_eq!(
        linux_login_item_in(&autostart, &missing_appimage),
        LoginItem::NotRegistered
    );
    assert!(!linux_set_open_at_login_in(
        &autostart,
        &missing_appimage,
        true
    ));
    assert!(linux_set_open_at_login_in(&autostart, exe, false));

    {
        use std::os::unix::fs::PermissionsExt;
        let target = root.path().join("outside-target");
        std::fs::write(&target, "untouched").expect("write target");
        std::os::unix::fs::symlink(&target, &entry_path).expect("symlink");
        assert!(linux_set_open_at_login_in(&autostart, exe, true));
        assert_eq!(
            std::fs::read_to_string(&target).expect("read target"),
            "untouched"
        );
        assert!(
            !std::fs::symlink_metadata(&entry_path)
                .expect("metadata")
                .file_type()
                .is_symlink()
        );
        assert_eq!(linux_login_item_in(&autostart, exe), LoginItem::Enabled);

        let real_bin = root.path().join("lib-ardia-launch");
        let link_bin = root.path().join("bin-ardia");
        std::fs::write(&real_bin, "#!/bin/sh\n").expect("write real bin");
        std::fs::set_permissions(&real_bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod real bin");
        std::os::unix::fs::symlink(&real_bin, &link_bin).expect("symlink bin");
        assert!(linux_set_open_at_login_in(&autostart, &link_bin, true));
        assert_eq!(
            linux_login_item_in(&autostart, &real_bin),
            LoginItem::Enabled
        );
    }
}

#[test]
fn windows_run_command_quotes_valid_paths_and_rejects_unsafe_paths() {
    assert_eq!(
        windows_run_command(r"C:\Program Files\Ardia\ardia.exe").as_deref(),
        Some(r#""C:\Program Files\Ardia\ardia.exe""#)
    );
    assert_eq!(
        windows_run_command(r"\\server\share\Ardia\ardia.exe").as_deref(),
        Some(r#""\\server\share\Ardia\ardia.exe""#)
    );
    assert_eq!(
        windows_run_command(r"\\?\C:\Program Files\Ardia\ardia.exe").as_deref(),
        Some(r#""\\?\C:\Program Files\Ardia\ardia.exe""#)
    );
    for invalid in [
        "",
        "ardia.exe",
        r"relative\ardia.exe",
        "C:ardia.exe",
        r"C:\Ardia\",
        r#"C:\Ardia"evil\ardia.exe"#,
        "C:\\Ardia\\ardia.exe\0",
        "C:\\Ardia\n\\ardia.exe",
        "C:\\Ardia\r\\ardia.exe",
        "C:\\Ardia\t\\ardia.exe",
        "C:\\Ardia\x7f\\ardia.exe",
        r"\\",
        r"\\server",
        r"\\server\",
    ] {
        assert_eq!(windows_run_command(invalid), None, "{invalid:?}");
    }
    let max_ascii = format!(r"C:\{}\a.exe", "a".repeat(249));
    let over_ascii = format!(r"C:\{}\a.exe", "a".repeat(250));
    assert_eq!(
        windows_run_command(&max_ascii).map(|cmd| cmd.encode_utf16().count()),
        Some(260)
    );
    assert_eq!(windows_run_command(&over_ascii), None);
    let max_surrogate = format!(r"C:\{}😀\a.exe", "a".repeat(247));
    let over_surrogate = format!(r"C:\{}😀\a.exe", "a".repeat(248));
    assert_eq!(
        windows_run_command(&max_surrogate).map(|cmd| cmd.encode_utf16().count()),
        Some(260)
    );
    assert_eq!(windows_run_command(&over_surrogate), None);
}

#[test]
fn windows_run_value_matching_handles_quoting_case_and_rejects_mismatches() {
    let exe = r"C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe";
    assert!(windows_run_value_matches(
        r#""C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe""#,
        exe,
    ));
    assert!(windows_run_value_matches(
        r#"  "c:\users\alice\appdata\local\programs\ardia\ardia.exe"  "#,
        exe,
    ));
    assert!(windows_run_value_matches(exe, exe));
    assert!(windows_run_value_matches(
        r#""\\?\C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe""#,
        exe,
    ));
    assert!(!windows_run_value_matches(
        r#""C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe" --other"#,
        exe,
    ));
    assert!(!windows_run_value_matches(
        r#""C:\Users\Alice\AppData\Local\Programs\Ardia\Ardia.exe"#,
        exe,
    ));
    assert!(!windows_run_value_matches(r#""C:\Other\Ardia.exe""#, exe,));
    assert!(!windows_run_value_matches(
        "\"C:\\Users\\Alice\\AppData\\Local\\Programs\\Ardia\\Ardia.exe\"\n",
        exe,
    ));
    assert!(!windows_run_value_matches(
        r#""relative\ardia.exe""#,
        r"relative\ardia.exe"
    ));
    let max_ascii = format!(r"C:\{}\a.exe", "a".repeat(249));
    assert!(windows_run_value_matches(
        &format!("\"{max_ascii}\""),
        &max_ascii
    ));
    assert!(!windows_run_value_matches(
        &format!(" \"{max_ascii}\" "),
        &max_ascii
    ));
    assert!(!windows_run_value_matches(
        &format!("\"\\\\?\\{max_ascii}\""),
        &max_ascii
    ));
    assert!(!windows_startup_approved_disabled(&[]));
    assert!(!windows_startup_approved_disabled(&[0x02, 0, 0, 0]));
    assert!(windows_startup_approved_disabled(&[0x03, 0, 0, 0]));
}

#[test]
fn login_status_maps_like_the_old_module() {
    assert_eq!(LoginItem::from_status(1), LoginItem::Enabled);
    assert_eq!(LoginItem::from_status(2), LoginItem::RequiresApproval);
    assert_eq!(LoginItem::from_status(3), LoginItem::NotFound);
    assert_eq!(LoginItem::from_status(0), LoginItem::NotRegistered);
    assert!(LoginItem::RequiresApproval.shown_on());
    assert!(!LoginItem::NotFound.shown_on());
}

fn wait_until(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    done()
}

static FIRST_PROBES: AtomicUsize = AtomicUsize::new(0);
static FIRST_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

fn first_probe() -> u8 {
    FIRST_PROBES.fetch_add(1, Ordering::SeqCst);
    7
}

#[test]
fn a_fresh_value_is_served_without_probing_again() {
    assert_eq!(FIRST_CACHE.get(first_probe, || {}), 7);
    assert_eq!(FIRST_CACHE.get(first_probe, || {}), 7);
    assert_eq!(FIRST_CACHE.get(first_probe, || {}), 7);
    assert_eq!(FIRST_PROBES.load(Ordering::SeqCst), 1);
}

static STALE_VALUE: AtomicUsize = AtomicUsize::new(1);
static STALE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::ZERO);

fn stale_probe() -> usize {
    STALE_VALUE.load(Ordering::SeqCst)
}

#[test]
fn a_stale_value_answers_at_once_and_refreshes_off_the_caller() {
    assert_eq!(STALE_CACHE.get(stale_probe, || {}), 1);
    STALE_VALUE.store(2, Ordering::SeqCst);
    let changed = std::sync::Arc::new(AtomicBool::new(false));
    let noted = std::sync::Arc::clone(&changed);
    assert_eq!(
        STALE_CACHE.get(stale_probe, move || noted.store(true, Ordering::SeqCst)),
        1
    );
    assert!(wait_until(|| changed.load(Ordering::SeqCst)));
    assert!(wait_until(|| !STALE_CACHE
        .refreshing
        .load(Ordering::SeqCst)));
    STALE_VALUE.store(2, Ordering::SeqCst);
    assert_eq!(STALE_CACHE.get(stale_probe, || {}), 2);
}

static WARM_PROBES: AtomicUsize = AtomicUsize::new(0);
static WARM_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

fn warm_probe() -> u8 {
    WARM_PROBES.fetch_add(1, Ordering::SeqCst);
    3
}

static RACE_VALUE: AtomicUsize = AtomicUsize::new(1);
static RACE_GATE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
static RACE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::ZERO);

static RACE_PROBING: AtomicBool = AtomicBool::new(false);

fn slow_probe() -> usize {
    let seen = RACE_VALUE.load(Ordering::SeqCst);
    RACE_PROBING.store(true, Ordering::SeqCst);
    drop(RACE_GATE.lock());
    seen
}

#[test]
fn a_refresh_that_started_before_forget_never_overwrites_the_newer_value() {
    assert_eq!(RACE_CACHE.get(slow_probe, || {}), 1);
    RACE_PROBING.store(false, Ordering::SeqCst);
    let gate = RACE_GATE.lock();
    assert_eq!(RACE_CACHE.get(slow_probe, || {}), 1);
    assert!(wait_until(|| RACE_PROBING.load(Ordering::SeqCst)));
    RACE_CACHE.forget();
    RACE_VALUE.store(2, Ordering::SeqCst);
    RACE_CACHE.store(2);
    drop(gate);
    assert!(wait_until(|| !RACE_CACHE.refreshing.load(Ordering::SeqCst)));
    assert_eq!(RACE_CACHE.known.lock().map(|(value, _)| value), Some(2));
}

static COLD_PROBES: AtomicUsize = AtomicUsize::new(0);
static COLD_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

fn cold_probe() -> u8 {
    COLD_PROBES.fetch_add(1, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(50));
    5
}

#[test]
fn a_cold_peek_answers_pending_and_signals_when_the_probe_lands() {
    let landed = std::sync::Arc::new(AtomicBool::new(false));
    let noted = std::sync::Arc::clone(&landed);
    assert_eq!(
        COLD_CACHE.peek(cold_probe, move || noted.store(true, Ordering::SeqCst)),
        None
    );
    assert!(wait_until(|| landed.load(Ordering::SeqCst)));
    assert_eq!(COLD_CACHE.peek(cold_probe, || {}), Some(5));
    assert_eq!(COLD_PROBES.load(Ordering::SeqCst), 1);
}

static PREWARM_GATE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
static PREWARM_PROBING: AtomicBool = AtomicBool::new(false);
static PREWARM_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

fn gated_probe() -> u8 {
    PREWARM_PROBING.store(true, Ordering::SeqCst);
    drop(PREWARM_GATE.lock());
    9
}

#[test]
fn a_cold_peek_during_the_prewarm_still_hears_when_the_probe_lands() {
    let gate = PREWARM_GATE.lock();
    PREWARM_CACHE.prewarm(gated_probe);
    assert!(wait_until(|| PREWARM_PROBING.load(Ordering::SeqCst)));
    let landed = std::sync::Arc::new(AtomicBool::new(false));
    let noted = std::sync::Arc::clone(&landed);
    assert_eq!(
        PREWARM_CACHE.peek(gated_probe, move || noted.store(true, Ordering::SeqCst)),
        None
    );
    drop(gate);
    assert!(wait_until(|| landed.load(Ordering::SeqCst)));
    assert_eq!(PREWARM_CACHE.peek(gated_probe, || {}), Some(9));
}

static LANDED_CACHE: ProbeCache<u8> = ProbeCache::new(Duration::from_secs(60));

fn landed_probe() -> u8 {
    4
}

#[test]
fn a_cold_peek_whose_prewarm_lands_before_it_registers_still_hears() {
    LANDED_CACHE.store(landed_probe());
    let landed = std::sync::Arc::new(AtomicBool::new(false));
    let noted = std::sync::Arc::clone(&landed);
    LANDED_CACHE.refresh_in_background(
        landed_probe,
        move || noted.store(true, Ordering::SeqCst),
        true,
    );
    assert!(
        wait_until(|| landed.load(Ordering::SeqCst)),
        "the peek that answered pending is told the value is there"
    );
}

static REPROBE_VALUE: AtomicUsize = AtomicUsize::new(1);
static REPROBE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::from_secs(60));

fn reprobe_probe() -> usize {
    REPROBE_VALUE.load(Ordering::SeqCst)
}

#[test]
fn a_reprobe_after_a_change_replaces_a_fresh_answer_at_once() {
    assert_eq!(REPROBE_CACHE.get(reprobe_probe, || {}), 1);
    REPROBE_VALUE.store(2, Ordering::SeqCst);
    assert_eq!(REPROBE_CACHE.get(reprobe_probe, || {}), 1);
    assert_eq!(REPROBE_CACHE.reprobe(reprobe_probe), 2);
    assert_eq!(REPROBE_CACHE.get(reprobe_probe, || {}), 2);
}

static REPROBE_RACE_VALUE: AtomicUsize = AtomicUsize::new(1);
static REPROBE_RACE_GATE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
static REPROBE_RACE_ENTERED: AtomicBool = AtomicBool::new(false);
static REPROBE_RACE_CACHE: ProbeCache<usize> = ProbeCache::new(Duration::from_secs(60));

fn slow_reprobe_probe() -> usize {
    let seen = REPROBE_RACE_VALUE.load(Ordering::SeqCst);
    REPROBE_RACE_ENTERED.store(true, Ordering::SeqCst);
    drop(REPROBE_RACE_GATE.lock());
    seen
}

fn fast_reprobe_probe() -> usize {
    REPROBE_RACE_VALUE.load(Ordering::SeqCst)
}

#[test]
fn an_older_overlapping_reprobe_cannot_overwrite_a_newer_reprobe() {
    let gate = REPROBE_RACE_GATE.lock();
    let older = std::thread::spawn(|| REPROBE_RACE_CACHE.reprobe(slow_reprobe_probe));
    assert!(wait_until(|| REPROBE_RACE_ENTERED.load(Ordering::SeqCst)));
    REPROBE_RACE_VALUE.store(2, Ordering::SeqCst);
    assert_eq!(REPROBE_RACE_CACHE.reprobe(fast_reprobe_probe), 2);
    assert_eq!(
        REPROBE_RACE_CACHE.known.lock().map(|(value, _)| value),
        Some(2)
    );
    drop(gate);
    assert_eq!(older.join().expect("older reprobe thread"), 1);
    assert_eq!(
        REPROBE_RACE_CACHE.known.lock().map(|(value, _)| value),
        Some(2)
    );
}

#[test]
fn a_prewarmed_value_needs_no_probe_on_first_use_and_forget_probes_again() {
    WARM_CACHE.prewarm(warm_probe);
    assert!(wait_until(|| WARM_CACHE.known.lock().is_some()));
    assert_eq!(WARM_CACHE.get(warm_probe, || {}), 3);
    assert_eq!(WARM_PROBES.load(Ordering::SeqCst), 1);
    WARM_CACHE.forget();
    assert_eq!(WARM_CACHE.get(warm_probe, || {}), 3);
    assert_eq!(WARM_PROBES.load(Ordering::SeqCst), 2);
}

mod login_changes {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    use parking_lot::{Mutex, const_mutex};

    use super::super::LoginItem::{self, Enabled, NotRegistered, RequiresApproval};
    use super::super::login_change::{Job, LoginSwitch};
    use super::wait_until;

    const PATIENCE: Duration = Duration::from_secs(30);

    struct System {
        item: Mutex<LoginItem>,
        calls: Mutex<Vec<bool>>,
        refuses: AtomicBool,
        wants_approval: AtomicBool,
        setting: Mutex<()>,
        sets: AtomicUsize,
        reading: Mutex<()>,
        reads: AtomicUsize,
    }

    impl System {
        const fn new() -> Self {
            Self {
                item: const_mutex(NotRegistered),
                calls: const_mutex(Vec::new()),
                refuses: AtomicBool::new(false),
                wants_approval: AtomicBool::new(false),
                setting: const_mutex(()),
                sets: AtomicUsize::new(0),
                reading: const_mutex(()),
                reads: AtomicUsize::new(0),
            }
        }

        fn set(&self, on: bool) -> bool {
            self.sets.fetch_add(1, Ordering::SeqCst);
            drop(self.setting.lock());
            self.calls.lock().push(on);
            if self.refuses.load(Ordering::SeqCst) {
                return false;
            }
            *self.item.lock() = match (on, self.wants_approval.load(Ordering::SeqCst)) {
                (false, _) => NotRegistered,
                (true, false) => Enabled,
                (true, true) => RequiresApproval,
            };
            true
        }

        fn read(&self) -> LoginItem {
            let seen = *self.item.lock();
            self.reads.fetch_add(1, Ordering::SeqCst);
            drop(self.reading.lock());
            seen
        }
    }

    macro_rules! login {
        ($system:ident, $login:ident) => {
            static $system: System = System::new();
            static $login: LoginSwitch = LoginSwitch::new(
                Duration::from_secs(3600),
                |on| $system.set(on),
                || $system.read(),
            );
        };
    }

    fn worker(job: Job) -> std::io::Result<()> {
        std::thread::Builder::new().spawn(job).map(|_| ())
    }

    fn no_worker(_: Job) -> std::io::Result<()> {
        Err(std::io::Error::other("no thread"))
    }

    fn change(login: &'static LoginSwitch, on: bool) -> impl FnOnce() {
        let (told, was_told) = channel();
        login.change(on, move || told.send(()).unwrap(), worker);
        move || was_told.recv_timeout(PATIENCE).unwrap()
    }

    #[test]
    fn a_slow_login_service_holds_neither_the_switch_nor_a_later_change() {
        login!(SYSTEM, LOGIN);
        let slow = SYSTEM.setting.lock();
        let first = change(&LOGIN, true);
        assert!(wait_until(|| SYSTEM.sets.load(Ordering::SeqCst) == 1));
        assert_eq!(LOGIN.shown(|| {}), Some(Enabled), "it moves at once");
        let second = change(&LOGIN, false);
        assert_eq!(LOGIN.shown(|| {}), Some(NotRegistered));
        let third = change(&LOGIN, true);
        assert_eq!(LOGIN.shown(|| {}), Some(Enabled));
        assert!(
            !LOGIN.finish_by(Instant::now()),
            "quitting gives up at its deadline"
        );
        drop(slow);
        assert!(
            LOGIN.finish_by(Instant::now() + PATIENCE),
            "and otherwise waits for the change it holds"
        );
        first();
        second();
        third();
        assert_eq!(
            *SYSTEM.calls.lock(),
            [true, true],
            "the last choice wins and the one in between is skipped"
        );
        assert_eq!(LOGIN.shown(|| {}), Some(Enabled));
    }

    #[test]
    fn the_switch_ends_on_what_the_system_says() {
        login!(SYSTEM, LOGIN);
        SYSTEM.wants_approval.store(true, Ordering::SeqCst);
        change(&LOGIN, true)();
        assert_eq!(LOGIN.shown(|| {}), Some(RequiresApproval));
        SYSTEM.refuses.store(true, Ordering::SeqCst);
        change(&LOGIN, false)();
        assert_eq!(
            LOGIN.shown(|| {}),
            Some(RequiresApproval),
            "a refused change moves back"
        );
        assert!(!LOGIN.change_and_wait(false, worker), "and says so");
    }

    #[test]
    fn a_change_without_a_worker_keeps_the_state_from_before() {
        login!(SYSTEM, LOGIN);
        let (told, was_told) = channel();
        let again = told.clone();
        LOGIN.change(true, move || told.send(()).unwrap(), no_worker);
        assert_eq!(was_told.try_recv(), Ok(()));
        assert_eq!(LOGIN.item.known(), None, "nothing was known before");
        assert!(LOGIN.finish_by(Instant::now()));

        assert_eq!(LOGIN.item.reprobe(LOGIN.read), NotRegistered);
        LOGIN.change(true, move || again.send(()).unwrap(), no_worker);
        assert_eq!(was_told.try_recv(), Ok(()));
        assert_eq!(LOGIN.shown(|| {}), Some(NotRegistered));
        assert!(!LOGIN.change_and_wait(true, no_worker));
        assert!(SYSTEM.calls.lock().is_empty());

        assert!(
            LOGIN.change_and_wait(true, worker),
            "the next one still runs"
        );
        assert_eq!(LOGIN.shown(|| {}), Some(Enabled));
    }

    #[test]
    fn a_probe_from_before_the_change_cannot_undo_it() {
        login!(SYSTEM, LOGIN);
        let slow = SYSTEM.reading.lock();
        assert_eq!(LOGIN.shown(|| {}), None);
        assert!(wait_until(|| SYSTEM.reads.load(Ordering::SeqCst) == 1));
        let changed = change(&LOGIN, true);
        assert!(wait_until(|| SYSTEM.reads.load(Ordering::SeqCst) == 2));
        assert_eq!(LOGIN.shown(|| {}), Some(Enabled));
        drop(slow);
        changed();
        assert!(wait_until(|| !LOGIN.item.refreshing.load(Ordering::SeqCst)));
        assert_eq!(LOGIN.shown(|| {}), Some(Enabled));
    }

    #[test]
    fn onboarding_and_the_switch_take_turns_in_either_order() {
        login!(FIRST, SWITCH_FIRST);
        let slow = FIRST.setting.lock();
        let switched = change(&SWITCH_FIRST, true);
        assert!(wait_until(|| FIRST.sets.load(Ordering::SeqCst) == 1));
        let onboarding = std::thread::spawn(|| SWITCH_FIRST.change_and_wait(false, worker));
        assert!(wait_until(
            || SWITCH_FIRST.shown(|| {}) == Some(NotRegistered)
        ));
        drop(slow);
        switched();
        assert!(onboarding.join().unwrap());
        assert_eq!(*FIRST.calls.lock(), [true, false]);
        assert_eq!(SWITCH_FIRST.shown(|| {}), Some(NotRegistered));

        login!(SECOND, ONBOARDING_FIRST);
        let slow = SECOND.setting.lock();
        let onboarding = std::thread::spawn(|| ONBOARDING_FIRST.change_and_wait(true, worker));
        assert!(wait_until(|| SECOND.sets.load(Ordering::SeqCst) == 1));
        let switched = change(&ONBOARDING_FIRST, false);
        assert_eq!(ONBOARDING_FIRST.shown(|| {}), Some(NotRegistered));
        drop(slow);
        switched();
        assert!(!onboarding.join().unwrap(), "the switch had the last word");
        assert_eq!(*SECOND.calls.lock(), [true, false]);
        assert_eq!(ONBOARDING_FIRST.shown(|| {}), Some(NotRegistered));
    }
}
