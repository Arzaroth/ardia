from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-download-question-without-page.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
WINDOWS_ACCEPTED = REPO / 'scripts/windows/engine/accepted-patches.txt'
ENV = REPO / 'engine/patches/build/env.sh'
FIXTURE = Path(__file__).resolve().parent / 'fixtures/download-file-picker'
PICKER = 'chrome/browser/download/download_file_picker.cc'
HEADER = 'chrome/browser/download/download_file_picker.h'
HOOK = REPO / 'engine/chromium/src/chrome/browser/ardia/ac_save_question.cc'
COMPILER = shutil.which('clang++') or shutil.which('g++')
SYSTEMS = ('LINUX', 'WIN', 'MAC')

AURA = ('LINUX', 'WIN')
LOST_UPSTREAM = ('page gone, window of its profile', 'page gone, only a hidden window', 'page gone, only a minimised window',
                 'page gone, only another profile', 'page gone, only a closing window', 'page gone, no window left',
                 'page gone, only an agent window', 'page gone, only a window whose page the app hides',
                 'page gone, only a window without a page', 'page gone, private session with a window',
                 'page gone, private session with only a hidden window',
                 'page without a view', 'page gone, then cancelled by the person')
LOST_WITH_ITS_WINDOW = ('page still there, its window closes under the question',
                        'page still there, its window closes under the question, then cancelled by the person',
                        'page still there, its window is closing under the question',
                        'page still there, private session with another window, its window closes under the question')
SAME_AS_UPSTREAM = ('page still there', 'page still there, then cancelled by the person', 'page keeps full screen',
                    'no dialog on this system', 'download destroyed while the page leaves full screen',
                    'page still there, quitting closes its window under the question',
                    'page still there, its window closes under the question and the download with it',
                    'page still there, its window closes under the question and quitting starts',
                    'page still there, private session ended as its last window closes under the question',
                    'page gone, started by an agent', 'page still there, started by an agent',
                    'page still there, started by an agent, its window closes under the question',
                    'page gone, private session ended', 'page gone, private session ended and another profile has a window')
WITHOUT_OUR_HOST = {
    'page gone, only an agent window, without our host': 'agent',
    'page gone, only a window whose page the app hides, without our host': 'page hidden by the app',
    'page gone, only a window without a page, without our host': 'empty',
    'page gone, only a hidden window, without our host': 'no window',
    'page gone, started by an agent, without our host': 'agent',
}
EXTENSION = ('extension without a page, another profile was used last',)

STUBS = r'''
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <memory>
#include <optional>
#include <algorithm>
#include <string>
#include <utility>
#include <vector>

#define IS_ANDROID 0
#define BUILDFLAG(flag) (flag)
#define FROM_HERE 0
#define CHECK(condition, ...) ((condition) ? (void)0 : std::abort())
#define CHECK_EQ(a, b, ...) CHECK((a) == (b))

namespace base {
enum class NotFatalUntil { M161 };
class FilePath {
 public:
  using StringType = std::string;
  FilePath() = default;
  explicit FilePath(std::string text) : value(std::move(text)) {}
  std::string value;
  StringType FinalExtension() const {
    const auto dot = value.rfind('.');
    return dot == std::string::npos ? "" : value.substr(dot);
  }
};
template <class Signature>
struct OnceCallback;
template <class... Args>
struct OnceCallback<void(Args...)> {
  std::function<void(Args...)> run;
  void Run(Args... args) && { std::exchange(run, nullptr)(args...); }
};
using OnceClosure = OnceCallback<void()>;
template <class T>
T* Unretained(T* object) { return object; }
template <class T>
OnceClosure BindOnce(void (T::*method)(), T* object) { return {[=] { (object->*method)(); }}; }
struct ScopedClosureRunner {
  bool set = false;
  explicit operator bool() const { return set; }
};
std::vector<OnceClosure> tasks;
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() {
    static SingleThreadTaskRunner runner;
    return &runner;
  }
  void PostTask(int, OnceClosure task) { tasks.push_back(std::move(task)); }
};
}

template <class T>
using raw_ptr = T*;

struct GURL {
  bool is_valid() const { return true; }
  bool SchemeIsBlob() const { return false; }
};
struct Origin {
  GURL GetURL() const { return {}; }
};
namespace display {
constexpr long long kInvalidDisplayId = -1;
}
namespace aura {
struct Window {
  const char* name = "";
  bool hosted = true;
  bool destroying = false;
  void* GetHost() { return hosted ? this : nullptr; }
  bool is_destroying() const { return destroying; }
};
struct WindowTracker {
  static inline std::vector<WindowTracker*> all;
  std::vector<Window*> tracked;
  WindowTracker() { all.push_back(this); }
  ~WindowTracker() { std::erase(all, this); }
  void Add(Window* window) { tracked.push_back(window); }
  const std::vector<Window*>& windows() const { return tracked; }
  static void Destroyed(Window* window) {
    for (WindowTracker* tracker : all) std::erase(tracker->tracked, window);
  }
};
}
namespace browser_shutdown {
bool quitting = false;
bool IsTryingToQuit() { return quitting; }
}
namespace gfx {
using NativeWindow = aura::Window*;
using NativeView = aura::Window*;
}
namespace content {
struct BrowserContext {
  virtual ~BrowserContext() = default;
};
struct RenderFrameHost {
  GURL GetLastCommittedURL() const { return {}; }
  Origin GetLastCommittedOrigin() const { return {}; }
};
struct WebContents {
  gfx::NativeView view = nullptr;
  bool leaves_full_screen = true;
  std::function<void()> on_leaving_full_screen;
  gfx::NativeView GetNativeView() const { return view; }
  std::optional<base::ScopedClosureRunner> ForSecurityDropFullscreen(long long) {
    if (on_leaving_full_screen) on_leaving_full_screen();
    if (!leaves_full_screen) return std::nullopt;
    return base::ScopedClosureRunner{true};
  }
};
struct DownloadManager {};
}
namespace base {
struct SupportsUserData {
  struct Data {
    virtual ~Data() = default;
  };
  std::vector<std::pair<const void*, std::unique_ptr<Data>>> kept;
  void SetUserData(const void* key, std::unique_ptr<Data> data) { kept.emplace_back(key, std::move(data)); }
  Data* GetUserData(const void* key) const {
    for (const auto& [name, data] : kept)
      if (name == key) return data.get();
    return nullptr;
  }
};
}
struct Profile : content::BrowserContext {
  bool off_the_record = false;
  bool IsOffTheRecord() const { return off_the_record; }
  static Profile* FromBrowserContext(content::BrowserContext* context) { return static_cast<Profile*>(context); }
};
namespace download {
enum class DownloadSource { NAVIGATION, EXTENSION_API };
struct DownloadItem : base::SupportsUserData {
  struct Observer {
    virtual ~Observer() = default;
    virtual void OnDownloadDestroyed(DownloadItem*) {}
  };
  content::WebContents* page = nullptr;
  Profile* profile = nullptr;
  DownloadSource source = DownloadSource::NAVIGATION;
  Observer* observer = nullptr;
  void AddObserver(Observer* watching) { observer = watching; }
  void RemoveObserver(Observer* watching) {
    if (observer == watching) observer = nullptr;
  }
  DownloadSource GetDownloadSource() const { return source; }
  GURL GetURL() const { return {}; }
  GURL GetReferrerUrl() const { return {}; }
  Origin GetRequestInitiator() const { return {}; }
};
struct BaseFile {
  static GURL GetEffectiveAuthorityURL(GURL, GURL, Origin) { return {}; }
};
}
namespace content {
struct DownloadItemUtils {
  static WebContents* GetWebContents(download::DownloadItem* item) { return item->page; }
  static BrowserContext* GetBrowserContext(download::DownloadItem* item) { return item->profile; }
  static RenderFrameHost* GetRenderFrameHost(download::DownloadItem*) { return nullptr; }
};
}
struct DownloadPrefs {
  static DownloadPrefs* FromBrowserContext(content::BrowserContext*) {
    static DownloadPrefs prefs;
    return &prefs;
  }
};
namespace platform_util {
gfx::NativeWindow GetTopLevel(gfx::NativeView view) { return view; }
}
enum class DownloadConfirmationResult { CONFIRMED, CANCELED };
struct ChromeSelectFilePolicy {
  explicit ChromeSelectFilePolicy(content::WebContents*) {}
};
bool has_dialogs = true;
int questions = 0;
gfx::NativeWindow asked_on = nullptr;
namespace ui {
struct SelectedFileInfo {
  base::FilePath path;
};
struct SelectFileDialog {
  enum Type { SELECT_SAVEAS_FILE };
  struct Listener {
    virtual ~Listener() = default;
    virtual void FileSelected(const SelectedFileInfo&, int) = 0;
    virtual void FileSelectionCanceled() = 0;
  };
  struct FileTypeInfo {
    enum { NATIVE_PATH };
    std::vector<std::vector<std::string>> extensions;
    bool include_all_files = false;
    int allowed_paths = 0;
  };
  static inline Listener* listener = nullptr;
  static std::shared_ptr<SelectFileDialog> Create(Listener* asking, std::unique_ptr<ChromeSelectFilePolicy>) {
    if (!has_dialogs) return nullptr;
    listener = asking;
    auto dialog = std::make_shared<SelectFileDialog>();
    dialog->own_listener = asking;
    return dialog;
  }
  Listener* own_listener = nullptr;
  void ListenerDestroyed() {
    if (listener == own_listener) listener = nullptr;
  }
  void SelectFile(Type, std::u16string, const base::FilePath&, FileTypeInfo*, int, std::string, gfx::NativeWindow owner,
                  const GURL*) {
    ++questions;
    asked_on = owner;
  }
};
struct BaseWindow {
  aura::Window native;
  bool visible = true;
  bool minimized = false;
  bool IsVisible() const { return visible; }
  bool IsMinimized() const { return minimized; }
  gfx::NativeWindow GetNativeWindow() { return &native; }
};
}
template <class T>
using scoped_refptr = std::shared_ptr<T>;

struct TabStripModel {
  content::WebContents* active = nullptr;
  content::WebContents* GetActiveWebContents() { return active; }
};
struct BrowserWindowInterface {
  Profile* profile = nullptr;
  ui::BaseWindow window;
  bool closing = false;
  bool agent = false;
  TabStripModel tabs;
  TabStripModel* GetTabStripModel() { return &tabs; }
  Profile* GetProfile() { return profile; }
  ui::BaseWindow* GetWindow() { return &window; }
  bool IsDeleteScheduled() const { return closing; }
};
std::vector<BrowserWindowInterface*> browsers;
void ForEachCurrentBrowserWindowInterfaceOrderedByActivation(std::function<bool(BrowserWindowInterface*)> on_browser) {
  for (BrowserWindowInterface* browser : browsers)
    if (!on_browser(browser)) return;
}
BrowserWindowInterface* GetLastActiveBrowserWindowInterfaceWithAnyProfile() {
  return browsers.empty() ? nullptr : browsers.front();
}
content::WebContents shown_page, hidden_page, unknown_page;
content::WebContents* agent_page = nullptr;
namespace ardiacore {
bool IsAutomationWindow(const BrowserWindowInterface* browser) { return browser->agent; }
bool InAutomationWindow(content::WebContents* contents) { return contents == agent_page; }
std::optional<bool> ShownByHost(content::WebContents* contents) {
  if (contents == &unknown_page) return std::nullopt;
  return contents == &shown_page;
}
}
'''

MAIN = r'''
#ifdef HOOK
void (*g_ardia_download_started)(download::DownloadItem*) = nullptr;
#endif
int main(int, char** argv) {
  const std::string scenario = argv[1];
  const auto has = [&](const char* text) { return scenario.find(text) != std::string::npos; };
#if defined(HOOK)
  if (!has("without our host")) ardia::InstallSaveQuestion();
#endif
  Profile mine, other;
  mine.off_the_record = has("private session");
  aura::Window page_window{"page"};
  content::WebContents page;
  page.view = has("without a view") ? nullptr : &page_window;
  page.leaves_full_screen = !has("keeps full screen");
  const auto window = [](Profile* profile, const char* name, content::WebContents* active) {
    BrowserWindowInterface browser{profile, {{name}}};
    browser.tabs.active = active;
    return browser;
  };
  BrowserWindowInterface foreign = window(&other, "other profile", &shown_page), hidden = window(&mine, "hidden", &shown_page),
                         minimised = window(&mine, "minimised", &shown_page), closing = window(&mine, "closing", &shown_page),
                         agent = window(&mine, "agent", &shown_page), covered = window(&mine, "page hidden by the app", &hidden_page),
                         empty = window(&mine, "empty", nullptr), usable = window(&mine, "mine", has("extension") ? &unknown_page : &shown_page);
  hidden.window.visible = false;
  minimised.window.minimized = true;
  closing.closing = agent.agent = true;
  const std::vector<std::pair<const char*, BrowserWindowInterface*>> own = {
      {"only a hidden", &hidden}, {"only a minimised", &minimised}, {"only a closing", &closing}, {"session ended", &closing},
      {"only an agent", &agent}, {"only a window whose", &covered}, {"only a window without", &empty}};
  const bool one_kind = std::any_of(own.begin(), own.end(), [&](const auto& kind) { return has(kind.first); });
  if (!has("no window left") && !(mine.off_the_record && one_kind && !has("another profile"))) browsers.push_back(&foreign);
  if (!has("no window left") && !has("only another profile")) {
    for (const auto& [kind, browser] : own)
      if ((!one_kind || has(kind)) && std::find(browsers.begin(), browsers.end(), browser) == browsers.end()) browsers.push_back(browser);
    if (!one_kind) browsers.push_back(&usable);
  }
  has_dialogs = !has("no dialog");
  download::DownloadItem item;
  item.profile = &mine;
  item.page = has("page gone") || has("without a page, another") ? nullptr : &page;
#ifdef HOOK
  if (has("started by an agent")) agent_page = &page;
  item.page = &page;
  if (g_ardia_download_started) g_ardia_download_started(&item);
  item.page = has("page gone") || has("without a page, another") ? nullptr : &page;
#endif
  if (has("download destroyed")) page.on_leaving_full_screen = [&] { item.observer->OnDownloadDestroyed(&item); };
  if (has("extension")) item.source = download::DownloadSource::EXTENSION_API;

  int answers = 0;
  std::string answer = "none";
  const auto run_tasks = [] {
    while (!base::tasks.empty()) {
      auto task = std::move(base::tasks.front());
      base::tasks.erase(base::tasks.begin());
      std::move(task).Run();
    }
  };
  DownloadFilePicker::ShowFilePicker(&item, base::FilePath{"/downloads/file.bin"},
                                     {[&](DownloadConfirmationResult result, const ui::SelectedFileInfo& file) {
                                       ++answers;
                                       answer = result == DownloadConfirmationResult::CONFIRMED ? "saved " + file.path.value : "cancelled";
                                     }});
  run_tasks();
  if (has("under the question")) {
    item.page = nullptr;
    browser_shutdown::quitting = has("quitting closes");
    if (has("is closing")) page_window.destroying = true;
    else aura::WindowTracker::Destroyed(&page_window);
    ui::SelectFileDialog::listener->FileSelectionCanceled();
    if (has("download with it") && item.observer) item.observer->OnDownloadDestroyed(&item);
    if (has("quitting starts")) browser_shutdown::quitting = true;
    if (!browser_shutdown::quitting || has("quitting starts")) run_tasks();
  }
  if (ui::SelectFileDialog::listener) {
    if (has("cancelled by the person")) ui::SelectFileDialog::listener->FileSelectionCanceled();
    else ui::SelectFileDialog::listener->FileSelected({base::FilePath("/chosen/file.bin")}, 0);
    run_tasks();
  }
  printf("%d question(s) on %s, %d answer(s): %s\n", questions, asked_on ? asked_on->name : "no window", answers, answer.c_str());
}
'''

NOT_ASKED = ('page keeps full screen', 'no dialog on this system', 'download destroyed while the page leaves full screen')
ASKED_ONCE_THEN_GONE = ('page still there, private session ended as its last window closes under the question',
                        'page still there, started by an agent, its window closes under the question',
                        'page still there, quitting closes its window under the question',
                        'page still there, its window closes under the question and the download with it',
                        'page still there, its window closes under the question and quitting starts')


def expected(scenario, system):
    if scenario in ASKED_ONCE_THEN_GONE:
        return '1 question(s) on page, 1 answer(s): cancelled'
    if scenario in NOT_ASKED or 'session ended' in scenario or scenario == 'page gone, started by an agent':
        return '0 question(s) on no window, 1 answer(s): cancelled'
    asked = 2 if scenario in LOST_WITH_ITS_WINDOW else 1
    page_gone = asked == 2 or re.search(r'page gone|without a (view|page, another)', scenario)
    nowhere = system == 'MAC' or re.search(r'only a|no window left', scenario)
    where = 'page' if not page_gone else 'no window' if nowhere else 'mine'
    answer = 'cancelled' if 'cancelled' in scenario else 'saved /chosen/file.bin'
    return f'{asked} question(s) on {where}, 1 answer(s): {answer}'


class DownloadQuestionWithoutPageTests(unittest.TestCase):
    def test_the_fixture_is_the_pinned_chromium(self):
        pinned = re.search(r'CHROMIUM_VERSION=(\S+)', ENV.read_text()).group(1)
        self.assertEqual((FIXTURE / 'CHROMIUM_VERSION').read_text().strip(), pinned)

    def test_every_desktop_system_applies_the_patch(self):
        self.assertIn(f'chromium {NAME}', SERIES.read_text().splitlines())
        self.assertIn(NAME, WINDOWS_ACCEPTED.read_text().splitlines())

    def test_every_host_installs_the_hooks_and_every_download_is_noted(self):
        for host in ('engine/ardiacore-linux/src/ardia/linux/ac_linux_host.cc', 'scripts/windows/engine/src/ardia/win/main.cc',
                     'engine/ardiacore/src/ardia/core/ardiacore_engine.mm'):
            self.assertIn('  ardia::InstallSaveQuestion();\n', (REPO / host).read_text(), host)
        for listed in ('scripts/windows/engine/accepted-layer-sources.txt', 'engine/chromium/src/chrome/browser/ardia/BUILD.gn'):
            self.assertIn(HOOK.name, (REPO / listed).read_text(), listed)
        self.assertIn(' void DownloadUIController::OnDownloadCreated(content::DownloadManager* manager,\n'
                      '                                              download::DownloadItem* item) {\n+  if (g_ardia_download_started) {\n'
                      '+    g_ardia_download_started(item);\n+  }\n', PATCH.read_text())

    def build(self, root, patched):
        tree = Path(root) / ('patched' if patched else 'upstream')
        shutil.copytree(FIXTURE, tree)
        sources = [tree / HEADER, tree / PICKER]
        if patched:
            picker = PATCH.read_text().split('--- a/' + PICKER)[1].split('--- a/chrome/browser/download/download_ui_controller.cc')[0]
            subprocess.run(['patch', '-p1', '--fuzz=0', '-s'], cwd=tree, check=True, text=True, input='--- a/' + PICKER + picker)
            sources.append(HOOK)
        code = '\n'.join(re.sub(r'^#include .*$', '', source.read_text(), flags=re.M) for source in sources)
        (tree / 'main.cc').write_text(STUBS + code + MAIN)

        def compile_for(system):
            built = tree / system
            flags = [f'-DIS_{name}={int(name == system)}' for name in SYSTEMS] + (['-DHOOK'] if patched else [])
            subprocess.run([COMPILER, '-std=c++20', '-Wall', '-Werror', '-Wno-unused', '-Wno-missing-field-initializers',
                            *flags, str(tree / 'main.cc'), '-o', str(built)], check=True)
            return system, built

        with ThreadPoolExecutor() as pool:
            return dict(pool.map(compile_for, SYSTEMS))

    @unittest.skipUnless(COMPILER and shutil.which('patch'), 'needs a C++ compiler and patch')
    def test_a_download_asks_even_when_its_page_or_window_is_gone(self):
        def run(binary, scenario):
            return subprocess.run([str(binary), scenario], capture_output=True, text=True, timeout=10, check=True).stdout.strip()

        with tempfile.TemporaryDirectory(prefix='ardia-download-question-') as root:
            upstream, patched = self.build(root, False), self.build(root, True)
            for system in SYSTEMS:
                closes = LOST_WITH_ITS_WINDOW if system in AURA else ()
                for scenario in LOST_UPSTREAM + SAME_AS_UPSTREAM + EXTENSION + closes:
                    with self.subTest(system=system, scenario=scenario):
                        self.assertEqual(run(patched[system], scenario), expected(scenario, system))
                for scenario in LOST_UPSTREAM:
                    with self.subTest('upstream cancels without asking', system=system, scenario=scenario):
                        self.assertEqual(run(upstream[system], scenario), '0 question(s) on no window, 1 answer(s): cancelled')
                for scenario in closes:
                    with self.subTest('upstream loses it with its window', system=system, scenario=scenario):
                        self.assertEqual(run(upstream[system], scenario), '1 question(s) on page, 1 answer(s): cancelled')
                for scenario in SAME_AS_UPSTREAM:
                    with self.subTest('unchanged', system=system, scenario=scenario):
                        self.assertEqual(run(upstream[system], scenario), expected(scenario, system))
            for system in SYSTEMS:
                for scenario, window in WITHOUT_OUR_HOST.items():
                    with self.subTest('Chromium decides alone and still asks', system=system, scenario=scenario):
                        where = window if system in AURA else 'no window'
                        self.assertEqual(run(patched[system], scenario),
                                         f'1 question(s) on {where}, 1 answer(s): saved /chosen/file.bin')
                    with self.subTest('plain Chromium cancels', system=system, scenario=scenario):
                        self.assertEqual(run(upstream[system], scenario), '0 question(s) on no window, 1 answer(s): cancelled')
            for system in AURA:
                self.assertIn('on other profile', run(upstream[system], EXTENSION[0]))


if __name__ == '__main__':
    unittest.main()
