import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parents[3]
SOURCE = REPO / 'engine/ardiacore-desktop/src'
SHARED = REPO / 'engine/chromium/src'
sys.path.insert(0, str(SHARED / 'chrome/browser/ardia/tests'))

from test_permission_prompts import STUBS as SHARED_STUBS

STUBS = {
    'base/functional/callback.h': SHARED_STUBS['base/functional/callback.h'],
    'base/no_destructor.h': '#pragma once\nnamespace base { template <class T> struct NoDestructor { T value; T& operator*() { return value; } }; }\n',
    'base/functional/bind.h': r'''
#pragma once
#include <type_traits>
#include "base/functional/callback.h"
namespace base {
template <class F, class... A>
auto BindRepeating(F f, A... a) {
  return [=](auto&&... rest) { return f(a..., std::forward<decltype(rest)>(rest)...); };
}
}
''',
    'base/values.h': r'''
#pragma once
#include <map>
#include <string>
#include <string_view>
namespace base {
struct DictValue {
  std::map<std::string, std::string> text;
  void Set(std::string_view key, std::string_view value) { text[std::string(key)] = value; }
  void Set(std::string_view key, const char* value) { text[std::string(key)] = value; }
  void Set(std::string_view key, bool value) { text[std::string(key)] = value ? "true" : "false"; }
  void Set(std::string_view key, DictValue value) { text[std::string(key)] = "payload:" + value.text["id"]; }
};
}
''',
    'content/public/browser/web_contents.h': '#pragma once\n#include <string>\nnamespace content { class WebContents { public: std::string key; }; }\n',
    'chrome/browser/ui/autofill/autofill_bubble_handler.h': '#pragma once\nnamespace autofill { class AutofillBubbleHandler {}; }\n',
    'ardia/desktop/ac_desktop_tab_observer.h': r'''
#pragma once
#include "content/public/browser/web_contents.h"
namespace ardia::desktop {
struct DesktopTabObserver {
  std::string name;
  const std::string& key() const { return name; }
  static DesktopTabObserver* FromWebContents(content::WebContents* contents) {
    static DesktopTabObserver observer;
    observer.name = contents->key;
    return contents->key == "unwatched" ? nullptr : &observer;
  }
};
}
''',
    'ardia/desktop/ac_desktop_engine_ops.h': r'''
#pragma once
#include "base/functional/callback.h"
#include "base/values.h"
namespace ardia::desktop { using DesktopBridgeEventEmitter = base::RepeatingCallback<void(base::DictValue)>; }
''',
}

MAIN = r'''
#include <cassert>
#include <vector>
#include "ardia/desktop/ac_desktop_prompts.h"
#include "chrome/browser/ardia/ac_autofill_prompts.h"
#include "chrome/browser/ardia/ac_device_choosers.h"
#include "chrome/browser/ardia/ac_password_prompts.h"
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include "chrome/browser/ui/autofill/autofill_bubble_handler.h"
#include "content/public/browser/web_contents.h"
namespace autofill {
AutofillBubbleHandler* (*g_ardia_linux_autofill_bubble_handler)(content::WebContents*) = nullptr;
}
void (*g_ardia_linux_password_bubble_hidden)(content::WebContents*) = nullptr;
bool (*g_ardia_linux_tab_leaves_page)(content::WebContents*, bool) = nullptr;
namespace ardia {
PermissionPromptHost permissions_host;
DeviceChooserHost devices_host;
PasswordPromptHost passwords_host;
AutofillPromptHost autofill_host;
PasswordPromptHost::PasswordPromptHost() = default;
PasswordPromptHost::PasswordPromptHost(PasswordPromptHost&&) = default;
PasswordPromptHost& PasswordPromptHost::operator=(PasswordPromptHost&&) = default;
PasswordPromptHost::~PasswordPromptHost() = default;
AutofillPromptHost::AutofillPromptHost() = default;
AutofillPromptHost::AutofillPromptHost(AutofillPromptHost&&) = default;
AutofillPromptHost& AutofillPromptHost::operator=(AutofillPromptHost&&) = default;
AutofillPromptHost::~AutofillPromptHost() = default;
void InstallPasswordPrompts(PasswordPromptHost host) { passwords_host = std::move(host); }
void WithdrawPasswordPrompt(content::WebContents*) {}
std::string waiting;
bool PermissionPromptWaits(content::WebContents*) { return waiting == "permission"; }
bool DevicePromptWaits(content::WebContents*) { return waiting == "device"; }
bool PasswordPromptWaits(content::WebContents*) { return waiting == "password"; }
std::optional<base::DictValue> OpenAutofillPrompt(content::WebContents*) {
  return waiting == "autofill" ? std::optional<base::DictValue>(base::DictValue()) : std::nullopt;
}
void InstallAutofillPrompts(AutofillPromptHost host) { autofill_host = std::move(host); }
autofill::AutofillBubbleHandler& AutofillPromptBubbles() { static autofill::AutofillBubbleHandler bubbles; return bubbles; }
PermissionPromptHost::PermissionPromptHost() = default;
PermissionPromptHost::PermissionPromptHost(PermissionPromptHost&&) = default;
PermissionPromptHost& PermissionPromptHost::operator=(PermissionPromptHost&&) = default;
PermissionPromptHost::~PermissionPromptHost() = default;
DeviceChooserHost::DeviceChooserHost() = default;
DeviceChooserHost::DeviceChooserHost(DeviceChooserHost&&) = default;
DeviceChooserHost& DeviceChooserHost::operator=(DeviceChooserHost&&) = default;
DeviceChooserHost::~DeviceChooserHost() = default;
void InstallPermissionPrompts(PermissionPromptHost host) { permissions_host = std::move(host); }
void InstallDeviceChoosers(DeviceChooserHost host) { devices_host = std::move(host); }
}
int main() {
  using Text = std::map<std::string, std::string>;
  std::vector<Text> sent;
  ardia::desktop::InstallDesktopPrompts([&](base::DictValue event) { sent.push_back(event.text); });
  auto& permissions = ardia::permissions_host;
  auto& devices = ardia::devices_host;
  auto& passwords = ardia::passwords_host;
  auto& autofills = ardia::autofill_host;
  auto* bubbles_for = autofill::g_ardia_linux_autofill_bubble_handler;
  content::WebContents tab{"tab-key"}, unkeyed{""}, unwatched{"unwatched"};
  base::DictValue payload;
  payload.Set("id", "7");
  for (content::WebContents* page : {&unkeyed, &unwatched}) {
    assert(!permissions.shows(page) && !devices.shows(page));
    assert(!passwords.shows(page) && !autofills.shows(page) && !bubbles_for(page));
    passwords.tell(page, payload);
    autofills.tell(page, payload);
    assert(!permissions.ask(page, payload));
    devices.tell(page, payload);
  }
  assert(sent.empty() && permissions.shows(&tab) && devices.shows(&tab));
  assert(permissions.ask(&tab, payload));
  permissions.dismissed("p7");
  devices.tell(&tab, payload);
  assert(passwords.shows(&tab) && autofills.shows(&tab));
  assert(bubbles_for(&tab) == &ardia::AutofillPromptBubbles());
  assert(g_ardia_linux_password_bubble_hidden == &ardia::WithdrawPasswordPrompt);
  passwords.tell(&tab, payload);
  autofills.tell(&tab, payload);
  assert((sent == std::vector<Text>{
      {{"event", "permissionRequest"}, {"key", "tab-key"}, {"request", "payload:7"}},
      {{"event", "permissionDismissed"}, {"requestId", "p7"}},
      {{"event", "deviceChooser"}, {"key", "tab-key"}, {"chooser", "payload:7"}},
      {{"event", "passwordPrompt"}, {"key", "tab-key"}, {"prompt", "payload:7"}},
      {{"event", "autofillPrompt"}, {"key", "tab-key"}, {"prompt", "payload:7"}}}));
  sent.clear();
  auto* leaves = g_ardia_linux_tab_leaves_page;
  assert(!leaves(&tab, false) && !leaves(nullptr, false) && sent.empty());
  for (const char* kind : {"permission", "device", "password", "autofill"}) {
    ardia::waiting = kind;
    assert(!leaves(&unkeyed, false) && !leaves(&unwatched, false) && sent.empty());
    assert(leaves(&tab, false) && leaves(&tab, true));
    assert((std::exchange(sent, {}) == std::vector<Text>{
        {{"event", "tabLeavesPage"}, {"key", "tab-key"}, {"back", "false"}},
        {{"event", "tabLeavesPage"}, {"key", "tab-key"}, {"back", "true"}}}));
  }
}
'''


class PromptEventTests(unittest.TestCase):
    def test_requests_carry_their_tab_and_unknown_pages_fall_back(self):
        with tempfile.TemporaryDirectory(prefix='ardia-desktop-prompts-') as scratch:
            root = pathlib.Path(scratch)
            for name, content in STUBS.items():
                path = root / 'stubs' / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            (root / 'main.cc').write_text(MAIN)
            built = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                 '-I', str(root / 'stubs'), '-I', str(SOURCE), '-I', str(SHARED),
                 str(SOURCE / 'ardia/desktop/ac_desktop_prompts.cc'), str(root / 'main.cc'), '-o', str(root / 'prompts')],
                capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(root / 'prompts')], capture_output=True, text=True, timeout=30)
            self.assertEqual(ran.returncode, 0, ran.stderr)

    def test_the_adapter_installs_every_hook_its_patch_defines(self):
        patch = (REPO / 'engine/patches/chromium-linux-page-prompts.patch').read_text()
        adapter = (SOURCE / 'ardia/desktop/ac_desktop_prompts.cc').read_text()
        patch += (REPO / 'engine/patches/chromium-linux-tab-leaves-page.patch').read_text()
        hooks = set(re.findall(r'^\+.*\(\*(g_ardia_\w+)\)', patch, re.M))
        self.assertLessEqual({'g_ardia_linux_password_bubble_hidden', 'g_ardia_linux_tab_leaves_page'}, hooks)
        for hook in hooks:
            self.assertRegex(adapter, rf'{hook} =\s+&')

    def test_the_app_decodes_every_event_the_adapter_sends(self):
        adapter = (SOURCE / 'ardia/desktop/ac_desktop_prompts.cc').read_text()
        decoder = (REPO / 'crates/ardia-engine/src/bridge_event.rs').read_text()
        names = set(re.findall(r'"((?:permission|device|password|autofill|tabLeaves)[A-Z]\w+)"', adapter))
        self.assertEqual(names, {'permissionRequest', 'permissionDismissed', 'deviceChooser', 'passwordPrompt', 'autofillPrompt', 'tabLeavesPage'})
        for name in names:
            self.assertRegex(decoder, rf'"{name}" => (?:EngineEvent::|\{{\s+let \(window, tab\) = in_window\(\)\?;)')


if __name__ == '__main__':
    unittest.main()
