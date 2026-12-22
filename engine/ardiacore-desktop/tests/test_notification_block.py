import os
import pathlib
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parents[3]
SOURCE = REPO / 'engine/ardiacore-desktop/src'

STUBS = {
    'base/functional/bind.h': r'''
#pragma once
#include <functional>
#include "base/memory/weak_ptr.h"
namespace base {
using OnceClosure = std::function<void()>;
template <class T> OnceClosure BindOnce(void (T::*method)(), WeakPtr<T> target) {
  return [=] { if (T* live = target.get()) (live->*method)(); };
}
}
''',
    'base/location.h': '#pragma once\n#define FROM_HERE 0\n',
    'base/memory/raw_ptr.h': '#pragma once\ntemplate <class T> using raw_ptr = T*;\n',
    'base/memory/weak_ptr.h': r'''
#pragma once
#include <memory>
namespace base {
template <class T> struct WeakPtr {
  std::weak_ptr<T*> live;
  T* get() const { auto held = live.lock(); return held ? *held : nullptr; }
};
template <class T> struct WeakPtrFactory {
  std::shared_ptr<T*> live;
  explicit WeakPtrFactory(T* target) : live(std::make_shared<T*>(target)) {}
  WeakPtr<T> GetWeakPtr() { return {live}; }
};
}
''',
    'base/task/sequenced_task_runner.h': r'''
#pragma once
#include <vector>
#include "base/functional/bind.h"
namespace base {
inline std::vector<OnceClosure> tasks;
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() { static SequencedTaskRunner runner; return &runner; }
  void PostTask(int, OnceClosure task) { tasks.push_back(task); }
};
}
''',
    'components/permissions/permission_prompt.h': r'''
#pragma once
#include <memory>
#include <optional>
#include <variant>
#include <vector>
#include "components/permissions/permission_request.h"
#include "ui/gfx/geometry/rect.h"
using PromptOptions = std::variant<std::monostate, int>;
namespace permissions {
enum class PermissionPromptDisposition { CUSTOM_MODAL_DIALOG };
enum class ElementAnchoredBubbleVariant { kAsk };
namespace feature_params { enum class PermissionElementPromptPosition { kNear }; }
struct PermissionPrompt {
  enum class TabSwitchingBehavior { kKeepPromptAlive };
  struct Delegate {
    std::vector<std::unique_ptr<PermissionRequest>> requests;
    PermissionPrompt* current = nullptr;
    int denials = 0;
    const std::vector<std::unique_ptr<PermissionRequest>>& Requests() { return requests; }
    PermissionPrompt* GetCurrentPrompt() { return current; }
    void Deny(const PromptOptions&) { ++denials; }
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
#include "components/permissions/request_type.h"
namespace permissions {
struct PermissionRequest { RequestType type; RequestType request_type() const { return type; } };
}
''',
    'components/permissions/permission_uma_constants.h': '#pragma once\n',
    'components/permissions/request_type.h': r'''
#pragma once
namespace permissions { enum class RequestType { kNotifications, kGeolocation }; }
''',
    'ui/gfx/geometry/rect.h': '#pragma once\nnamespace gfx { struct Rect {}; }\n',
}

MAIN = r'''
#include "ardia/desktop/ac_desktop_notification_block.h"
#include <cassert>
#include <utility>
#include "base/task/sequenced_task_runner.h"
using permissions::PermissionPrompt;
using permissions::RequestType;
using ardia::desktop::MaybeBlockNotificationRequest;

PermissionPrompt::Delegate Asking(std::vector<RequestType> types) {
  PermissionPrompt::Delegate delegate;
  for (RequestType type : types) {
    delegate.requests.push_back(std::make_unique<permissions::PermissionRequest>(permissions::PermissionRequest{type}));
  }
  return delegate;
}

void RunTasks() {
  auto tasks = std::exchange(base::tasks, {});
  for (auto& task : tasks) task();
}

int main() {
  auto notifications = Asking({RequestType::kNotifications});
  assert(!MaybeBlockNotificationRequest(&notifications));

  ardia::desktop::SetDesktopBlockNotificationRequests(true);
  assert(!MaybeBlockNotificationRequest(nullptr));
  for (auto types : std::vector<std::vector<RequestType>>{
           {}, {RequestType::kGeolocation}, {RequestType::kNotifications, RequestType::kGeolocation}}) {
    auto other = Asking(types);
    assert(!MaybeBlockNotificationRequest(&other));
  }
  assert(base::tasks.empty());

  auto prompt = MaybeBlockNotificationRequest(&notifications);
  assert(prompt && notifications.denials == 0);
  notifications.current = prompt.get();
  RunTasks();
  assert(notifications.denials == 1);

  prompt = MaybeBlockNotificationRequest(&notifications);
  notifications.current = nullptr;
  RunTasks();
  assert(notifications.denials == 1);

  prompt = MaybeBlockNotificationRequest(&notifications);
  notifications.current = prompt.get();
  prompt.reset();
  RunTasks();
  assert(notifications.denials == 1);

  ardia::desktop::SetDesktopBlockNotificationRequests(false);
  assert(!MaybeBlockNotificationRequest(&notifications));
}
'''


class NotificationBlockTests(unittest.TestCase):
    def test_only_notification_requests_are_denied_and_only_while_the_setting_is_on(self):
        with tempfile.TemporaryDirectory(prefix='ardia-notification-block-') as scratch:
            root = pathlib.Path(scratch)
            for name, content in STUBS.items():
                path = root / 'stubs' / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            (root / 'main.cc').write_text(MAIN)
            built = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror',
                 '-I', str(root / 'stubs'), '-I', str(SOURCE),
                 str(SOURCE / 'ardia/desktop/ac_desktop_notification_block.cc'), str(root / 'main.cc'),
                 '-o', str(root / 'block')],
                capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(root / 'block')], capture_output=True, text=True, timeout=30)
            self.assertEqual(ran.returncode, 0, ran.stderr)

    def test_both_gpui_hosts_block_before_chromium_asks_and_after_the_agent_answers(self):
        linux = (REPO / 'engine/ardiacore-linux/src/ardia/linux/ac_linux_permission_prompts.cc').read_text()
        windows = (REPO / 'scripts/windows/engine/src/ardia/win/main.cc').read_text()
        for source, start in ((linux, 'CreateAgentOnlyPrompt('), (windows, 'void InstallWinAgentHooks()')):
            hook = source[source.index(start):]
            hook = hook[:hook.index('\n}\n')]
            agent = hook.index('MaybeCreateAgentPermissionPrompt(')
            block = hook.index('MaybeBlockNotificationRequest(delegate)')
            self.assertLess(agent, block)
            self.assertLess(block, hook.index('*default_handling = true;'))


if __name__ == '__main__':
    unittest.main()
