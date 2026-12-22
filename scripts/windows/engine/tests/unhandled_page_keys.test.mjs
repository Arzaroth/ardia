import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const host = readFileSync(fileURLToPath(new URL("../src/ardia/win/host.cc", import.meta.url)), "utf8");
const START = "g_ardia_linux_unhandled_key = [](";
const from = host.indexOf(START);
assert.notEqual(from, -1, `host.cc has ${START}`);
const asks = host.slice(from + "g_ardia_linux_unhandled_key = ".length, host.indexOf("\n  };\n", from) + "\n  }".length);

test("Windows asks the app about an Escape the page left alone, once per key event", { skip: process.platform === "win32" }, () => {
  const program = `
#include <cassert>
#include <map>
#include <string>
namespace content { struct WebContents {}; }
namespace blink { struct WebInputEvent { enum class Type { kRawKeyDown, kKeyUp, kChar }; enum { kShiftKey = 1, kControlKey = 2, kAltKey = 4, kMetaKey = 8, kAltGrKey = 16, kIsAutoRepeat = 32 }; }; }
namespace ui { enum { VKEY_A = 0x41, VKEY_ESCAPE = 0x1B, VKEY_PROCESSKEY = 0xE5, VKEY_F1 = 0x70, VKEY_F24 = 0x87 }; }
namespace input { struct NativeWebKeyboardEvent { blink::WebInputEvent::Type type; int windows_key_code; int modifiers; int GetModifiers() const { return modifiers; } blink::WebInputEvent::Type GetType() const { return type; } }; }
namespace base { struct DictValue { std::map<std::string, std::string> all; void Set(const std::string& key, const std::string& value) { all[key] = value; } void Set(const std::string& key, const DictValue& value) { for (auto& [name, held] : value.all) all[key + "." + name] = held; } }; std::string NumberToString(int number) { return std::to_string(number); } }
namespace ardia::desktop { base::DictValue KeyEventDict(const input::NativeWebKeyboardEvent& event, const char* kind) { base::DictValue key; key.Set("kind", std::string(kind)); key.Set("repeat", std::string(event.modifiers & blink::WebInputEvent::kIsAutoRepeat ? "yes" : "no")); return key; } }
using HWND = int;
constexpr int GA_ROOT = 2;
int focused = 7;
HWND GetFocus() { return focused; }
HWND GetAncestor(HWND window, int) { return window; }
bool IsWindowEnabled(HWND) { return true; }
struct Browser {};
struct Hosted { HWND parent = 3; std::string shown = "peek"; };
struct TabState { std::string held = "peek"; const std::string& key() const { return held; } static TabState* FromWebContents(content::WebContents*) { static TabState state; return &state; } };
struct Host { std::map<Browser*, Hosted> hosted_; Browser* BrowserOf(content::WebContents*) { static Browser browser; return &browser; } static Host* Get() { static Host host; return &host; } };
HWND WindowOf(Browser*) { return 7; }
int ParentId(HWND window) { return window; }
int asked = 0;
base::DictValue last;
std::string AskQuestion(const base::DictValue& question) { ++asked; last = question; return "true"; }
int main() {
  using Input = blink::WebInputEvent;
  Host::Get()->hosted_[Host::Get()->BrowserOf(nullptr)] = Hosted();
  bool (*asks)(content::WebContents*, const input::NativeWebKeyboardEvent&) = ${asks};
  content::WebContents page;
  const auto press = [&](int key, int modifiers = 0, Input::Type type = Input::Type::kRawKeyDown) { const int before = asked; const bool taken = asks(&page, {type, key, modifiers}); assert(taken == (asked == before + 1)); return taken; };
  assert(press(ui::VKEY_ESCAPE));
  assert(last.all["question"] == "handleKey" && last.all["tab"] == "peek" && last.all["window"] == "3" && last.all["event.repeat"] == "no");
  assert(press(ui::VKEY_ESCAPE, Input::kIsAutoRepeat) && last.all["event.repeat"] == "yes");
  assert(!press(ui::VKEY_ESCAPE, 0, Input::Type::kKeyUp));
  assert(!press(ui::VKEY_ESCAPE, Input::kAltGrKey));
  assert(!press(ui::VKEY_PROCESSKEY));
  assert(!press(ui::VKEY_A) && !press(ui::VKEY_A, Input::kShiftKey));
  assert(press(ui::VKEY_A, Input::kControlKey) && press(ui::VKEY_F1));
  focused = 8;
  assert(!press(ui::VKEY_ESCAPE));
}
`;
  const scratch = mkdtempSync(join(tmpdir(), "ardia-page-keys-"));
  try {
    writeFileSync(join(scratch, "keys.cc"), program);
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-Wall", "-Wextra", "-Werror", join(scratch, "keys.cc"), "-o", join(scratch, "keys")]);
    execFileSync(join(scratch, "keys"));
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
