#pragma once

#import <AppKit/AppKit.h>

namespace kept_panels {

using Finish = void (^)(NSModalResponse);

struct Desk {
  bool (^quitting)();
  bool (^hosts)(NSWindow *window);
};

void ReturnPicks(NSSavePanel *panel, NSArray<NSURL *> *picks);
void Begin(NSSavePanel *panel, NSWindow *parent, Finish finish, Desk desk, void (^begin)(Finish finish));

}
