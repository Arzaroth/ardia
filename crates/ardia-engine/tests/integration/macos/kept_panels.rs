use std::process::Command;

#[test]
fn a_save_panel_still_answers_when_its_window_closes() {
    let out = std::env::temp_dir().join(format!("ardia-kept-panels-{}", std::process::id()));
    let built = Command::new("c++")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "-std=c++20",
            "-fobjc-arc",
            "-Wall",
            "-Werror",
            "-Isrc/macos",
            "tests/kept_panels.mm",
            "-framework",
            "AppKit",
            "-o",
        ])
        .arg(&out)
        .output()
        .expect("compile the save panel test");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(&out).output();
    std::fs::remove_file(out).expect("remove the save panel test");
    let ran = ran.expect("run the save panel test");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}
