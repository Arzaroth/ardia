import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const patch = readFileSync(new URL("../../../engine/patches/chromium-mac-mouse-move-cursor-check.patch", import.meta.url), "utf8");
const after = patch.slice(patch.indexOf("\n--- a/")).split("\n").filter((line) => /^[ +](?!\+\+ )/.test(line)).map((line) => line.slice(1)).join("\n");
const method = after.match(/- \(BOOL\)macOSMayHaveResetCursor \{[^]+?\n\}/)[0];
const check = after.match(/    if \(\[self macOSMayHaveResetCursor\][^]+?\n    \}/)[0];

const program = (mouseMoved) => `
  #import <AppKit/AppKit.h>
  static int asked;
  static id shown;
  @interface Cursor : NSObject
  + (id)currentSystemCursor;
  - (void)set;
  @end
  @implementation Cursor
  + (id)currentSystemCursor { asked++; return shown; }
  - (void)set { shown = self; }
  @end
  @interface FakeWindow : NSObject
  @property NSWindowStyleMask styleMask;
  @property(strong) FakeWindow* parentWindow;
  @end
  @implementation FakeWindow
  @end
  #define NSWindow FakeWindow
  #define NSCursor Cursor
  @interface View : NSObject {
   @public
    Cursor* _currentCursor;
    BOOL _lastMoveWasInFullScreen;
  }
  @property(strong) FakeWindow* window;
  @end
  @implementation View
  - (BOOL)shouldChangeCurrentCursor { return YES; }
  ${method}
  - (void)move {
    ${mouseMoved}
  }
  @end
  int main() {
    Cursor* arrow = [Cursor new];
    for (int attached = 0; attached < 2; attached++) {
      View* view = [View new];
      FakeWindow* outer = [FakeWindow new];
      view.window = attached ? [FakeWindow new] : outer;
      if (attached) view.window.parentWindow = outer;
      view->_currentCursor = [Cursor new];
      [view->_currentCursor set];
      asked = 0;
      for (int move = 0; move < 100; move++) [view move];
      printf("%d ", asked);
      outer.styleMask = NSWindowStyleMaskFullScreen;
      int wrong = 0;
      for (int move = 0; move < 100; move++) {
        if (move % 7 == 0) shown = arrow;
        [view move];
        wrong += shown != view->_currentCursor;
      }
      shown = arrow;
      outer.styleMask = 0;
      asked = 0;
      [view move];
      wrong += shown != view->_currentCursor;
      for (int move = 0; move < 100; move++) [view move];
      printf("%d %d ", wrong, asked);
    }
  }
`;

function run(source) {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-mouse-cursor-"));
  try {
    const binary = join(scratch, "moves");
    execFileSync("clang", ["-fobjc-arc", "-x", "objective-c", "-", "-framework", "AppKit", "-o", binary], { input: source, timeout: 60_000 });
    return execFileSync(binary, { encoding: "utf8" }).trim().split(" ").map(Number);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("moving the mouse asks the window server for the cursor only in full screen, where macOS resets it", { skip: process.platform !== "darwin" }, () => {
  const [windowed, wrong, afterwards] = [0, 0, 1];
  assert.deepEqual(run(program(check)), [windowed, wrong, afterwards, windowed, wrong, afterwards], "calls in a window, wrong cursors in and just after full screen, calls after it; then the same for an attached window");
  const everywhere = check.replace("[self macOSMayHaveResetCursor] && ", "");
  assert.deepEqual(run(program(everywhere)).slice(0, 3), [100, 0, 101], "Chromium asks on every move");
  assert.ok(run(program(""))[1] > 0, "without the check the arrow stays");
});
