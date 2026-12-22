import os
import pathlib
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve()
SOURCE = HERE.parents[4]

STUBS = {
    'base/functional/callback.h': r'''
#pragma once
#include <functional>
namespace base {
template <class T> struct Callback : std::function<T> {
  using std::function<T>::function;
  template <class... A> auto Run(A&&... a) const { return (*this)(std::forward<A>(a)...); }
};
template <class T> using OnceCallback = Callback<T>;
template <class T> using RepeatingCallback = Callback<T>;
using OnceClosure = Callback<void()>;
}
''',
    'base/functional/bind.h': r'''
#pragma once
#include <memory>
#include <type_traits>
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
namespace base {
template <class T, class R, class... P, class... A>
auto BindOnce(R (T::*method)(P...), WeakPtr<T> target, A... a) {
  auto held = std::make_shared<std::tuple<A...>>(std::move(a)...);
  return [=] {
    if (T* live = target.get()) {
      std::apply([&](auto&... x) { (live->*method)(std::move(x)...); }, *held);
    }
  };
}
template <class F, class... A>
  requires(!std::is_member_function_pointer_v<F>)
auto BindOnce(F f, A... a) {
  auto held = std::make_shared<std::tuple<A...>>(std::move(a)...);
  return [=] { std::apply([&](auto&... x) { f(std::move(x)...); }, *held); };
}
}
''',
    'base/location.h': '#pragma once\n#define FROM_HERE 0\n',
    'base/memory/ptr_util.h': '#pragma once\n#include <memory>\nnamespace base { template <class T> std::unique_ptr<T> WrapUnique(T* p) { return std::unique_ptr<T>(p); } }\n',
    'base/memory/raw_ptr.h': '#pragma once\ntemplate <class T> using raw_ptr = T*;\n',
    'base/memory/weak_ptr.h': r'''
#pragma once
#include <memory>
namespace base {
template <class T> struct WeakPtr {
  std::weak_ptr<T*> live;
  T* get() const { auto held = live.lock(); return held ? *held : nullptr; }
  T* operator->() const { return get(); }
  explicit operator bool() const { return get(); }
};
template <class T> struct WeakPtrFactory {
  std::shared_ptr<T*> live;
  explicit WeakPtrFactory(T* target) : live(std::make_shared<T*>(target)) {}
  WeakPtr<T> GetWeakPtr() { return {live}; }
};
}
''',
    'base/no_destructor.h': r'''
#pragma once
namespace base {
template <class T> struct NoDestructor { T value; T& operator*() { return value; } T* operator->() { return &value; } };
}
''',
    'base/strings/string_number_conversions.h': '#pragma once\n#include <string>\nnamespace base { inline std::string NumberToString(int n) { return std::to_string(n); } }\n',
    'base/task/single_thread_task_runner.h': r'''
#pragma once
#include <vector>
#include "base/functional/callback.h"
namespace base {
inline std::vector<OnceClosure> tasks;
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() { static SingleThreadTaskRunner runner; return &runner; }
  void PostTask(int, OnceClosure task) { tasks.push_back(std::move(task)); }
};
}
''',
    'base/values.h': r'''
#pragma once
#include <map>
#include <string>
#include <vector>
namespace base {
struct ListValue {
  std::vector<std::string> items;
  ListValue& Append(const std::string& item) { items.push_back(item); return *this; }
};
struct DictValue {
  std::map<std::string, std::string> text;
  std::map<std::string, ListValue> lists;
  std::map<std::string, bool> flags;
  void Set(const std::string& key, const std::string& value) { text[key] = value; }
  void Set(const std::string& key, ListValue value) { lists[key] = std::move(value); }
  void Set(const std::string& key, bool value) { flags[key] = value; }
};
}
''',
    'chrome/browser/ardia/ac_cli_tab_interceptors.h': r'''
#pragma once
#include <memory>
#include "components/permissions/permission_prompt.h"
namespace ardia {
inline bool agent_drives = false;
struct AgentPrompt : permissions::PermissionPrompt {
  bool UpdateAnchor() override { return true; }
  TabSwitchingBehavior GetTabSwitchingBehavior() override { return TabSwitchingBehavior::kKeepPromptAlive; }
  permissions::PermissionPromptDisposition GetPromptDisposition() const override { return {}; }
  bool IsAskPrompt() const override { return true; }
  std::optional<gfx::Rect> GetViewBoundsInScreen() const override { return {}; }
  std::vector<permissions::ElementAnchoredBubbleVariant> GetPromptVariants() const override { return {}; }
  std::optional<permissions::feature_params::PermissionElementPromptPosition> GetPromptPosition() const override { return {}; }
};
inline std::unique_ptr<permissions::PermissionPrompt> MaybeCreateAgentPermissionPrompt(
    content::WebContents*, permissions::PermissionPrompt::Delegate*) {
  return agent_drives ? std::make_unique<AgentPrompt>() : nullptr;
}
}
''',
    'chrome/browser/file_system_access/file_system_access_permission_request_manager.h': r'''
#pragma once
#include "url/origin.h"
struct FileSystemAccessPermissionRequestManager { struct RequestData { url::Origin origin; }; };
''',
    'chrome/browser/permissions/system/system_permission_settings.h': r'''
#pragma once
#include <vector>
#include "base/functional/callback.h"
#include "components/content_settings/core/common/content_settings_types.h"
namespace system_permission_settings {
inline bool can_prompt = false;
inline std::vector<base::OnceClosure> asked;
inline bool CanPrompt(ContentSettingsType) { return can_prompt; }
inline void Request(ContentSettingsType, base::OnceClosure done) { asked.push_back(std::move(done)); }
}
''',
    'components/content_settings/core/common/content_settings_types.h': '#pragma once\nenum class ContentSettingsType { kTemporary, kLasting };\n',
    'components/permissions/embedded_permission_prompt_flow_model.h': r'''
#pragma once
namespace permissions {
struct EmbeddedPermissionPromptFlowModel {
  enum class Variant { kUninitialized, kAsk, kPreviouslyGranted, kPreviouslyDenied, kOsPrompt, kOsSystemSettings, kAdministratorGranted, kAdministratorDenied };
  Variant variant;
  Variant prompt_variant() const { return variant; }
};
}
''',
    'components/permissions/permission_prompt.h': r'''
#pragma once
#include <memory>
#include <optional>
#include <string>
#include <variant>
#include <vector>
#include "components/permissions/embedded_permission_prompt_flow_model.h"
#include "components/permissions/permission_request.h"
#include "url/origin.h"
namespace content { class WebContents; }
namespace gfx { struct Rect {}; }
using PromptOptions = std::variant<std::monostate, int>;
namespace permissions {
enum class PermissionAction { GRANTED_ONCE, DENIED, DISMISSED };
enum class PermissionPromptDisposition { CUSTOM_MODAL_DIALOG };
enum class ElementAnchoredBubbleVariant { kAsk };
namespace feature_params { enum class PermissionElementPromptPosition { kNear }; }
struct PermissionPrompt {
  enum class TabSwitchingBehavior { kKeepPromptAlive };
  struct Delegate {
    std::vector<std::unique_ptr<PermissionRequest>> requests;
    std::optional<EmbeddedPermissionPromptFlowModel> flow;
    bool displayed = false;
    const PermissionPrompt* current = nullptr;
    std::string log;
    const std::vector<std::unique_ptr<PermissionRequest>>& Requests() const { return requests; }
    GURL GetRequestingOrigin() const { return {"https://site.example/"}; }
    const PermissionPrompt* GetCurrentPrompt() const { return current; }
    EmbeddedPermissionPromptFlowModel* GetEmbeddedPromptFlowModel() { return flow ? &*flow : nullptr; }
    bool WasCurrentRequestAlreadyDisplayed() { return displayed; }
    void Accept(const PromptOptions&) { log += "accept "; }
    void AcceptThisTime(const PromptOptions&) { log += "once "; }
    void Deny(const PromptOptions&) { log += "deny "; }
    void Dismiss(const PromptOptions&) { log += "dismiss "; }
    void Ignore(const PromptOptions&) { log += "ignore "; }
    void AdvanceOrFinalizeEmbeddedPromptFlow() { log += "advance "; }
  };
  virtual ~PermissionPrompt() = default;
  virtual bool UpdateAnchor() = 0;
  virtual TabSwitchingBehavior GetTabSwitchingBehavior() = 0;
  virtual PermissionPromptDisposition GetPromptDisposition() const = 0;
  virtual bool IsAskPrompt() const = 0;
  virtual std::optional<gfx::Rect> GetViewBoundsInScreen() const = 0;
  virtual std::vector<ElementAnchoredBubbleVariant> GetPromptVariants() const = 0;
  virtual std::optional<feature_params::PermissionElementPromptPosition> GetPromptPosition() const = 0;
};
}
''',
    'components/permissions/permission_request.h': r'''
#pragma once
#include "components/content_settings/core/common/content_settings_types.h"
#include "components/permissions/request_type.h"
namespace permissions {
struct PermissionRequest {
  RequestType type;
  ContentSettingsType setting;
  RequestType request_type() const { return type; }
  ContentSettingsType GetContentSettingsType() const { return setting; }
};
}
''',
    'components/permissions/permission_uma_constants.h': '#pragma once\n',
    'components/permissions/permission_util.h': r'''
#pragma once
#include "components/content_settings/core/common/content_settings_types.h"
namespace permissions {
struct PermissionUtil { static bool DoesSupportTemporaryGrants(ContentSettingsType t) { return t == ContentSettingsType::kTemporary; } };
}
''',
    'components/permissions/request_type.h': r'''
#pragma once
namespace permissions {
enum class RequestType { kCameraStream, kMicStream, kCameraPanTiltZoom, kGeolocation, kNotifications, kClipboard, kMidiSysex, kMultipleDownloads, kLocalFonts, kIdleDetection, kStorageAccess, kWindowManagement, kFileSystemAccess, kKeyboardLock, kPointerLock, kRegisterProtocolHandler, kSensors, kLocalNetwork, kLoopbackNetwork, kVrSession, kArSession, kHandTracking, kIdentityProvider, kWebAppInstallation, kCapturedSurfaceControl, kDiskQuota, kUnnamed };
}
''',
    'content/public/browser/navigation_handle.h': r'''
#pragma once
#include "url/origin.h"
namespace content {
struct NavigationHandle {
  GURL from, to;
  bool IsInPrimaryMainFrame() { return true; }
  bool HasCommitted() { return true; }
  GURL GetPreviousPrimaryMainFrameURL() { return from; }
  GURL GetURL() { return to; }
};
}
''',
    'content/public/browser/web_contents.h': r'''
#pragma once
#include "base/memory/weak_ptr.h"
namespace content {
class WebContentsObserver;
class WebContents {
 public:
  bool shown = true;
  WebContentsObserver* observer = nullptr;
  base::WeakPtrFactory<WebContents> weak{this};
  base::WeakPtr<WebContents> GetWeakPtr() { return weak.GetWeakPtr(); }
};
}
''',
    'content/public/browser/web_contents_observer.h': r'''
#pragma once
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/web_contents.h"
namespace content {
class WebContentsObserver {
 public:
  explicit WebContentsObserver(WebContents* contents) { Observe(contents); }
  virtual ~WebContentsObserver() { Observe(nullptr); }
  virtual void DidFinishNavigation(NavigationHandle*) {}
  virtual void WebContentsDestroyed() {}
  WebContents* web_contents() const { return contents_; }
 protected:
  void Observe(WebContents* contents) {
    if (contents_) contents_->observer = nullptr;
    contents_ = contents;
    if (contents_) contents_->observer = this;
  }
 private:
  WebContents* contents_ = nullptr;
};
}
''',
    'url/origin.h': r'''
#pragma once
#include <string>
struct GURL { std::string text; const std::string& spec() const { return text; } };
namespace url {
struct Origin { std::string text; GURL GetURL() const { return {text}; } };
inline bool IsSameOriginWith(const GURL& a, const GURL& b) { return a.text == b.text; }
}
''',
}

MAIN = r'''
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include <cassert>
#include <functional>
#include <utility>
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/ardia/ac_cli_tab_interceptors.h"
#include "chrome/browser/file_system_access/file_system_access_permission_request_manager.h"
#include "chrome/browser/permissions/system/system_permission_settings.h"
#include "content/public/browser/web_contents_observer.h"

using permissions::PermissionAction;
using permissions::PermissionPrompt;
using permissions::RequestType;
using Variant = permissions::EmbeddedPermissionPromptFlowModel::Variant;

std::unique_ptr<PermissionPrompt> (*g_ardia_create_permission_prompt)(content::WebContents*, PermissionPrompt::Delegate*, bool*) = nullptr;
bool (*g_ardia_file_system_restore_prompt)(const FileSystemAccessPermissionRequestManager::RequestData&, base::OnceCallback<void(PermissionAction)>&, content::WebContents*) = nullptr;

std::vector<base::DictValue> asked;
std::vector<std::string> dismissed;
bool host_takes_it = true;

void RunTasks() {
  while (!base::tasks.empty()) {
    auto tasks = std::exchange(base::tasks, {});
    for (auto& task : tasks) task();
  }
}

struct Page {
  content::WebContents contents;
  PermissionPrompt::Delegate delegate;
  std::unique_ptr<PermissionPrompt> prompt;
  bool chromium_asks = false;
  explicit Page(std::vector<std::pair<RequestType, ContentSettingsType>> wanted = {{RequestType::kNotifications, ContentSettingsType::kLasting}}) {
    for (auto [type, setting] : wanted) {
      delegate.requests.push_back(std::make_unique<permissions::PermissionRequest>(permissions::PermissionRequest{type, setting}));
    }
  }
  void Open() {
    prompt = g_ardia_create_permission_prompt(&contents, &delegate, &chromium_asks);
    delegate.current = prompt.get();
  }
};

std::string Answered(ContentSettingsType setting, const char* result, bool remember, std::optional<Variant> variant = {}) {
  Page page({{RequestType::kCameraStream, setting}});
  if (variant) page.delegate.flow = {*variant};
  page.Open();
  RunTasks();
  ardia::ResolvePermissionPrompt(asked.back().text["id"], result, remember);
  ardia::ResolvePermissionPrompt(asked.back().text["id"], "accept", true);
  assert(page.delegate.log.empty());
  RunTasks();
  const auto before = dismissed.size();
  page.prompt.reset();
  RunTasks();
  assert(dismissed.size() == before);
  return page.delegate.log;
}

std::string Stepped(Variant variant, bool displayed) {
  Page page;
  page.delegate.flow = {variant};
  page.delegate.displayed = displayed;
  const auto before = asked.size();
  page.Open();
  RunTasks();
  return page.delegate.log + (asked.size() > before ? "asked" : "");
}

void AOneTimeYesNeverBecomesALastingOne() {
  constexpr auto kTemporary = ContentSettingsType::kTemporary;
  constexpr auto kLasting = ContentSettingsType::kLasting;
  using Wanted = std::vector<std::pair<RequestType, ContentSettingsType>>;
  for (auto [wanted, variant, temporary] : std::vector<std::tuple<Wanted, std::optional<Variant>, bool>>{
           {{{RequestType::kCameraStream, kTemporary}}, {}, true},
           {{{RequestType::kCameraStream, kTemporary}, {RequestType::kMicStream, kTemporary}}, {}, true},
           {{{RequestType::kNotifications, kLasting}}, {}, false},
           {{{RequestType::kCameraStream, kTemporary}, {RequestType::kNotifications, kLasting}}, {}, false},
           {{{RequestType::kCameraStream, kTemporary}, {RequestType::kUnnamed, kLasting}}, {}, false},
           {{{RequestType::kCameraStream, kTemporary}}, Variant::kPreviouslyGranted, false}}) {
    Page page(wanted);
    if (variant) page.delegate.flow = {*variant};
    page.Open();
    RunTasks();
    assert(asked.back().flags.at("temporary") == temporary);
    ardia::ResolvePermissionPrompt(asked.back().text["id"], "accept", false);
    RunTasks();
    assert(page.delegate.log == (temporary ? "once " : "dismiss "));
  }
  assert(Answered(kLasting, "deny", true) == "deny ");
  assert(Answered(kLasting, "deny", false) == "dismiss ");
  assert(Answered(kLasting, "dismiss", true) == "dismiss ");
  assert(Answered(kLasting, "nonsense", true) == "dismiss ");
  assert(Answered(kLasting, "accept", true, Variant::kPreviouslyGranted) == "dismiss ");
  assert(Answered(kLasting, "deny", true, Variant::kPreviouslyGranted) == "deny ");
}

int main() {
  ardia::PermissionPromptHost host;
  host.shows = [](content::WebContents* contents) { return contents->shown; };
  host.ask = [](content::WebContents*, base::DictValue request) {
    if (host_takes_it) asked.push_back(std::move(request));
    return host_takes_it;
  };
  host.dismissed = [](const std::string& id) { dismissed.push_back(id); };
  ardia::InstallPermissionPrompts(std::move(host));

  {
    Page page({{RequestType::kCameraStream, {}}, {RequestType::kMicStream, {}}, {RequestType::kLocalNetwork, {}},
               {RequestType::kLoopbackNetwork, {}}, {RequestType::kUnnamed, {}}});
    page.Open();
    assert(page.prompt && !page.chromium_asks && asked.empty());
    RunTasks();
    assert(asked.size() == 1);
    assert(asked[0].text["origin"] == "https://site.example/");
    assert((asked[0].lists["permissions"].items == std::vector<std::string>{"camera", "microphone", "localNetwork"}));
    const std::string id = asked[0].text["id"];
    page.prompt.reset();
    RunTasks();
    assert(dismissed == std::vector<std::string>{id});
    ardia::ResolvePermissionPrompt(id, "accept", true);
    RunTasks();
    assert(page.delegate.log.empty());
  }
  {
    Page page;
    page.contents.shown = false;
    page.Open();
    assert(!page.prompt && page.chromium_asks);
    ardia::agent_drives = true;
    page.Open();
    assert(dynamic_cast<ardia::AgentPrompt*>(page.prompt.get()) && !page.chromium_asks);
    ardia::agent_drives = false;
  }
  {
    Page page;
    host_takes_it = false;
    page.Open();
    RunTasks();
    assert(page.delegate.log == "ignore ");
    const auto before = dismissed.size();
    page.prompt.reset();
    RunTasks();
    assert(dismissed.size() == before);
    host_takes_it = true;
  }
  {
    Page page;
    page.Open();
    RunTasks();
    page.delegate.current = nullptr;
    ardia::ResolvePermissionPrompt(asked.back().text["id"], "accept", true);
    RunTasks();
    assert(page.delegate.log.empty());
  }

  constexpr auto kTemporary = ContentSettingsType::kTemporary;
  constexpr auto kLasting = ContentSettingsType::kLasting;
  assert(Answered(kTemporary, "accept", false) == "once ");
  assert(Answered(kTemporary, "accept", true) == "accept ");
  assert(Answered(kLasting, "accept", false) == "dismiss ");
  assert(Answered(kLasting, "accept", true) == "accept ");
  assert(Answered(kTemporary, "accept", false, Variant::kPreviouslyDenied) == "once ");
  assert(Answered(kTemporary, "accept", false, Variant::kPreviouslyGranted) == "dismiss ");

  AOneTimeYesNeverBecomesALastingOne();

  for (Variant variant : {Variant::kAsk, Variant::kPreviouslyDenied, Variant::kPreviouslyGranted}) {
    assert(Stepped(variant, false) == "asked");
    assert(Stepped(variant, true) == "dismiss ");
  }
  for (Variant variant : {Variant::kOsSystemSettings, Variant::kAdministratorGranted, Variant::kAdministratorDenied, Variant::kUninitialized}) {
    assert(Stepped(variant, false) == "dismiss ");
  }
  assert(Stepped(Variant::kOsPrompt, false) == "advance ");
  {
    Page page({{RequestType::kCameraStream, {}}, {RequestType::kMicStream, {}}});
    page.delegate.flow = {Variant::kOsPrompt};
    system_permission_settings::can_prompt = true;
    page.Open();
    RunTasks();
    assert(system_permission_settings::asked.size() == 2);
    system_permission_settings::can_prompt = false;
    system_permission_settings::asked[0]();
    assert(page.delegate.log.empty());
    system_permission_settings::asked[1]();
    assert(page.delegate.log == "advance ");
  }

  auto restore = [](content::WebContents* contents, std::optional<PermissionAction>* got) {
    base::OnceCallback<void(PermissionAction)> done = [got](PermissionAction action) { *got = action; };
    return g_ardia_file_system_restore_prompt({{"https://files.example"}}, done, contents);
  };
  for (auto [result, remember, action] : std::vector<std::tuple<std::string, bool, PermissionAction>>{
           {"accept", false, PermissionAction::GRANTED_ONCE}, {"deny", true, PermissionAction::DENIED},
           {"deny", false, PermissionAction::DISMISSED}}) {
    content::WebContents contents;
    std::optional<PermissionAction> got;
    assert(restore(&contents, &got));
    RunTasks();
    assert(asked.back().lists["permissions"].items == std::vector<std::string>{"fileSystem"});
    assert(!asked.back().flags.contains("temporary"));
    ardia::ResolvePermissionPrompt(asked.back().text["id"], result, remember);
    RunTasks();
    assert(got == action);
  }
  {
    content::WebContents contents;
    std::optional<PermissionAction> got;
    contents.shown = false;
    assert(!restore(&contents, &got));
    contents.shown = true;
    assert(restore(&contents, &got));
    RunTasks();
    content::NavigationHandle same{{"https://files.example"}, {"https://files.example"}};
    contents.observer->DidFinishNavigation(&same);
    RunTasks();
    assert(!got);
    content::NavigationHandle away{{"https://files.example"}, {"https://other.example"}};
    contents.observer->DidFinishNavigation(&away);
    const std::string id = asked.back().text["id"];
    RunTasks();
    assert(got == PermissionAction::DISMISSED && dismissed.back() == id);
    got.reset();
    host_takes_it = false;
    assert(restore(&contents, &got));
    RunTasks();
    assert(got == PermissionAction::DISMISSED);
  }
}
'''


class PermissionPromptTests(unittest.TestCase):
    def test_every_answer_step_and_teardown_against_stubs(self):
        with tempfile.TemporaryDirectory(prefix='ardia-permission-prompts-') as scratch:
            root = pathlib.Path(scratch)
            for name, content in STUBS.items():
                path = root / 'stubs' / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            (root / 'main.cc').write_text(MAIN)
            built = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-O1', '-fsanitize=address,undefined',
                 '-Wall', '-Wextra', '-Werror',
                 '-I', str(root / 'stubs'), '-I', str(SOURCE),
                 str(SOURCE / 'chrome/browser/ardia/ac_permission_prompts.cc'), str(root / 'main.cc'),
                 '-o', str(root / 'prompts')],
                capture_output=True, text=True, timeout=180)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(root / 'prompts')], capture_output=True, text=True, timeout=60)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
