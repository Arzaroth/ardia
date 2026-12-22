#import "../src/macos/sheets/kept_panels.mm"

#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

#include <cstdio>
#include <cstdlib>
#include <initializer_list>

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

static void ALateAnswerFromTheLostPanelWins() {
  for (NSModalResponse late : {NSModalResponseOK, NSModalResponseCancel}) {
    for (int when = 0; when < 3; ++when) {
      NSWindow *home = Window(@"home"), *popup = Window(@"popup");
      NSMutableArray<NSNumber *> *answers = [NSMutableArray array];
      __block kept_panels::Finish slow = nil;
      NSSavePanel *panel = [NSSavePanel savePanel];
      panel.directoryURL = [NSURL fileURLWithPath:gFolder isDirectory:YES];
      panel.nameFieldStringValue = @"first.bin";
      kept_panels::Desk desk = {^{ return gQuitting; }, ^(NSWindow *) { return gHosts; }};
      kept_panels::Begin(panel, popup, ^(NSModalResponse response) { [answers addObject:@(response)]; }, desk, ^(kept_panels::Finish finish) {
        slow = finish;
        [panel beginSheetModalForWindow:popup completionHandler:^(NSModalResponse) {}];
      });
      CHECK(Until(^{ return popup.attachedSheet == panel; }));
      if (when == 0) {
        [popup close];
        slow(late);
      } else {
        [popup orderOut:nil];
        NSSavePanel *fresh = Replaced(home);
        fresh.nameFieldStringValue = @"second.bin";
        if (when == 1) {
          slow(late);
        } else {
          [home endSheet:fresh returnCode:NSModalResponseOK];
          CHECK(Until(^{ return answers.count == 1; }));
          slow(late);
        }
      }
      const bool wins = late == NSModalResponseOK && when < 2;
      if (wins) {
        CHECK([panel.URL.lastPathComponent isEqual:@"first.bin"]);
      } else if (when < 2) {
        CHECK(answers.count == 0);
        [home endSheet:Replaced(home) returnCode:NSModalResponseOK];
      }
      CHECK(Until(^{ return answers.count == 1; }));
      [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.3]];
      CHECK([answers isEqual:@[ @(NSModalResponseOK) ]]);
      CHECK(!home.attachedSheet);
      [home close];
      [popup close];
    }
  }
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

@interface FormatChoice : NSObject
@property(nonatomic, weak) NSSavePanel *panel;
@end

@implementation FormatChoice
- (void)choose:(NSPopUpButton *)menu {
  self.panel.allowedContentTypes = @[ menu.indexOfSelectedItem ? UTTypePlainText : UTTypeHTML ];
}
@end

static void TheFormatMenuStillWorksAfterThePanelMoves() {
  NSWindow *home = Window(@"home"), *popup = Window(@"popup");
  NSSavePanel *panel = [NSSavePanel savePanel];
  NSPopUpButton *formats = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(0, 0, 200, 30) pullsDown:NO];
  [formats addItemsWithTitles:@[ @"Web page", @"Text" ]];
  FormatChoice *choice = [FormatChoice new];
  choice.panel = panel;
  formats.target = choice;
  formats.action = @selector(choose:);
  NSView *accessory = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 200, 30)];
  [accessory addSubview:formats];
  panel.accessoryView = accessory;
  panel.allowedContentTypes = @[ UTTypeHTML ];
  Asked asked = Ask(panel, popup);
  [popup close];
  NSSavePanel *moved = Replaced(home);
  CHECK(moved.accessoryView == accessory);
  CHECK([moved.allowedContentTypes isEqual:@[ UTTypeHTML ]]);
  [formats.menu performActionForItemAtIndex:1];
  CHECK([moved.allowedContentTypes isEqual:@[ UTTypePlainText ]]);
  [home endSheet:moved returnCode:NSModalResponseOK];
  CHECK(Until(^{ return asked.answers.count == 1; }));
  CHECK(asked.panel.accessoryView == accessory);
  CHECK(formats.indexOfSelectedItem == 1);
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
  NSWindow *late = Window(@"late");
  Asked askedLate = Ask([NSSavePanel savePanel], late);
  [late close];
  gQuitting = true;
  [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.4]];
  CHECK(!home.attachedSheet);
  CHECK(askedLate.answers.count == 0);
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
    ALateAnswerFromTheLostPanelWins();
    ASavePanelBehindOtherSheetsShowsInItsTurn();
    AMinimisedWindowKeepsItsSavePanel();
    ASavePanelStandsAloneWithoutAWindow();
    AnOpenPanelIsCancelledWithItsPage();
    TheFormatMenuStillWorksAfterThePanelMoves();
    NothingAsksAgainWhileQuitting();
    [NSFileManager.defaultManager removeItemAtPath:gFolder error:nil];
    fprintf(stderr, "every save panel got its answer\n");
  }
  return 0;
}
