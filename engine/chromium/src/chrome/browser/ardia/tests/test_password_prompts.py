import os
import pathlib
import subprocess
import tempfile
import unittest

from test_device_choosers import CHOOSER_STUBS
from test_permission_prompts import SOURCE, STUBS as SHARED_STUBS

STUBS = {
    **{name: SHARED_STUBS[name] for name in (
        'base/functional/bind.h', 'base/functional/callback.h', 'base/location.h', 'base/no_destructor.h',
        'base/task/single_thread_task_runner.h')},
    'base/memory/weak_ptr.h': SHARED_STUBS['base/memory/weak_ptr.h'].replace(
        'std::weak_ptr<T*> live;', 'std::weak_ptr<T*> live;\n  WeakPtr(std::nullptr_t = nullptr) {}\n  WeakPtr(std::shared_ptr<T*> held) : live(held) {}'),
    'base/strings/utf_string_conversions.h': CHOOSER_STUBS['base/strings/utf_string_conversions.h'],
    'base/values.h': r'''
#pragma once
#include <map>
#include <string>
#include <string_view>
#include <vector>
namespace base {
struct ListValue { std::vector<std::string> items; void Append(std::string item) { items.push_back(std::move(item)); } };
struct DictValue {
  std::map<std::string, std::string> text;
  std::map<std::string, int> numbers;
  std::map<std::string, ListValue> lists;
  void Set(std::string_view key, std::string_view value) { text[std::string(key)] = value; }
  void Set(std::string_view key, int value) { numbers[std::string(key)] = value; }
  void Set(std::string_view key, ListValue value) { lists[std::string(key)] = std::move(value); }
};
}
''',
    'url/origin.h': r'''
#pragma once
#include <string>
namespace url { struct Origin { std::string text; std::string Serialize() const { return text; } }; }
''',
    'content/public/browser/web_contents.h': '#pragma once\nnamespace content { enum class Visibility { HIDDEN, VISIBLE }; class WebContents { public: void* model = nullptr; Visibility visibility = Visibility::VISIBLE; bool closing = false; Visibility GetVisibility() const { return visibility; } bool IsBeingDestroyed() const { return closing; } }; }\n',
    'ardia/core/ac_hooks.h': '#pragma once\nnamespace content { class WebContents; }\nextern bool (*g_ardia_password_bubble)(content::WebContents*);\n',
    'components/password_manager/core/browser/password_string.h': r'''
#pragma once
#include <string>
namespace password_manager {
struct PasswordString {
  std::u16string text;
  explicit PasswordString(std::u16string&& value) : text(std::move(value)) {}
  size_t size() const { return text.size(); }
};
}
''',
    'components/password_manager/core/browser/password_form.h': r'''
#pragma once
#include "components/password_manager/core/browser/password_string.h"
namespace password_manager {
struct SchemeHostPort { std::string text; bool IsValid() const { return !text.empty(); } std::string Serialize() const { return text; } };
struct PasswordForm { std::u16string username_value; PasswordString password_value{u""}; SchemeHostPort federation_origin; };
}
''',
    'components/password_manager/core/common/password_manager_ui.h': r'''
#pragma once
namespace password_manager::ui {
enum State { INACTIVE_STATE, PENDING_PASSWORD_STATE, PENDING_PASSWORD_UPDATE_STATE, SAVE_CONFIRMATION_STATE, UPDATE_CONFIRMATION_STATE, MANAGE_STATE };
}
''',
    'chrome/browser/ui/passwords/passwords_model_delegate.h': r'''
#pragma once
#include <memory>
#include <string>
#include <vector>
#include "base/memory/weak_ptr.h"
#include "components/password_manager/core/browser/password_form.h"
#include "components/password_manager/core/common/password_manager_ui.h"
#include "content/public/browser/web_contents.h"
#include "url/origin.h"
struct PasswordsModelDelegate {
  password_manager::ui::State state = password_manager::ui::INACTIVE_STATE;
  password_manager::PasswordForm pending;
  std::vector<std::unique_ptr<password_manager::PasswordForm>> forms;
  std::string log;
  base::WeakPtrFactory<PasswordsModelDelegate> weak{this};
  password_manager::ui::State GetState() const { return state; }
  url::Origin GetOrigin() const { return {"https://shop.test"}; }
  const password_manager::PasswordForm& GetPendingPassword() const { return pending; }
  const std::vector<std::unique_ptr<password_manager::PasswordForm>>& GetCurrentForms() const { return forms; }
  void SavePassword(const std::u16string& name, const password_manager::PasswordString& password) {
    log += "save:" + std::string(name.begin(), name.end()) + ":" + std::string(password.text.begin(), password.text.end()) + " ";
  }
  void NeverSavePassword() { log += "never "; }
  void OnNopeUpdateClicked() { log += "nope "; }
  void OnBubbleShown() { log += "shown "; }
  void OnBubbleHidden() { log += "hidden "; }
};
inline base::WeakPtr<PasswordsModelDelegate> PasswordsModelDelegateFromWebContents(content::WebContents* contents) {
  auto* model = static_cast<PasswordsModelDelegate*>(contents->model);
  return model ? model->weak.GetWeakPtr() : base::WeakPtr<PasswordsModelDelegate>();
}
''',
}

MAIN = r'''
#include "chrome/browser/ardia/ac_password_prompts.h"
#include <cassert>
#include <utility>
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/ui/passwords/passwords_model_delegate.h"
using namespace password_manager::ui;

bool (*g_ardia_password_bubble)(content::WebContents*) = nullptr;

int main() {
  bool ours = false;
  std::vector<base::DictValue> told;
  PasswordsModelDelegate model;
  content::WebContents tab, bare;
  tab.model = &model;
  model.pending.username_value = u"sam";
  model.pending.password_value = password_manager::PasswordString(u"secret");
  model.pending.federation_origin.text = "https://id.test";
  model.forms.push_back(std::make_unique<password_manager::PasswordForm>());
  model.forms.push_back(std::make_unique<password_manager::PasswordForm>());
  model.forms.back()->username_value = u"alex";

  ardia::PasswordPromptHost host;
  host.shows = [&](content::WebContents*) { return ours; };
  host.tell = [&](content::WebContents* contents, base::DictValue prompt) {
    assert(contents == &tab);
    told.push_back(std::move(prompt));
  };
  ardia::InstallPasswordPrompts(std::move(host));

  model.state = PENDING_PASSWORD_STATE;
  assert(!g_ardia_password_bubble(&tab) && !g_ardia_password_bubble(nullptr));
  ours = true;
  assert(!g_ardia_password_bubble(&bare));
  for (State quiet : {INACTIVE_STATE, MANAGE_STATE}) {
    model.state = quiet;
    assert(!g_ardia_password_bubble(&tab) && !ardia::OpenPasswordPrompt(&tab));
  }
  assert(told.empty() && model.log.empty());

  model.state = PENDING_PASSWORD_STATE;
  assert(g_ardia_password_bubble(&tab));
  assert(std::exchange(model.log, "") == "shown ");
  assert(told.size() == 1);
  assert(told[0].text["state"] == "save" && told[0].text["origin"] == "https://shop.test");
  assert(told[0].text["username"] == "sam" && told[0].text["federation"] == "https://id.test");
  assert(told[0].numbers["passwordLength"] == 6);
  assert(told[0].lists["usernames"].items == std::vector<std::string>{"alex"});
  for (const auto& [key, value] : told[0].text) assert(value.find("secret") == std::string::npos);

  const size_t before = told.size();
  tab.visibility = content::Visibility::HIDDEN;
  ardia::WithdrawPasswordPrompt(&tab);
  tab.visibility = content::Visibility::VISIBLE;
  tab.closing = true;
  ardia::WithdrawPasswordPrompt(&tab);
  tab.closing = false;
  ours = false;
  ardia::WithdrawPasswordPrompt(&tab);
  ardia::WithdrawPasswordPrompt(nullptr);
  ours = true;
  assert(told.size() == before && base::tasks.empty());
  ardia::WithdrawPasswordPrompt(&tab);
  assert(told.size() == before + 1 && told.back().text["state"] == "saved" && told.back().text["username"].empty());
  assert(model.log.empty());
  for (auto& task : std::exchange(base::tasks, {})) std::move(task)();
  assert(std::exchange(model.log, "") == "hidden ");

  auto answer = [&](State state, const char* action, std::u16string name = u"", std::u16string password = u"") {
    model.state = state;
    ardia::ResolvePasswordPrompt(&tab, action, name, password);
    return std::exchange(model.log, "");
  };
  assert(answer(PENDING_PASSWORD_STATE, "save") == "save:sam:secret hidden ");
  assert(answer(PENDING_PASSWORD_STATE, "save", u"kim") == "save:kim:secret hidden ");
  assert(answer(PENDING_PASSWORD_UPDATE_STATE, "update", u"", u"new") == "save:sam:new hidden ");
  assert(answer(PENDING_PASSWORD_STATE, "never") == "never hidden ");
  assert(answer(PENDING_PASSWORD_UPDATE_STATE, "nope") == "nope hidden ");
  assert(answer(PENDING_PASSWORD_STATE, "dismiss") == "hidden ");
  assert(answer(PENDING_PASSWORD_UPDATE_STATE, "never").empty());
  assert(answer(PENDING_PASSWORD_STATE, "nope").empty());
  assert(answer(PENDING_PASSWORD_STATE, "").empty());
  for (const char* late : {"save", "update", "never", "nope"}) {
    assert(answer(INACTIVE_STATE, late).empty());
  }
  ardia::ResolvePasswordPrompt(&bare, "save", u"", u"");
  ardia::ResolvePasswordPrompt(nullptr, "save", u"", u"");

  model.state = SAVE_CONFIRMATION_STATE;
  assert(g_ardia_password_bubble(&tab));
  assert(told.back().text["state"] == "saved" && told.back().text["username"] == "sam");
  assert(std::exchange(model.log, "") == "shown hidden ");
  model.state = UPDATE_CONFIRMATION_STATE;
  assert(ardia::OpenPasswordPrompt(&tab)->text["username"].empty());
}
'''


class PasswordPromptTests(unittest.TestCase):
    def test_prompts_reach_the_app_and_only_fitting_answers_come_back(self):
        with tempfile.TemporaryDirectory(prefix='ardia-password-prompts-') as scratch:
            root = pathlib.Path(scratch)
            for name, content in STUBS.items():
                path = root / 'stubs' / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            (root / 'main.cc').write_text(MAIN)
            built = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                 '-I', str(root / 'stubs'), '-I', str(SOURCE),
                 str(SOURCE / 'chrome/browser/ardia/ac_password_prompts.cc'), str(root / 'main.cc'), '-o', str(root / 'prompts')],
                capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(root / 'prompts')], capture_output=True, text=True, timeout=30)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
