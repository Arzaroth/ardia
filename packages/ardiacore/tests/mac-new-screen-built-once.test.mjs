import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const patch = readFileSync(new URL("../../../engine/patches/chromium-mac-new-screen-built-once.patch", import.meta.url), "utf8");
const after = patch.slice(patch.indexOf("\n--- a/")).split("\n").filter((line) => /^[ +](?!\+\+ )/.test(line)).map((line) => line.slice(1)).join("\n");
const update = after.match(/displays_mac_ = BuildDisplaysFromQuartz\(\);\n.+/)[0];
const lookup = after.match(/      if \(display_mac\.ns_screen == screen\)\n[^]+?\n  \}\n/)[0];

const program = (update, lookup) => `
  #import <Foundation/Foundation.h>
  #include <iostream>
  #include <vector>
  #define DISPLAY_LOG(level) if (true) {} else std::cerr
  @interface FakeScreen : NSObject
  @property int number, value;
  @end
  @implementation FakeScreen
  @end
  #define NSScreen FakeScreen
  struct Display { int id, value; };
  struct DisplayMac { const Display display; NSScreen* const __weak ns_screen; };
  int built;
  std::vector<NSScreen*> screens;
  DisplayMac BuildDisplayForScreen(NSScreen* screen) { built++; return {{screen.number, screen.value}, screen}; }
  std::vector<DisplayMac> BuildDisplaysFromQuartz() {
    std::vector<DisplayMac> all;
    for (NSScreen* screen : screens) all.push_back(BuildDisplayForScreen(screen));
    return all;
  }
  struct ScreenMac {
    std::vector<DisplayMac> displays_mac_;
    mutable std::vector<DisplayMac> displays_before_notification_;
    void UpdateDisplays() { ${update} }
    Display GetCachedDisplayForScreen(NSScreen* screen) const {
      for (const DisplayMac& display_mac : displays_mac_) {
        ${lookup}
  };
  NSScreen* Plug(int number, int value) { NSScreen* screen = [NSScreen new]; screen.number = number; screen.value = value; return screen; }
  int main() {
    ScreenMac mac;
    @autoreleasepool { screens = {Plug(1, 10), Plug(2, 20)}; mac.UpdateDisplays(); }
    built = 0;
    int wrong = 0;
    @autoreleasepool {
      screens = {Plug(1, 11), Plug(2, 99)};
      for (int query = 0; query < 20; query++) for (NSScreen* screen : screens) wrong += mac.GetCachedDisplayForScreen(screen).value != screen.value;
    }
    printf("%d %d ", built, wrong);
    @autoreleasepool { screens = {Plug(2, 55)}; }
    mac.displays_mac_.clear();
    wrong = 0;
    const size_t kept = mac.displays_before_notification_.size();
    for (int query = 0; query < 20; query++) wrong += mac.GetCachedDisplayForScreen(nil).value != 0;
    const size_t stored = mac.displays_before_notification_.size() - kept;
    @autoreleasepool { wrong += mac.GetCachedDisplayForScreen(screens[0]).value != 55; }
    mac.UpdateDisplays();
    built = 0;
    @autoreleasepool { wrong += mac.GetCachedDisplayForScreen(screens[0]).value != 55; }
    printf("%zu %d %d %zu", stored, wrong, built, mac.displays_before_notification_.size());
  }
`;

function run(update, lookup) {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-screens-"));
  try {
    const binary = join(scratch, "screens");
    execFileSync("clang++", ["-std=c++20", "-fobjc-arc", "-x", "objective-c++", "-", "-framework", "Foundation", "-o", binary], { input: program(update, lookup), timeout: 60_000 });
    return execFileSync(binary, { encoding: "utf8" }).trim().split(" ").map(Number);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("a replaced screen is built once however often it's asked for, and a reused display ID never returns the old monitor", { skip: process.platform !== "darwin" }, () => {
  assert.deepEqual(run(update, lookup), [2, 0, 0, 0, 0, 0], "builds for 40 queries, wrong answers, entries stored for no screen, wrong answers after replugging, builds after the update, entries kept");
  const chromium = lookup.replace(/displays_before_notification_\.push_back\((BuildDisplayForScreen\(screen\))\);\n\s+return displays_before_notification_\.back\(\)\.display;/, "return $1.display;");
  assert.equal(run(update, chromium)[0], 40, "Chromium builds on every query");
  assert.ok(run(update.split("\n")[0], lookup).at(-1) > 0, "without the clear, old screens stay");
  const noScreen = /    if \(!screen\) \{\n[^\n]+\n    \}\n/;
  assert.match(lookup, noScreen);
  assert.equal(run(update, lookup.replace(noScreen, ""))[3], 20, "without the check, no screen gets an unplugged monitor's data");
  const matchesOnly = lookup.replace(noScreen, "").replace(/if \(display_mac\.ns_screen == screen\) \{/, "if (screen && display_mac.ns_screen == screen) {");
  assert.equal(run(update, matchesOnly)[2], 20, "guarding only the match stores an entry for every query");
});
