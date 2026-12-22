#![cfg(unix)]

use std::path::{Path, PathBuf};

const HARNESS: &str = r#"
#include <cstdio>

#if __has_include("ArdiaWindowSight.h")
#include "ArdiaWindowSight.h"
#endif

typedef bool BOOL;
[[maybe_unused]] constexpr bool YES = true;
constexpr bool NO = false;
constexpr unsigned long NSWindowOcclusionStateVisible = 2;
constexpr unsigned long NSWindowStyleMaskFullScreen = 1ul << 14;
constexpr unsigned long NSWindowStyleMaskTitled = 1ul << 0;

struct NSWindow {
  bool absent = false;
  bool visible = false;
  bool miniaturized = false;
  unsigned long occlusionState = 0;
  unsigned long styleMask = NSWindowStyleMaskTitled;
  bool onActiveSpace = false;
  bool operator!() const { return absent; }
};

namespace ardia_host {
bool gBackground = false;
BOOL Background() { return gBackground; }
}

#include "window_seen.inc"

static int failures = 0;
#define CHECK(cond)                                                \
  do {                                                             \
    if (!(cond)) {                                                 \
      std::printf("FAIL window_sight:%d: %s\n", __LINE__, #cond);  \
      failures++;                                                  \
    }                                                              \
  } while (0)

static NSWindow OnScreenWindow() {
  NSWindow window;
  window.visible = true;
  window.occlusionState = NSWindowOcclusionStateVisible;
  window.onActiveSpace = true;
  return window;
}

static NSWindow FullScreenWindowUnderMissionControl() {
  NSWindow window;
  window.visible = true;
  window.occlusionState = 0;
  window.styleMask = NSWindowStyleMaskTitled | NSWindowStyleMaskFullScreen;
  window.onActiveSpace = true;
  return window;
}

int main() {
  CHECK(WindowSeen(OnScreenWindow()));
  {
    NSWindow window = OnScreenWindow();
    window.absent = true;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = OnScreenWindow();
    window.visible = false;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = OnScreenWindow();
    window.miniaturized = true;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = OnScreenWindow();
    window.occlusionState = 0;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = OnScreenWindow();
    window.occlusionState = 0;
    ardia_host::gBackground = true;
    CHECK(WindowSeen(window));
    window.visible = false;
    CHECK(!WindowSeen(window));
    ardia_host::gBackground = false;
  }
  CHECK(WindowSeen(FullScreenWindowUnderMissionControl()));
  {
    NSWindow window = FullScreenWindowUnderMissionControl();
    window.onActiveSpace = false;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = FullScreenWindowUnderMissionControl();
    window.styleMask = NSWindowStyleMaskTitled;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = FullScreenWindowUnderMissionControl();
    window.visible = false;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = FullScreenWindowUnderMissionControl();
    window.miniaturized = true;
    CHECK(!WindowSeen(window));
  }
  {
    NSWindow window = FullScreenWindowUnderMissionControl();
    window.occlusionState = NSWindowOcclusionStateVisible;
    CHECK(WindowSeen(window));
    window.onActiveSpace = false;
    CHECK(WindowSeen(window));
  }
  if (failures) return 1;
  std::printf("window-sight: ok\n");
  return 0;
}
"#;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn window_seen_source(host: &str) -> String {
    let signature = "BOOL WindowSeen(NSWindow *window) {";
    let start = host
        .find(signature)
        .expect("ACPiPHost.mm defines BOOL WindowSeen(NSWindow *window)");
    let mut depth = 0usize;
    let mut end = None;
    for (offset, ch) in host[start..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + offset + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let function = &host[start..end.expect("WindowSeen closes its body")];
    function.replacen("NSWindow *window", "const NSWindow &window", 1)
}

#[test]
fn a_full_screen_window_on_the_active_space_stays_seen_under_mission_control() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pip = manifest.join("src/macos/pip");
    let host = std::fs::read_to_string(pip.join("ACPiPHost.mm")).expect("ACPiPHost.mm reads");
    let scratch =
        Scratch(std::env::temp_dir().join(format!("ardia-window-sight-{}", std::process::id())));
    std::fs::create_dir_all(&scratch.0).expect("scratch folder");
    std::fs::write(scratch.0.join("window_seen.inc"), window_seen_source(&host))
        .expect("window_seen.inc");
    std::fs::write(scratch.0.join("window_sight.cc"), HARNESS).expect("window_sight.cc");
    let out = scratch.0.join("window_sight");
    let built = std::process::Command::new("c++")
        .args(["-std=c++20", "-Wall", "-Werror", "-I"])
        .arg(&pip)
        .arg("-I")
        .arg(&scratch.0)
        .arg(scratch.0.join("window_sight.cc"))
        .arg("-o")
        .arg(&out)
        .output()
        .expect("c++ runs");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = std::process::Command::new(&out)
        .output()
        .expect("test runs");
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success(), "{printed}");
    assert!(printed.contains("window-sight: ok"), "{printed}");
}
