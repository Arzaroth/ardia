#import "../src/macos/sheets/kept_panels.mm"

#include <cstdio>
#include <cstdlib>

#define CHECK(condition)                                                      \
  do {                                                                        \
    if (!(condition)) {                                                       \
      fprintf(stderr, "%s:%d: failed: %s\n", __FILE__, __LINE__, #condition); \
      exit(1);                                                                \
    }                                                                         \
  } while (0)

static bool gQuitting = false;
static bool gHosts = true;
static NSString *gFolder = nil;

static bool Until(bool (^ready)()) {
  NSDate *end = [NSDate dateWithTimeIntervalSinceNow:20];
  while (!ready() && end.timeIntervalSinceNow > 0)
    [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
  return ready();
}

static NSWindow *Window(NSString *title) {
  NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(120, 160, 700, 500)
                                                 styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
                                                   backing:NSBackingStoreBuffered
                                                     defer:NO];
  window.releasedWhenClosed = NO;
  window.title = title;
  [window orderFront:nil];
  return window;
}

struct Asked {
  __strong NSSavePanel *panel;
  __strong NSMutableArray<NSNumber *> *answers;
};

static Asked Ask(NSSavePanel *panel, NSWindow *parent) {
  NSMutableArray<NSNumber *> *answers = [NSMutableArray array];
  panel.directoryURL = [NSURL fileURLWithPath:gFolder isDirectory:YES];
  kept_panels::Desk desk = {^{ return gQuitting; }, ^(NSWindow *) { return gHosts; }};
  kept_panels::Begin(panel, parent, ^(NSModalResponse response) { [answers addObject:@(response)]; }, desk, ^(kept_panels::Finish finish) {
    [panel beginSheetModalForWindow:parent completionHandler:finish];
  });
  CHECK(Until(^{ return parent.attachedSheet == panel; }));
  return {panel, answers};
}

static NSSavePanel *Replaced(NSWindow *host) {
  CHECK(Until(^{ return bool([host.attachedSheet isKindOfClass:NSSavePanel.class]); }));
  return (NSSavePanel *)host.attachedSheet;
}

static void AnAnswerPassesThroughOnce() {
  NSWindow *page = Window(@"page");
  Asked asked = Ask([NSSavePanel savePanel], page);
  [page endSheet:asked.panel returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  [page close];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.2]];
  CHECK([asked.answers isEqual:@[ @(NSModalResponseOK) ]]);
}

static void ASavePanelAsksAgainWhenItsWindowCloses() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup"), *second = Window(@"second");
  [home orderBack:nil];
  Asked asked = Ask([NSSavePanel savePanel], popup);
  asked.panel.nameFieldStringValue = @"typed by hand.bin";
  [popup close];
  NSSavePanel *moved = Replaced(second);
  CHECK(moved != asked.panel);
  CHECK([moved.nameFieldStringValue isEqual:@"typed by hand.bin"]);
  CHECK([moved.directoryURL.path.lastPathComponent isEqual:gFolder.lastPathComponent]);
  CHECK(asked.answers.count == 0);
  [second close];
  NSSavePanel *again = Replaced(home);
  CHECK(asked.answers.count == 0);
  [home endSheet:again returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseOK) ]]);
  CHECK([asked.panel.URL.lastPathComponent isEqual:@"typed by hand.bin"]);
  [home close];
}

static void ASavePanelAsksAgainWhenItsWindowIsOrderedOut() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  asked.panel.nameFieldStringValue = @"typed by hand.bin";
  [popup orderOut:nil];
  NSSavePanel *moved = Replaced(home);
  CHECK([moved.nameFieldStringValue isEqual:@"typed by hand.bin"]);
  CHECK(asked.answers.count == 0);
  [home endSheet:moved returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseOK) ]]);
  [home close];
  [popup close];
}

static void ASavePanelBehindOtherSheetsShowsInItsTurn() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  NSWindow *first = Window(@"first"), *second = Window(@"second");
  [popup beginSheet:first completionHandler:nil];
  [popup beginSheet:second completionHandler:nil];
  NSSavePanel *panel = [NSSavePanel savePanel];
  NSMutableArray<NSNumber *> *answers = [NSMutableArray array];
  kept_panels::Desk desk = {^{ return gQuitting; }, ^(NSWindow *) { return gHosts; }};
  kept_panels::Begin(panel, popup, ^(NSModalResponse response) { [answers addObject:@(response)]; }, desk, ^(kept_panels::Finish finish) {
    [panel beginSheetModalForWindow:popup completionHandler:finish];
  });
  [popup endSheet:first];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.6]];
  CHECK(popup.attachedSheet == second);
  CHECK(!home.attachedSheet);
  [popup endSheet:second];
  NSSavePanel *shown = Replaced(popup);
  CHECK(!home.attachedSheet);
  [popup endSheet:shown returnCode:NSModalResponseOK];
  CHECK(Until(^{ return answers.count == 1; }));
  CHECK([answers isEqual:@[ @(NSModalResponseOK) ]]);
  [home close];
  [popup close];
}

static void AMinimisedWindowKeepsItsSavePanel() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  [popup miniaturize:nil];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:2.5]];
  CHECK(!home.attachedSheet);
  CHECK(popup.attachedSheet == asked.panel);
  [popup deminiaturize:nil];
  [popup endSheet:asked.panel returnCode:NSModalResponseCancel];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  [home close];
  [popup close];
}

static void ASavePanelStandsAloneWithoutAWindow() {
  gHosts = false;
  NSWindow *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  [popup close];
  __block NSSavePanel *alone = nil;
  CHECK(Until(^{
    for (NSWindow *window in NSApp.windows)
      if (window != asked.panel && window.visible && [window isKindOfClass:NSSavePanel.class]) alone = (NSSavePanel *)window;
    return alone != nil;
  }));
  CHECK(!alone.sheetParent);
  [alone cancel:nil];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseCancel) ]]);
  gHosts = true;
}

static void AnOpenPanelIsCancelledWithItsPage() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSOpenPanel openPanel], popup);
  [popup close];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK([asked.answers isEqual:@[ @(NSModalResponseCancel) ]]);
  CHECK(!home.attachedSheet);
  [home close];
}

static void NothingAsksAgainWhileQuitting() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  Asked asked = Ask([NSSavePanel savePanel], popup);
  gQuitting = true;
  [popup close];
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.4]];
  CHECK(!home.attachedSheet);
  gQuitting = false;
  [home close];
}

int main() {
  @autoreleasepool {
    gFolder = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    CHECK([NSFileManager.defaultManager createDirectoryAtPath:gFolder withIntermediateDirectories:YES attributes:nil error:nil]);
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    AnAnswerPassesThroughOnce();
    ASavePanelAsksAgainWhenItsWindowCloses();
    ASavePanelAsksAgainWhenItsWindowIsOrderedOut();
    ASavePanelBehindOtherSheetsShowsInItsTurn();
    AMinimisedWindowKeepsItsSavePanel();
    ASavePanelStandsAloneWithoutAWindow();
    AnOpenPanelIsCancelledWithItsPage();
    NothingAsksAgainWhileQuitting();
    [NSFileManager.defaultManager removeItemAtPath:gFolder error:nil];
    fprintf(stderr, "every save panel got its answer\n");
  }
  return 0;
}
