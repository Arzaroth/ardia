import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest
from support import ROOT

PATCHES = ROOT.parent / 'patches'
MONITOR = 'ui/views/input_protection/widget_stationarity_monitor'

UPSTREAM = {
    MONITOR + '.h': r'''#ifndef UI_VIEWS_INPUT_PROTECTION_WIDGET_STATIONARITY_MONITOR_H_
#define UI_VIEWS_INPUT_PROTECTION_WIDGET_STATIONARITY_MONITOR_H_

#include "base/callback_list.h"
#include "base/functional/callback.h"
#include "base/no_destructor.h"
#include "base/scoped_multi_source_observation.h"
#include "base/types/pass_key.h"
#include "ui/views/views_export.h"
#include "ui/views/widget/widget_observer.h"

namespace gfx {
class Rect;
}

namespace views {

class InputEventActivationProtector;
class Widget;

class VIEWS_EXPORT WidgetStationarityMonitor : public WidgetObserver {
 public:
  using StationarityChangedCallbackList = base::RepeatingClosureList;

  WidgetStationarityMonitor(const WidgetStationarityMonitor&) = delete;
  WidgetStationarityMonitor& operator=(const WidgetStationarityMonitor&) =
      delete;

  ~WidgetStationarityMonitor() override;

  static WidgetStationarityMonitor& GetInstance();

  void TrackWidget(Widget& widget);

  base::CallbackListSubscription RegisterStationarityChangedCallback(
      base::PassKey<InputEventActivationProtector>,
      StationarityChangedCallbackList::CallbackType callback);

  base::CallbackListSubscription RegisterStationarityChangedCallbackForTesting(
      StationarityChangedCallbackList::CallbackType callback);

  void OnWidgetBoundsChanged(Widget* widget,
                             const gfx::Rect& new_bounds) override;
  void OnWidgetDestroying(Widget* widget) override;

 private:
  friend class base::NoDestructor<WidgetStationarityMonitor>;

  WidgetStationarityMonitor();

  void NotifyStationaryStateChanged();

  StationarityChangedCallbackList stationarity_changed_callbacks_;
  base::ScopedMultiSourceObservation<Widget, WidgetObserver>
      widget_observations_{this};
};

}

#endif
''',
    MONITOR + '.cc': r'''#include "ui/views/input_protection/widget_stationarity_monitor.h"

#include <utility>

#include "base/no_destructor.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/views/widget/widget.h"

namespace views {

WidgetStationarityMonitor& WidgetStationarityMonitor::GetInstance() {
  static base::NoDestructor<WidgetStationarityMonitor> instance;
  return *instance;
}

WidgetStationarityMonitor::WidgetStationarityMonitor() = default;

WidgetStationarityMonitor::~WidgetStationarityMonitor() = default;

void WidgetStationarityMonitor::TrackWidget(Widget& widget) {
  if (widget_observations_.IsObservingSource(&widget)) {
    return;
  }
  widget_observations_.AddObservation(&widget);
}

void WidgetStationarityMonitor::OnWidgetBoundsChanged(
    Widget* widget,
    const gfx::Rect& new_bounds) {
  NotifyStationaryStateChanged();
}

void WidgetStationarityMonitor::OnWidgetDestroying(Widget* widget) {
  widget_observations_.RemoveObservation(widget);
  NotifyStationaryStateChanged();
}

base::CallbackListSubscription
WidgetStationarityMonitor::RegisterStationarityChangedCallback(
    base::PassKey<InputEventActivationProtector>,
    StationarityChangedCallbackList::CallbackType callback) {
  return stationarity_changed_callbacks_.Add(std::move(callback));
}

base::CallbackListSubscription
WidgetStationarityMonitor::RegisterStationarityChangedCallbackForTesting(
    StationarityChangedCallbackList::CallbackType callback) {
  return stationarity_changed_callbacks_.Add(std::move(callback));
}

void WidgetStationarityMonitor::NotifyStationaryStateChanged() {
  stationarity_changed_callbacks_.Notify();
}

}
''',
}

STUBS = {
    'base/callback_list.h': '''#pragma once
#include <functional>
#include <vector>
namespace base {
struct CallbackListSubscription {};
struct RepeatingClosureList {
  using CallbackType = std::function<void()>;
  std::vector<CallbackType> callbacks;
  CallbackListSubscription Add(CallbackType callback) { callbacks.push_back(callback); return {}; }
  void Notify() { for (auto& callback : callbacks) callback(); }
};
}
''',
    'base/functional/callback.h': '',
    'base/memory/raw_ptr.h': 'template <typename T, int = 0> using raw_ptr = T*;\ninline constexpr int SetExperimental = 0;\n',
    'base/no_destructor.h': '''#pragma once
namespace base {
template <typename T> struct NoDestructor {
  T* value = new T;
  T& operator*() { return *value; }
};
}
''',
    'base/scoped_multi_source_observation.h': '''#pragma once
#include <algorithm>
#include <vector>
namespace base {
template <typename Source, typename Observer> struct ScopedMultiSourceObservation {
  Observer* observer;
  std::vector<Source*> sources;
  bool IsObservingSource(Source* source) const { return std::ranges::find(sources, source) != sources.end(); }
  void AddObservation(Source* source) { sources.push_back(source); source->AddObserver(observer); }
  void RemoveObservation(Source* source) { std::erase(sources, source); source->RemoveObserver(observer); }
};
}
''',
    'base/types/pass_key.h': '#pragma once\nnamespace base { template <typename T> struct PassKey {}; }\n',
    'ui/gfx/geometry/rect.h': '#pragma once\nnamespace gfx { class Rect {}; }\n',
    'ui/views/views_export.h': '#define VIEWS_EXPORT\n',
    'ui/views/widget/widget_observer.h': '''#pragma once
namespace gfx { class Rect; }
namespace views {
class Widget;
struct WidgetObserver {
  virtual ~WidgetObserver() = default;
  virtual void OnWidgetDestroying(Widget*) {}
  virtual void OnWidgetVisibilityChanged(Widget*, bool) {}
  virtual void OnWidgetBoundsChanged(Widget*, const gfx::Rect&) {}
};
}
''',
    'ui/views/widget/widget.h': '''#pragma once
#include <vector>
#include "ui/gfx/geometry/rect.h"
#include "ui/views/widget/widget_observer.h"
namespace views {
struct Widget {
  std::vector<WidgetObserver*> observers;
  bool visible = false;
  bool IsVisible() const { return visible; }
  void AddObserver(WidgetObserver* observer) { observers.push_back(observer); }
  void RemoveObserver(WidgetObserver* observer) { std::erase(observers, observer); }
  void Move() { for (auto* observer : observers) observer->OnWidgetBoundsChanged(this, gfx::Rect()); }
  void SetVisible(bool now) {
    if (visible == now) return;
    visible = now;
    for (auto* observer : observers) observer->OnWidgetVisibilityChanged(this, now);
  }
  void Close() {
    SetVisible(false);
    for (auto* observer : std::vector(observers)) observer->OnWidgetDestroying(this);
  }
};
}
''',
}

HARNESS = r'''#include <cstdio>
#include <string>

#include "ui/views/input_protection/widget_stationarity_monitor.h"
#include "ui/views/widget/widget.h"

int main(int argc, char** argv) {
  long now = 0;
  long dialog_held_since = 0;
  auto& monitor = views::WidgetStationarityMonitor::GetInstance();
  auto held = monitor.RegisterStationarityChangedCallbackForTesting([&] { dialog_held_since = now; });
  views::Widget page;
  for (int i = 1; i < argc; ++i) {
    const std::string step = argv[i];
    now += 1000;
    if (step == "create") {
      monitor.TrackWidget(page);
    } else if (step == "create-visible") {
      page.SetVisible(true);
      monitor.TrackWidget(page);
    } else if (step == "move") {
      page.Move();
    } else if (step == "place") {
      page.Move();
      page.SetVisible(true);
    } else if (step == "hide") {
      page.SetVisible(false);
    } else if (step == "close") {
      page.Close();
    } else {
      return 2;
    }
  }
  now += 200;
  std::puts(now < dialog_held_since + 500 ? "ignored" : "fired");
}
'''


def linux_patches():
    for line in (PATCHES / 'series').read_text().splitlines():
        step = line.split()
        if step[:1] == ['chromium'] and (len(step) < 3 or 'linux' in step[2].split(',')):
            yield step[1], (PATCHES / step[1]).read_text()


def as_the_engine_builds_it(path, text):
    for name, patch in linux_patches():
        for section in patch.split(f'\n+++ b/{path}\n')[1:]:
            section = re.split(r'^(?:--- |diff --git )', section, flags=re.M)[0]
            for hunk in re.split(r'^@@[^\n]*\n', section, flags=re.M)[1:]:
                lines = [line for line in hunk.split('\n') if line]
                old = ''.join(line[1:] + '\n' for line in lines if line[0] in ' -')
                new = ''.join(line[1:] + '\n' for line in lines if line[0] in ' +')
                if text.count(old) != 1:
                    raise AssertionError(f"{name} no longer applies to this test's copy of Chromium's {path}")
                text = text.replace(old, new)
    return text


class DialogClickGuardTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        compiler = shutil.which('clang++') or shutil.which('g++')
        if not compiler:
            raise unittest.SkipTest('no C++ compiler')
        folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        root = pathlib.Path(folder.name)
        files = dict(STUBS)
        files.update({path: as_the_engine_builds_it(path, text) for path, text in UPSTREAM.items()})
        files['check.cc'] = HARNESS
        for path, text in files.items():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text)
        cls.program = root / 'check'
        subprocess.run([compiler, '-std=c++20', f'-I{root}', '-o', str(cls.program),
                        str(root / 'check.cc'), str(root / f'{MONITOR}.cc')], check=True)

    def click_after(self, *steps):
        played = subprocess.run([str(self.program), *steps], capture_output=True, text=True, timeout=60, check=True)
        return played.stdout.strip()

    def test_a_click_200_ms_after_a_page_window_that_was_never_shown_closes_or_moves_fires(self):
        for steps in (('create', 'close'), ('create', 'move'), ('create', 'move', 'close')):
            with self.subTest(steps=steps):
                self.assertEqual(self.click_after(*steps), 'fired',
                                 'a click on Cancel 200 ms after a never shown page window changed was ignored')

    def test_a_click_200_ms_after_a_window_that_was_on_screen_changes_is_still_ignored(self):
        for steps in (('create', 'place'), ('create', 'place', 'move'), ('create', 'place', 'close'),
                      ('create', 'place', 'hide', 'close'), ('create-visible', 'move'), ('create-visible', 'close')):
            with self.subTest(steps=steps):
                self.assertEqual(self.click_after(*steps), 'ignored')


if __name__ == '__main__':
    unittest.main()
