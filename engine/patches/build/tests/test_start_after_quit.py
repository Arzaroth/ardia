from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
ENGINE = REPO / 'engine/ardiacore/src/ardia/core/ardiacore_engine.mm'


def section(source, start, end):
    offset = source.index(start)
    return source[offset:source.index(end, offset + len(start))]


FIXTURE = r"""
#include <cassert>
#include <set>
#include <string>
#include <vector>

namespace base {
using FilePath = std::string;
template <class T> struct NoDestructor {
  T value;
  T* operator->() { return &value; }
};
}

struct Profile {
  std::string path;
  bool regular = true;
  bool IsRegularProfile() const { return regular; }
  const std::string& GetPath() const { return path; }
};

struct ProfileManager {
  std::vector<Profile*> loaded;
  std::vector<Profile*> GetLoadedProfiles() const { return loaded; }
};

struct BrowserProcess {
  bool shutting_down = false;
  ProfileManager manager;
  bool IsShuttingDown() const { return shutting_down; }
  ProfileManager* profile_manager() { return &manager; }
} process;
BrowserProcess* g_browser_process = &process;

namespace profiles {
bool IsProfileLocked(const std::string&) { return false; }
}

namespace ardiacore {
bool ending = false;
bool IsEnding() { return ending; }
}

int restores = 0;
struct SessionRestore {
  enum Behavior { RESTORE_APPS };
  static void RestoreSession(Profile*, void*, Behavior, std::vector<int>) {
    assert(!process.shutting_down && !ardiacore::ending);
    ++restores;
  }
};

int services = 0;
int announcements = 0;
void Start() {
  assert(!process.shutting_down && !ardiacore::ending);
  ++services;
}
void AnnounceStart() {
  assert(!process.shutting_down && !ardiacore::ending);
  ++announcements;
}

namespace ardia {
void StartTabHistoryCleaner() { Start(); }
void InstallCliTabInterceptors() { Start(); }
}
namespace ardiacore {
bool BackgroundInstance() { return false; }
bool TestInstance() { return false; }
void InstallPermissionPrompts() { Start(); }
void StartMediaCaptureObserver() { Start(); }
void InstallExternalAppPrompts() { Start(); }
void StartPictureInPictureObserver() { Start(); }
void StartHostVisibility() { Start(); }
void StartVideoUpscaling() { Start(); }
}
void StartApplyingProfilePrefs() { Start(); }

@RESTORE@

namespace ardiacore {
@STARTED@
}

int main() {
  Profile first{"first"};
  Profile later{"later"};
  process.manager.loaded = {&first};

  process.shutting_down = true;
  ardiacore::OnEngineStarted();
  RestoreAppWindows(&later);
  assert(restores == 0 && services == 0 && announcements == 0);

  process.shutting_down = false;
  ardiacore::ending = true;
  ardiacore::OnEngineStarted();
  RestoreAppWindows(&later);
  assert(restores == 0 && services == 0 && announcements == 0);

  ardiacore::ending = false;
  ardiacore::OnEngineStarted();
  assert(restores == 1 && services > 0 && announcements == 1);
  RestoreAppWindows(&later);
  RestoreAppWindows(&later);
  assert(restores == 2);
}
"""


class StartAfterQuitTests(unittest.TestCase):
    def test_nothing_starts_once_the_browser_is_shutting_down(self):
        compiler = shutil.which('c++') or shutil.which('clang++')
        self.assertIsNotNone(compiler, 'needs a C++ compiler')
        source = ENGINE.read_text()
        restore = section(source, 'void RestoreAppWindows(Profile* profile) {', 'class ProfilePrefsApplier')
        started = section(source, 'void OnEngineStarted() {', 'int OnProfileAcquired() {')
        announce = '[g_delegate engineDidStart];'
        self.assertEqual(started.count(announce), 1)
        program = FIXTURE.replace('@RESTORE@', restore).replace(
            '@STARTED@', started.replace(announce, 'AnnounceStart();'))
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'start.cc'
            path.write_text(program)
            binary = Path(directory) / 'start'
            subprocess.run([compiler, '-std=c++20', '-UNDEBUG', '-Wall', '-Werror', path, '-o', binary], check=True)
            subprocess.run([binary], check=True)


if __name__ == '__main__':
    unittest.main()
