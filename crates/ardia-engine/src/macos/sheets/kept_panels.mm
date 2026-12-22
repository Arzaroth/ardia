#import "kept_panels.h"

#import <objc/runtime.h>

#include <initializer_list>

namespace kept_panels {
namespace {

const void *const kPicksKey = &kPicksKey;
const void *const kKeptKey = &kKeptKey;
constexpr int64_t kDetachedGrace = NSEC_PER_SEC;

bool CanHost(NSWindow *window, const Desk &desk) {
  return window.visible && !window.miniaturized && window.onActiveSpace && !window.attachedSheet && !window.sheetParent &&
         (window.styleMask & NSWindowStyleMaskTitled) && window.level == NSNormalWindowLevel && desk.hosts(window);
}

NSWindow *Host(NSWindow *asked, const Desk &desk) {
  if (CanHost(asked, desk)) return asked;
  for (NSWindow *window in NSApp.orderedWindows)
    if (CanHost(window, desk)) return window;
  return nil;
}

NSSavePanel *Replacement(NSSavePanel *lost) {
  NSSavePanel *fresh = [NSSavePanel savePanel];
  fresh.title = lost.title;
  fresh.message = lost.message;
  fresh.prompt = lost.prompt;
  fresh.nameFieldLabel = lost.nameFieldLabel;
  fresh.allowedContentTypes = lost.allowedContentTypes;
  fresh.allowsOtherFileTypes = lost.allowsOtherFileTypes;
  fresh.canSelectHiddenExtension = lost.canSelectHiddenExtension;
  fresh.extensionHidden = lost.extensionHidden;
  fresh.canCreateDirectories = lost.canCreateDirectories;
  fresh.treatsFilePackagesAsDirectories = lost.treatsFilePackagesAsDirectories;
  fresh.showsHiddenFiles = lost.showsHiddenFiles;
  fresh.showsTagField = lost.showsTagField;
  fresh.tagNames = lost.tagNames;
  fresh.directoryURL = lost.directoryURL;
  fresh.nameFieldStringValue = lost.nameFieldStringValue;
  fresh.delegate = lost.delegate;
  NSView *accessory = lost.accessoryView;
  lost.accessoryView = nil;
  fresh.accessoryView = accessory;
  return fresh;
}

void AskAgain(NSSavePanel *lost, NSWindow *asked, Finish finish, Desk desk) {
  if ([lost isKindOfClass:NSOpenPanel.class]) return finish(NSModalResponseCancel);
  NSSavePanel *fresh = Replacement(lost);
  Finish answer = ^(NSModalResponse response) {
    if (response == NSModalResponseOK && fresh.URL) {
      ReturnPicks(lost, @[ fresh.URL ]);
      lost.tagNames = fresh.tagNames;
    }
    lost.accessoryView = fresh.accessoryView;
    finish(response);
  };
  NSLog(@"[ardia-engine] a save panel was lost before anyone answered, so it asks again");
  if (NSWindow *host = Host(asked, desk)) {
    Begin(fresh, host, answer, desk, ^(Finish finished) {
      [fresh beginSheetModalForWindow:host completionHandler:finished];
    });
  } else {
    fresh.level = NSModalPanelWindowLevel;
    [fresh beginWithCompletionHandler:answer];
  }
}

}

void ReturnPicks(NSSavePanel *panel, NSArray<NSURL *> *picks) {
  objc_setAssociatedObject(panel, kPicksKey, picks, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  static NSMutableSet<NSValue *> *patched = [NSMutableSet set];
  for (SEL selector : {@selector(URLs), @selector(URL)}) {
    Method method = class_getInstanceMethod(object_getClass(panel), selector);
    if (!method || [patched containsObject:[NSValue valueWithPointer:method]]) continue;
    [patched addObject:[NSValue valueWithPointer:method]];
    auto original = (id (*)(id, SEL))method_getImplementation(method);
    const bool many = selector == @selector(URLs);
    method_setImplementation(method, imp_implementationWithBlock(^id(id self_) {
      NSArray<NSURL *> *urls = objc_getAssociatedObject(self_, kPicksKey);
      if (urls) return many ? urls : urls.firstObject;
      return original(self_, selector);
    }));
  }
}

void Begin(NSSavePanel *panel, NSWindow *parent, Finish finish, Desk desk, void (^begin)(Finish finish)) {
  if (!parent || !finish || objc_getAssociatedObject(panel, kKeptKey)) return begin(finish);
  objc_setAssociatedObject(panel, kKeptKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
  __block bool settled = false;
  __block bool attached = false;
  NSMutableArray *watches = [NSMutableArray array];
  void (^settle)() = ^{
    settled = true;
    objc_setAssociatedObject(panel, kKeptKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    for (id watch in watches) [NSNotificationCenter.defaultCenter removeObserver:watch];
    [watches removeAllObjects];
  };
  void (^recover)() = ^{
    if (settled || desk.quitting()) return;
    settle();
    if (NSWindow *holder = panel.sheetParent) [holder endSheet:panel returnCode:NSModalResponseCancel];
    [panel orderOut:nil];
    dispatch_async(dispatch_get_main_queue(), ^{
      AskAgain(panel, parent, finish, desk);
    });
  };
  void (^watch)(NSNotificationName, void (^)()) = ^(NSNotificationName name, void (^act)()) {
    [watches addObject:[NSNotificationCenter.defaultCenter addObserverForName:name
                                                                       object:parent
                                                                        queue:nil
                                                                   usingBlock:^(NSNotification *) {
                                                                     act();
                                                                   }]];
  };
  void (^noteAttached)() = ^{
    attached = attached || parent.attachedSheet == panel;
  };
  watch(NSWindowWillCloseNotification, recover);
  watch(NSWindowWillBeginSheetNotification, ^{
    dispatch_async(dispatch_get_main_queue(), noteAttached);
  });
  watch(NSWindowDidEndSheetNotification, ^{
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, kDetachedGrace), dispatch_get_main_queue(), ^{
      const bool waits = !attached && parent.attachedSheet;
      if (!waits && !panel.sheetParent && !panel.visible) recover();
    });
  });
  begin(^(NSModalResponse response) {
    if (settled) return;
    settle();
    finish(response);
  });
  noteAttached();
}

}
