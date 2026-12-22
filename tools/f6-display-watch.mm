#import <AppKit/AppKit.h>
#import <CoreVideo/CoreVideo.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <unistd.h>

struct Counts { std::atomic<uint64_t> builds, notices; };
static Counts* counts;
static FILE* notes;

static void Note(const char* format, ...) {
  if (!notes) return;
  char text[400];
  va_list all;
  va_start(all, format);
  vsnprintf(text, sizeof text, format, all);
  va_end(all);
  fprintf(notes, "%llu %s\n", clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1000000, text);
  fflush(notes);
}

static double Rotation(CGDirectDisplayID display) {
  Dl_info from;
  if (counts && dladdr(__builtin_return_address(0), &from) && from.dli_fname && strstr(from.dli_fname, "Chromium Framework")) ++counts->builds;
  return CGDisplayRotation(display);
}
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
static CVReturn Start(CVDisplayLinkRef link) { CVReturn code = CVDisplayLinkStart(link); Note("CVDisplayLinkStart %p display %u -> %d", link, CVDisplayLinkGetCurrentCGDisplay(link), code); return code; }
static CVReturn Stop(CVDisplayLinkRef link) { CVReturn code = CVDisplayLinkStop(link); Note("CVDisplayLinkStop %p -> %d", link, code); return code; }
static CVReturn Follow(CVDisplayLinkRef link, CGDirectDisplayID display) { CVReturn code = CVDisplayLinkSetCurrentCGDisplay(link, display); Note("CVDisplayLinkSetCurrentCGDisplay %p display %u -> %d", link, display, code); return code; }
#define SWAP(now, was) __attribute__((used, section("__DATA,__interpose"))) static struct { const void *a, *b; } swap_##was = {(const void*)now, (const void*)was};
SWAP(Rotation, CGDisplayRotation)
SWAP(Start, CVDisplayLinkStart)
SWAP(Stop, CVDisplayLinkStop)
SWAP(Follow, CVDisplayLinkSetCurrentCGDisplay)
#pragma clang diagnostic pop

static void Watch(Class kind, SEL name) {
  Method method = class_getInstanceMethod(kind, name);
  if (!method) return;
  IMP was = method_getImplementation(method);
  IMP now = name == @selector(setPaused:)
    ? imp_implementationWithBlock(^(id link, BOOL paused) { Note("CAMetalDisplayLink %p paused %d", link, paused); ((void (*)(id, SEL, BOOL))was)(link, name, paused); })
    : imp_implementationWithBlock(^(id link) { Note("CAMetalDisplayLink %p %s", link, sel_getName(name)); ((void (*)(id, SEL))was)(link, name); });
  method_setImplementation(method, now);
}

__attribute__((constructor)) static void Begin() {
  unsetenv("DYLD_INSERT_LIBRARIES");
  const char* folder = getenv("F6_WATCH");
  if (!folder) return;
  char path[1024];
  snprintf(path, sizeof path, "%s/counts", folder);
  int file = open(path, O_RDWR | O_CREAT, 0600);
  if (file >= 0 && !ftruncate(file, sizeof(Counts))) {
    void* at = mmap(nullptr, sizeof(Counts), PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
    if (at != MAP_FAILED) counts = static_cast<Counts*>(at);
  }
  snprintf(path, sizeof path, "%s/notes.txt", folder);
  notes = fopen(path, "a");
  Watch(objc_getClass("CAMetalDisplayLink"), @selector(setPaused:));
  Watch(objc_getClass("CAMetalDisplayLink"), @selector(invalidate));
  NSNotificationCenter* center = NSNotificationCenter.defaultCenter;
  for (NSNotificationName name in @[ NSWindowDidChangeOcclusionStateNotification, NSWindowDidChangeScreenNotification, NSWindowDidChangeBackingPropertiesNotification ])
    [center addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification* note) {
      NSWindow* window = note.object;
      if (window.frame.size.width < 400) return;
      Note("window %ld %s: visible %d, on screen %u, scale %.1f, key %d", window.windowNumber, name.UTF8String, (window.occlusionState & NSWindowOcclusionStateVisible) != 0, [window.screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue], window.backingScaleFactor, window.isKeyWindow);
    }];
  [center addObserverForName:NSApplicationDidChangeScreenParametersNotification object:nil queue:nil usingBlock:^(NSNotification*) {
    if (counts) ++counts->notices;
    Note("screens changed: %lu", NSScreen.screens.count);
  }];
}
