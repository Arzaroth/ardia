from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
LIFETIME = REPO / 'engine/ardiacore/src/ardia/core/ac_lifetime.mm'
SAFE_STORAGE = LIFETIME.with_name('ac_safe_storage.mm')

CASES = (
    'before the loop', 'launch finishing', 'launch finished', 'later', 'notification missed', 'question before the loop',
    'question while finishing', 'question about the key', 'question open', 'question after the quit', 'launch never finishes',
)

ENDS_OTHERWISE = {
    'question about the key': 'quits',
    'question after the quit': 'ended by the limit',
    'launch never finishes': 'ended by the limit',
}

STATE = """
enum class QuitPhase { kNone, kExiting };
QuitPhase g_phase = QuitPhase::kNone;
"""

LOGIC = r"""
#include <cassert>
#include <cstdint>
#include <functional>
#include <utility>
#include <vector>
int released = 0, ended_now = 0;
int64_t limit = 0;
std::function<void()> timer;
namespace base {
using Task = void (*)();
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() { static SingleThreadTaskRunner runner; return &runner; }
  void PostTask(int, Task task);
};
Task BindOnce(Task task) { return task; }
}
#define FROM_HERE 0
std::vector<base::Task> tasks;
void base::SingleThreadTaskRunner::PostTask(int, Task task) { tasks.push_back(task); }
void RunTasks() { for (base::Task task : std::exchange(tasks, {})) task(); }
bool launch_is_over = false;
bool LaunchIsOver() { return launch_is_over; }
int questions_closed = 0;
void CloseLaunchQuestion() { ++questions_closed; }
void ReleaseAppKeepAlive() { ++released; }
struct ChromeDevToolsManagerDelegate { static void AllowBrowserToClose() {} };
namespace chrome { void SessionEnding() { ++ended_now; } }
constexpr int64_t NSEC_PER_SEC = 1000000000, DISPATCH_TIME_NOW = 0;
int64_t dispatch_time(int64_t now, int64_t delta) { return now + delta; }
int dispatch_get_main_queue() { return 0; }
void dispatch_after(int64_t when, int, std::function<void()> run) {
  assert(!timer);
  limit = when;
  timer = std::move(run);
}
@STATE@
@HOLD@
int main(int argc, char**) {
  if (argc == 1) {
    AppIsEnding();
    assert(released == 0 && g_phase == QuitPhase::kExiting && limit == 5 * NSEC_PER_SEC);
    AppIsEnding();
    assert(released == 0 && questions_closed == 1);
    LaunchFinished();
    assert(released == 0 && tasks.size() == 1);
    LaunchFinished();
    RunTasks();
    assert(released == 1 && ended_now == 0);
    timer();
    LaunchFinished();
    RunTasks();
    assert(released == 1 && ended_now == 0);
  } else if (argc == 2) {
    AppIsEnding();
    timer();
    assert(released == 0 && ended_now == 1);
  } else {
    if (argc == 3) LaunchFinished();
    else launch_is_over = true;
    assert(released == 0 && tasks.empty());
    AppIsEnding();
    assert(released == 1 && !timer && ended_now == 0 && questions_closed == 0);
  }
}
"""

APPKIT = r"""
#import <AppKit/AppKit.h>
#include <iostream>
#include <string>
#include <utility>
void Leave(const char* how) { printf("%s\n", how); fflush(stdout); _exit(0); }
extern bool g_in_notification;
void ReleaseAppKeepAlive() {
  if (g_in_notification) Leave("ends inside the notification");
  [NSApp stop:nil];
  [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0
                                     timestamp:0 windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
}
struct ChromeDevToolsManagerDelegate { static void AllowBrowserToClose() {} };
namespace chrome { void SessionEnding() { Leave("ended by the limit"); } }
namespace base {
using Task = void (*)();
struct SingleThreadTaskRunner {
  static SingleThreadTaskRunner* GetCurrentDefault() { static SingleThreadTaskRunner runner; return &runner; }
  void PostTask(int, Task task);
};
Task BindOnce(Task task) { return task; }
}
#define FROM_HERE 0
void base::SingleThreadTaskRunner::PostTask(int, Task task) {
  CFRunLoopPerformBlock(CFRunLoopGetMain(), kCFRunLoopCommonModes, ^{ task(); });
  CFRunLoopWakeUp(CFRunLoopGetMain());
}
bool g_in_notification = false;
@STATE@
@QUESTION@
@HOLD@
void QuitSoon() {
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 5), dispatch_get_main_queue(), ^{ AppIsEnding(); });
}
NSModalResponse AskQuestion() {
  NSWindow* question = [[NSWindow alloc] initWithContentRect:NSMakeRect(-9000, -9000, 1, 1) styleMask:NSWindowStyleMaskBorderless
                                                     backing:NSBackingStoreBuffered defer:YES];
  question.alphaValue = 0;
  const NSModalResponse response = [NSApp runModalForWindow:question];
  [question orderOut:nil];
  return response;
}
@interface Alert : NSObject
@end
@implementation Alert
- (NSModalResponse)runModal { return AskQuestion(); }
@end
#define LOG(severity) std::cerr
namespace base {
struct Process { static void TerminateCurrentProcessImmediately(int) { Leave("quits"); } };
struct OnceClosure { void Run() && { Leave("starts over with a new key"); } };
}
bool g_start_over_requested = false;
void AskAboutKey() {
  const int status = 0;
  const bool missing = true;
  base::OnceClosure retry;
  Alert* alert = [Alert new];
@KEY_ANSWER@
int main(int argc, char** argv) {
  @autoreleasepool {
    const std::string when = argv[1];
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
    NSNotificationCenter* center = NSNotificationCenter.defaultCenter;
    if (when != "launch never finishes" && when != "notification missed") {
      [center addObserverForName:NSApplicationDidFinishLaunchingNotification object:nil queue:nil
                      usingBlock:^(NSNotification*) {
                        if (when == "question open" || when == "question after the quit") {
                          [NSTimer scheduledTimerWithTimeInterval:0 repeats:NO block:^(NSTimer*) {
                            if (when == "question open") {
                              dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 5), dispatch_get_main_queue(), ^{ AppIsEnding(); });
                            }
                            AskQuestion();
                            LaunchFinished();
                          }];
                          return;
                        }
                        g_in_notification = true;
                        LaunchFinished();
                        g_in_notification = false;
                        if (when == "launch finished") AppIsEnding();
                      }];
    }
    [center addObserverForName:NSApplicationWillFinishLaunchingNotification object:nil queue:nil
                    usingBlock:^(NSNotification*) {
                      if (when == "launch finishing") AppIsEnding();
                      if (when == "question while finishing") { QuitSoon(); AskQuestion(); }
                    }];
    if (when == "question before the loop") { QuitSoon(); AskQuestion(); }
    if (when == "question about the key") { QuitSoon(); AskAboutKey(); }
    if (when == "before the loop" || when == "question after the quit" || when == "launch never finishes") AppIsEnding();
    if (when == "later" || when == "notification missed") dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 5), dispatch_get_main_queue(), ^{ AppIsEnding(); });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 8 * NSEC_PER_SEC), dispatch_get_global_queue(0, 0), ^{ Leave("hangs"); });
    [NSApp run];
    Leave("ends");
  }
}
"""


def question():
    source = LIFETIME.read_text()
    return source[source.index('void CloseLaunchQuestion() {'):source.index('void ReleaseApp() {')]


def key_answer():
    source = SAFE_STORAGE.read_text()
    return source[source.index('  const NSModalResponse response = [alert runModal];'):source.index('void SafeStorageUnreadable(')]


def hold():
    source = LIFETIME.read_text()
    flags = source[source.index('bool g_launch_finished = false;'):source.index('base::CallbackListSubscription& ClosingAllBrowsersSubscription()')]
    return flags + source[source.index('void ReleaseApp() {'):source.index('void StartQuit() {')]


class QuitWaitsForLaunchTests(unittest.TestCase):
    def build(self, directory, name, program, *flags):
        path = Path(directory) / name
        logic = hold() if name.endswith('.mm') else hold().replace('^{', '[] {')
        for mark, text in (('@STATE@', STATE), ('@QUESTION@', question()), ('@KEY_ANSWER@', key_answer()), ('@HOLD@', logic)):
            program = program.replace(mark, text)
        path.write_text(program)
        binary = Path(directory) / 'program'
        compiler = shutil.which('c++') or shutil.which('clang++')
        self.assertIsNotNone(compiler, 'needs a C++ compiler')
        subprocess.run([compiler, '-std=c++20', '-UNDEBUG', *flags, path, '-o', binary], check=True)
        return binary

    def test_an_early_quit_waits_has_a_limit_and_happens_once(self):
        with tempfile.TemporaryDirectory() as directory:
            binary = self.build(directory, 'hold.cc', LOGIC)
            for arguments in ([], ['limit'], ['after', 'launch'], ['after', 'missed', 'notification']):
                with self.subTest(arguments):
                    subprocess.run([binary, *arguments], check=True)

    @unittest.skipUnless(sys.platform == 'darwin', 'needs AppKit')
    def test_appkit_ends_the_app_whenever_the_quit_comes(self):
        with tempfile.TemporaryDirectory() as directory:
            binary = self.build(directory, 'hold.mm', APPKIT, '-fobjc-arc', '-framework', 'AppKit')
            running = {when: subprocess.Popen([binary, when], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
                       for when in CASES}
            for when, process in running.items():
                with self.subTest(when):
                    said = process.communicate(timeout=30)[0].strip()
                    self.assertEqual(said, ENDS_OTHERWISE.get(when, 'ends'))


if __name__ == '__main__':
    unittest.main()
