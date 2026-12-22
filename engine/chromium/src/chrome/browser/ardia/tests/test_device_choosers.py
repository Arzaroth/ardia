import os
import pathlib
import subprocess
import tempfile
import unittest

from test_permission_prompts import SOURCE, STUBS

CHOOSER_STUBS = {name: STUBS[name] for name in (
    'base/functional/callback.h', 'base/functional/bind.h', 'base/location.h', 'base/memory/weak_ptr.h',
    'base/no_destructor.h', 'base/strings/string_number_conversions.h', 'base/task/single_thread_task_runner.h', 'content/public/browser/navigation_handle.h',
    'content/public/browser/web_contents.h', 'url/origin.h')} | {
    'components/strings/grit/components_strings.h': '#pragma once\n#define IDS_LEARN_MORE 7\n',
    'ui/base/l10n/l10n_util.h': '#pragma once\n#include <string>\nnamespace l10n_util { inline std::string GetStringUTF8(int id) { return id == 7 ? "Learn more" : ""; } }\n',
    'ardia/core/ac_hooks.h': r'''
#pragma once
#include <memory>
#include "base/functional/callback_helpers.h"
#include "components/permissions/chooser_controller.h"
#include "content/public/browser/web_contents.h"
extern bool (*g_ardia_device_chooser)(content::WebContents*, std::unique_ptr<permissions::ChooserController>*,
                                      base::ScopedClosureRunner*, base::OnceClosure*);
''',
    'base/functional/callback_helpers.h': r'''
#pragma once
#include <utility>
#include "base/functional/callback.h"
namespace base {
class ScopedClosureRunner {
 public:
  ScopedClosureRunner() = default;
  explicit ScopedClosureRunner(OnceClosure run) : run_(std::move(run)) {}
  ScopedClosureRunner(ScopedClosureRunner&& other) : run_(std::exchange(other.run_, OnceClosure())) {}
  ~ScopedClosureRunner() { if (run_) run_(); }
 private:
  OnceClosure run_;
};
}
''',
    'base/strings/utf_string_conversions.h': '#pragma once\n#include <string>\nnamespace base { inline std::string UTF16ToUTF8(const std::u16string& s) { return std::string(s.begin(), s.end()); } }\n',
    'base/values.h': r'''
#pragma once
#include <map>
#include <string>
#include <vector>
namespace base {
struct DictValue;
struct ListValue { std::vector<DictValue> items; void Append(DictValue item); };
struct DictValue {
  std::map<std::string, std::string> text;
  std::map<std::string, int> numbers;
  std::map<std::string, bool> flags;
  ListValue options;
  void Set(const std::string& key, const std::string& value) { text[key] = value; }
  void Set(const std::string& key, int value) { numbers[key] = value; }
  void Set(const std::string& key, bool value) { flags[key] = value; }
  void Set(const std::string&, ListValue value) { options = std::move(value); }
};
inline void ListValue::Append(DictValue item) { items.push_back(std::move(item)); }
}
''',
    'components/permissions/chooser_controller.h': r'''
#pragma once
#include <string>
#include <utility>
#include <vector>
namespace permissions {
inline std::string chooser_log;
class ChooserController {
 public:
  struct View {
    virtual ~View() = default;
    virtual void OnOptionsInitialized() = 0;
    virtual void OnOptionAdded(size_t) = 0;
    virtual void OnOptionRemoved(size_t) = 0;
    virtual void OnOptionUpdated(size_t) = 0;
    virtual void OnAdapterEnabledChanged(bool) = 0;
    virtual void OnAdapterAuthorizationChanged(bool) = 0;
    virtual void OnRefreshStateChanged(bool) = 0;
  };
  std::vector<std::u16string> names;
  bool bluetooth = false;
  bool both_buttons = false;
  View* view = nullptr;
  ~ChooserController() { chooser_log += "gone "; }
  void set_view(View* v) { view = v; }
  std::u16string GetTitle() { return u"site wants to connect"; }
  std::u16string GetOkButtonLabel() { return u"Connect"; }
  std::u16string GetCancelButtonLabel() { return u"Cancel"; }
  std::u16string GetNoOptionsText() { return u"No devices"; }
  std::pair<std::u16string, std::u16string> GetThrobberLabelAndTooltip() { return {u"Scanning", u""}; }
  bool ShouldShowReScanButton() { return bluetooth; }
  bool help = true;
  bool ShouldShowHelpButton() const { return help; }
  void OpenHelpCenterUrl() const { chooser_log += "help "; }
  bool ShouldShowAdapterOffView() { return bluetooth; }
  bool ShouldShowAdapterUnauthorizedView() { return bluetooth; }
  bool BothButtonsAlwaysEnabled() { return both_buttons; }
  bool ShouldShowIconBeforeText() { return bluetooth; }
  size_t NumOptions() { return names.size(); }
  std::u16string GetOption(size_t i) { return names[i]; }
  bool IsConnected(size_t i) { return i == 0; }
  bool IsPaired(size_t i) { return i == 1; }
  int GetSignalStrengthLevel(size_t i) { return int(i) + 2; }
  void RefreshOptions() { chooser_log += "refresh "; }
  void OpenPermissionPreferences() { chooser_log += "settings "; }
  void Select(const std::vector<size_t>& picked) { chooser_log += "select" + (picked.empty() ? std::string("-none") : std::to_string(picked[0])) + " "; }
  void Cancel() { chooser_log += "cancel "; }
};
}
''',
}

MAIN = r'''
#include "chrome/browser/ardia/ac_device_choosers.h"
#include <cassert>
#include <utility>
#include "ardia/core/ac_hooks.h"
#include "base/task/single_thread_task_runner.h"
using permissions::ChooserController;
using permissions::chooser_log;

bool (*g_ardia_device_chooser)(content::WebContents*, std::unique_ptr<ChooserController>*, base::ScopedClosureRunner*, base::OnceClosure*) = nullptr;
std::vector<base::DictValue> told;
bool settings_taken = false;

void RunTasks() {
  while (!base::tasks.empty()) {
    auto tasks = std::exchange(base::tasks, {});
    for (auto& task : tasks) task();
  }
}

struct Page {
  content::WebContents contents;
  ChooserController* controller = nullptr;
  base::OnceClosure close;
  bool unblocked = false;
  bool taken = false;
  explicit Page(bool bluetooth = false, bool both_buttons = false, bool shown = true) {
    chooser_log.clear();
    told.clear();
    contents.shown = shown;
    auto owned = std::make_unique<ChooserController>();
    controller = owned.get();
    controller->names = {u"Keyboard", u"Gamepad"};
    controller->bluetooth = bluetooth;
    controller->both_buttons = both_buttons;
    base::ScopedClosureRunner blocker(base::OnceClosure([this] { unblocked = true; }));
    taken = g_ardia_device_chooser(&contents, &owned, &blocker, &close);
    assert(taken == !owned);
    if (taken) {
      assert(told.empty() && !unblocked);
      RunTasks();
      assert(told.size() == 1);
    }
  }
  int id() { return told.back().numbers["id"]; }
  int option(size_t row) { return std::stoi(told.back().options.items.at(row).text.at("id")); }
};

int main() {
  {
    ardia::DeviceChooserHost host;
    host.shows = [](content::WebContents* contents) { return contents->shown; };
    host.tell = [](content::WebContents*, base::DictValue state) { told.push_back(std::move(state)); };
    ardia::InstallDeviceChoosers(std::move(host));
    Page page;
    assert(!told.back().text.contains("helpLabel"));
    ardia::ActOnDeviceChooser(page.id(), "help");
    assert(chooser_log.empty());
  }
  ardia::DeviceChooserHost host;
  host.offers_help = true;
  host.shows = [](content::WebContents* contents) { return contents->shown; };
  host.tell = [](content::WebContents*, base::DictValue state) { told.push_back(std::move(state)); };
  host.opens_settings_itself = [] { return settings_taken; };
  ardia::InstallDeviceChoosers(std::move(host));

  { Page hidden(false, false, false); assert(!hidden.taken && told.empty()); }
  {
    content::WebContents contents;
    auto owned = std::make_unique<ChooserController>();
    base::ScopedClosureRunner blocker(base::OnceClosure([] {}));
    base::OnceClosure close;
    assert(g_ardia_device_chooser(&contents, &owned, &blocker, &close));
    close();
    RunTasks();
    assert(told.size() == 1 && !told[0].flags["open"]);
  }
  {
    Page page(true);
    auto state = told.back();
    assert(state.flags["open"] && state.text["title"] == "site wants to connect" && state.text["okLabel"] == "Connect");
    assert(state.flags["canRefresh"] && state.flags["showSignal"] && !state.flags["adapterOff"] && !state.flags["unauthorized"]);
    assert(state.options.items.size() == 2);
    assert(state.options.items[0].text["name"] == "Keyboard" && state.options.items[0].flags["connected"]);
    assert(state.options.items[1].flags["paired"] && state.options.items[1].numbers["signal"] == 3);
    page.controller->names.push_back(u"Mouse");
    page.controller->view->OnOptionAdded(2);
    assert(told.back().options.items.size() == 3);
    page.controller->view->OnAdapterEnabledChanged(false);
    page.controller->view->OnAdapterAuthorizationChanged(false);
    page.controller->view->OnRefreshStateChanged(true);
    assert(told.back().flags["adapterOff"] && told.back().flags["unauthorized"] && told.back().flags["refreshing"]);
    ardia::ActOnDeviceChooser(page.id(), "refresh");
    ardia::ActOnDeviceChooser(page.id(), "settings");
    settings_taken = true;
    ardia::ActOnDeviceChooser(page.id(), "settings");
    settings_taken = false;
    ardia::ActOnDeviceChooser(page.id(), "nonsense");
    ardia::ActOnDeviceChooser(page.id() + 9, "cancel");
    assert(chooser_log == "refresh settings ");
    const int id = page.id();
    ardia::SelectDevice(id, page.option(2) + 7);
    ardia::SelectDevice(id, 0);
    ardia::SelectDevice(id, -1);
    assert(chooser_log == "refresh settings " && told.back().flags["open"]);
    const int gamepad = page.option(1);
    const int keyboard = page.option(0);
    ardia::SelectDevice(id, gamepad);
    ardia::SelectDevice(id, keyboard);
    ardia::ActOnDeviceChooser(id, "cancel");
    assert(chooser_log == "refresh settings select1 ");
    assert(!told.back().flags["open"] && told.back().options.items.empty());
    page.close();
    RunTasks();
    page.close();
    assert(chooser_log == "refresh settings select1 gone " && page.unblocked);
  }
  {
    Page page;
    const int keyboard = page.option(0), gamepad = page.option(1);
    page.controller->names = {u"Gamepad"};
    page.controller->view->OnOptionRemoved(0);
    assert(page.option(0) == gamepad);
    ardia::SelectDevice(page.id(), keyboard);
    assert(chooser_log.empty() && told.back().flags["open"]);
    page.controller->names = {u"Impostor", u"Gamepad"};
    page.controller->view->OnOptionAdded(0);
    assert(page.option(0) != keyboard && page.option(0) != gamepad && page.option(1) == gamepad);
    ardia::SelectDevice(page.id(), keyboard);
    assert(chooser_log.empty());
    ardia::SelectDevice(page.id(), gamepad);
    assert(chooser_log == "select1 ");
    RunTasks();
  }
  {
    Page page;
    const int first = page.option(0), second = page.option(1);
    page.controller->names = {u"Impostor", u"Other"};
    page.controller->view->OnOptionsInitialized();
    assert(page.option(0) > second);
    page.controller->names = {u"Late"};
    ardia::SelectDevice(page.id(), first);
    ardia::SelectDevice(page.id(), second);
    assert(chooser_log.empty());
    ardia::ActOnDeviceChooser(page.id(), "cancel");
    RunTasks();
  }
  {
    Page page;
    assert(told.back().text["helpLabel"] == "Learn more");
    ardia::ActOnDeviceChooser(page.id(), "help");
    assert(chooser_log == "help ");
    page.controller->help = false;
    page.controller->view->OnRefreshStateChanged(true);
    assert(!told.back().text.contains("helpLabel"));
    ardia::ActOnDeviceChooser(page.id(), "help");
    assert(chooser_log == "help ");
  }
  {
    Page page(false, true);
    assert(!told.back().flags["canRefresh"] && told.back().options.items[0].numbers["signal"] == -1);
    ardia::ActOnDeviceChooser(page.id(), "settings");
    ardia::SelectDevice(page.id(), -1);
    RunTasks();
    assert(chooser_log == "select-none gone ");
  }
  {
    Page page;
    ardia::ActOnDeviceChooser(page.id(), "cancel");
    RunTasks();
    assert(chooser_log == "cancel gone " && page.unblocked);
  }
  {
    Page page;
    page.close();
    RunTasks();
    assert(chooser_log == "gone " && page.unblocked && !told.back().flags["open"]);
  }
}
'''


class DeviceChooserTests(unittest.TestCase):
    def test_every_answer_update_and_close_against_stubs(self):
        with tempfile.TemporaryDirectory(prefix='ardia-device-choosers-') as scratch:
            root = pathlib.Path(scratch)
            for name, content in CHOOSER_STUBS.items():
                path = root / 'stubs' / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            (root / 'main.cc').write_text(MAIN)
            built = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-O1', '-fsanitize=address,undefined',
                 '-Wall', '-Wextra', '-Werror', '-Wno-unused-parameter',
                 '-I', str(root / 'stubs'), '-I', str(SOURCE),
                 str(SOURCE / 'chrome/browser/ardia/ac_device_choosers.cc'), str(root / 'main.cc'),
                 '-o', str(root / 'choosers')],
                capture_output=True, text=True, timeout=180)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(root / 'choosers')], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
