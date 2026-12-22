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
COMPILER = shutil.which('clang++') or shutil.which('g++')
SYSTEMS = ('LINUX', 'WIN', 'MAC')

LOST_UPSTREAM = ('page gone, window of its profile', 'page gone, only a hidden window', 'page gone, only a minimised window',
                 'page gone, only another profile', 'page gone, only a closing window', 'page gone, no window left',
                 'page without a view', 'page gone, then cancelled by the person')
SAME_AS_UPSTREAM = ('page still there', 'page still there, then cancelled by the person', 'page keeps full screen',
                    'no dialog on this system', 'download destroyed while the page leaves full screen')
EXTENSION = ('extension without a page, another profile was used last',)

STUBS = r'''
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <memory>
#include <optional>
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
  void* GetHost() { return hosted ? this : nullptr; }
};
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
struct Profile : content::BrowserContext {
  static Profile* FromBrowserContext(content::BrowserContext* context) { return static_cast<Profile*>(context); }
};
namespace download {
enum class DownloadSource { NAVIGATION, EXTENSION_API };
struct DownloadItem {
  struct Observer {
    virtual ~Observer() = default;
    virtual void OnDownloadDestroyed(DownloadItem*) {}
  };
  content::WebContents* page = nullptr;
  Profile* profile = nullptr;
  DownloadSource source = DownloadSource::NAVIGATION;
  Observer* observer = nullptr;
  void AddObserver(Observer* watching) { observer = watching; }
  void RemoveObserver(Observer*) {}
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
    return std::make_shared<SelectFileDialog>();
  }
  void ListenerDestroyed() { listener = nullptr; }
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

struct BrowserWindowInterface {
  Profile* profile = nullptr;
  ui::BaseWindow window;
  bool closing = false;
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
'''

MAIN = r'''
int main(int, char** argv) {
  const std::string scenario = argv[1];
  const auto has = [&](const char* text) { return scenario.find(text) != std::string::npos; };
  Profile mine, other;
  aura::Window page_window{"page"};
  content::WebContents page;
  page.view = has("without a view") ? nullptr : &page_window;
  page.leaves_full_screen = !has("keeps full screen");
  BrowserWindowInterface foreign{&other, {{"other profile"}}}, hidden{&mine, {{"hidden"}, false}},
      minimised{&mine, {{"minimised"}, true, true}}, closing{&mine, {{"closing"}}, true}, usable{&mine, {{"mine"}}};
  if (!has("no window left")) browsers.push_back(&foreign);
  if (!has("no window left") && !has("only another profile")) {
    if (!has("only a minimised") && !has("only a closing")) browsers.push_back(&hidden);
    if (!has("only a hidden") && !has("only a closing")) browsers.push_back(&minimised);
    if (!has("only a hidden") && !has("only a minimised")) browsers.push_back(&closing);
    if (!has("only a")) browsers.push_back(&usable);
  }
  has_dialogs = !has("no dialog");
  download::DownloadItem item;
  item.profile = &mine;
  item.page = has("page gone") || has("without a page") ? nullptr : &page;
  if (has("download destroyed")) page.on_leaving_full_screen = [&] { item.observer->OnDownloadDestroyed(&item); };
  if (has("extension")) item.source = download::DownloadSource::EXTENSION_API;

  int answers = 0;
  std::string answer = "none";
  DownloadFilePicker::ShowFilePicker(&item, base::FilePath{"/downloads/file.bin"},
                                     {[&](DownloadConfirmationResult result, const ui::SelectedFileInfo& file) {
                                       ++answers;
                                       answer = result == DownloadConfirmationResult::CONFIRMED ? "saved " + file.path.value : "cancelled";
                                     }});
  for (size_t i = 0; i < base::tasks.size(); ++i) std::move(base::tasks[i]).Run();
  if (ui::SelectFileDialog::listener) {
    if (has("cancelled by the person")) ui::SelectFileDialog::listener->FileSelectionCanceled();
    else ui::SelectFileDialog::listener->FileSelected({base::FilePath("/chosen/file.bin")}, 0);
  }
  printf("%d question(s) on %s, %d answer(s): %s\n", questions, asked_on ? asked_on->name : "no window", answers, answer.c_str());
}
'''


def expected(scenario):
    where = 'no window' if re.search(r'only a|no window left', scenario) else 'mine' if re.search(
        r'page gone|without a', scenario) else 'page'
    if scenario in ('page keeps full screen', 'no dialog on this system', 'download destroyed while the page leaves full screen'):
        return '0 question(s) on no window, 1 answer(s): cancelled'
    answer = 'cancelled' if 'cancelled' in scenario else 'saved /chosen/file.bin'
    return f'1 question(s) on {where}, 1 answer(s): {answer}'


class DownloadQuestionWithoutPageTests(unittest.TestCase):
    def test_the_fixture_is_the_pinned_chromium(self):
        pinned = re.search(r'CHROMIUM_VERSION=(\S+)', ENV.read_text()).group(1)
        self.assertEqual((FIXTURE / 'CHROMIUM_VERSION').read_text().strip(), pinned)

    def test_every_desktop_system_applies_the_patch(self):
        self.assertIn(f'chromium {NAME}', SERIES.read_text().splitlines())
        self.assertIn(NAME, WINDOWS_ACCEPTED.read_text().splitlines())

    def build(self, root, patched):
        tree = Path(root) / ('patched' if patched else 'upstream')
        shutil.copytree(FIXTURE, tree)
        if patched:
            subprocess.run(['patch', '-p1', '--fuzz=0', '-s', '-i', str(PATCH)], cwd=tree, check=True)
        code = '\n'.join(re.sub(r'^#include .*$', '', (tree / name).read_text(), flags=re.M) for name in (HEADER, PICKER))
        (tree / 'main.cc').write_text(STUBS + code + MAIN)
        built = {}
        for system in SYSTEMS:
            built[system] = tree / system
            flags = [f'-DIS_{name}={int(name == system)}' for name in SYSTEMS]
            subprocess.run([COMPILER, '-std=c++20', '-Wall', '-Werror', '-Wno-unused', '-Wno-missing-field-initializers',
                            *flags, str(tree / 'main.cc'), '-o', str(built[system])], check=True)
        return built

    @unittest.skipUnless(COMPILER and shutil.which('patch'), 'needs a C++ compiler and patch')
    def test_a_download_asks_even_when_its_page_is_gone(self):
        def run(binary, scenario):
            return subprocess.run([str(binary), scenario], capture_output=True, text=True, timeout=10, check=True).stdout.strip()

        with tempfile.TemporaryDirectory(prefix='ardia-download-question-') as root:
            upstream, patched = self.build(root, False), self.build(root, True)
            for system in SYSTEMS:
                for scenario in LOST_UPSTREAM + SAME_AS_UPSTREAM + EXTENSION:
                    with self.subTest(system=system, scenario=scenario):
                        self.assertEqual(run(patched[system], scenario), expected(scenario))
                for scenario in LOST_UPSTREAM:
                    with self.subTest('upstream cancels without asking', system=system, scenario=scenario):
                        self.assertEqual(run(upstream[system], scenario), '0 question(s) on no window, 1 answer(s): cancelled')
                for scenario in SAME_AS_UPSTREAM:
                    with self.subTest('unchanged', system=system, scenario=scenario):
                        self.assertEqual(run(upstream[system], scenario), expected(scenario))
            for system in ('LINUX', 'WIN'):
                self.assertIn('on other profile', run(upstream[system], EXTENSION[0]))


if __name__ == '__main__':
    unittest.main()
