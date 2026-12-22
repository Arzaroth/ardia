#import <AppKit/AppKit.h>
#include <iostream>
#include <sstream>
#include <string>
#include <vector>

@interface CGVirtualDisplayDescriptor : NSObject
@property(retain) dispatch_queue_t queue;
@property(retain) NSString* name;
@property CGPoint whitePoint, redPrimary, greenPrimary, bluePrimary;
@property unsigned int maxPixelsWide, maxPixelsHigh, productID, vendorID, serialNum;
@property CGSize sizeInMillimeters;
@property(copy) void (^terminationHandler)(id, id);
@end
@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(unsigned int)width height:(unsigned int)height refreshRate:(double)rate;
@end
@interface CGVirtualDisplaySettings : NSObject
@property(retain) NSArray* modes;
@property unsigned int hiDPI;
@end
@interface CGVirtualDisplay : NSObject
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor*)descriptor;
- (BOOL)applySettings:(CGVirtualDisplaySettings*)settings;
@property(readonly) unsigned int displayID;
@end

static CGVirtualDisplay* display;

static BOOL Resize(unsigned width, unsigned height, bool sharp) {
  CGVirtualDisplaySettings* settings = [NSClassFromString(@"CGVirtualDisplaySettings") new];
  settings.hiDPI = sharp;
  settings.modes = @[ [[NSClassFromString(@"CGVirtualDisplayMode") alloc] initWithWidth:width height:height refreshRate:60] ];
  return [display applySettings:settings];
}

static std::string Attach(unsigned serial, unsigned width, unsigned height, bool sharp) {
  Class kind = NSClassFromString(@"CGVirtualDisplay");
  if (!kind) return "{\"error\":\"macOS has no CGVirtualDisplay\"}";
  CGVirtualDisplayDescriptor* about = [NSClassFromString(@"CGVirtualDisplayDescriptor") new];
  about.queue = dispatch_get_main_queue();
  about.name = @"Ardia test display";
  about.maxPixelsWide = 3840;
  about.maxPixelsHigh = 2160;
  about.sizeInMillimeters = CGSizeMake(600, 340);
  about.productID = 0xF6;
  about.vendorID = 0xF6F6;
  about.serialNum = serial;
  about.whitePoint = CGPointMake(0.3127, 0.3290);
  about.redPrimary = CGPointMake(0.64, 0.33);
  about.greenPrimary = CGPointMake(0.30, 0.60);
  about.bluePrimary = CGPointMake(0.15, 0.06);
  display = [[kind alloc] initWithDescriptor:about];
  if (!display) return "{\"error\":\"macOS refused to create the virtual display\"}";
  if (!Resize(width, height, sharp)) return "{\"error\":\"macOS refused the display's size\"}";
  return "{\"id\":" + std::to_string(display.displayID) + "}";
}

static std::string Main(bool ours) {
  uint32_t count = 0;
  CGDirectDisplayID ids[16];
  CGGetActiveDisplayList(16, ids, &count);
  CGDirectDisplayID first = 0;
  for (uint32_t i = 0; i < count; ++i) if ((ids[i] == display.displayID) == ours) { first = ids[i]; break; }
  if (!first) return "{\"error\":\"no such display\"}";
  CGDisplayConfigRef change;
  CGError problem = CGBeginDisplayConfiguration(&change);
  CGFloat x = CGDisplayBounds(first).size.width;
  CGConfigureDisplayOrigin(change, first, 0, 0);
  for (uint32_t i = 0; i < count; ++i) if (ids[i] != first) { CGConfigureDisplayOrigin(change, ids[i], (int32_t)x, 0); x += CGDisplayBounds(ids[i]).size.width; }
  if (!problem) problem = CGCompleteDisplayConfiguration(change, kCGConfigureForAppOnly);
  return "{\"status\":" + std::to_string(problem) + "}";
}

static std::string List() {
  uint32_t count = 0;
  CGDirectDisplayID ids[16];
  CGGetActiveDisplayList(16, ids, &count);
  std::ostringstream out;
  out << "[";
  for (uint32_t i = 0; i < count; ++i) {
    CGRect at = CGDisplayBounds(ids[i]);
    CGDisplayModeRef mode = CGDisplayCopyDisplayMode(ids[i]);
    double scale = mode && CGDisplayModeGetWidth(mode) ? (double)CGDisplayModeGetPixelWidth(mode) / CGDisplayModeGetWidth(mode) : 0;
    if (mode) CGDisplayModeRelease(mode);
    out << (i ? "," : "") << "{\"id\":" << ids[i] << ",\"x\":" << at.origin.x << ",\"y\":" << at.origin.y << ",\"w\":" << at.size.width << ",\"h\":" << at.size.height << ",\"scale\":" << scale << ",\"main\":" << (CGDisplayIsMain(ids[i]) ? "true" : "false") << ",\"ours\":" << (display && ids[i] == display.displayID ? "true" : "false") << "}";
  }
  out << "]";
  return out.str();
}

static std::string Windows(int pid) {
  NSArray* all = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID));
  std::ostringstream out;
  out << "[";
  bool any = false;
  for (NSDictionary* one in all) {
    if ([one[(id)kCGWindowOwnerPID] intValue] != pid) continue;
    CGRect at;
    CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)one[(id)kCGWindowBounds], &at);
    if (at.size.width < 400 || at.size.height < 300) continue;
    out << (any ? "," : "") << "{\"number\":" << [one[(id)kCGWindowNumber] intValue] << ",\"x\":" << at.origin.x << ",\"y\":" << at.origin.y << ",\"w\":" << at.size.width << ",\"h\":" << at.size.height << ",\"shown\":" << ([one[(id)kCGWindowIsOnscreen] boolValue] ? "true" : "false") << "}";
    any = true;
  }
  out << "]";
  return out.str();
}

static std::string Asking() {
  NSArray* askers = @[ @"UserNotificationCenter", @"SecurityAgent", @"coreautha", @"universalAccessAuthWarn", @"CoreServicesUIAgent", @"tccd" ];
  NSArray* all = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
  std::string found;
  for (NSDictionary* one in all) {
    NSString* owner = one[(id)kCGWindowOwnerName];
    if (![askers containsObject:owner]) continue;
    found += (found.empty() ? "\"" : ",\"") + std::string(owner.UTF8String) + "\"";
  }
  return "[" + found + "]";
}

static std::string Answer(const std::string& line) {
  std::istringstream in(line);
  std::string what;
  in >> what;
  if (what == "attach") { unsigned serial, w, h, sharp; in >> serial >> w >> h >> sharp; return Attach(serial, w, h, sharp); }
  if (what == "size") { unsigned w, h, sharp; in >> w >> h >> sharp; return Resize(w, h, sharp) ? "{\"ok\":true}" : "{\"error\":\"macOS refused the size\"}"; }
  if (what == "main") { int ours; in >> ours; return Main(ours); }
  if (what == "remove") { @autoreleasepool { display = nil; } return "{\"ok\":true}"; }
  if (what == "list") return List();
  if (what == "windows") { int pid; in >> pid; return Windows(pid); }
  if (what == "asking") return Asking();
  if (what == "check") return NSClassFromString(@"CGVirtualDisplay") ? "{\"class\":true}" : "{\"class\":false}";
  return "{\"error\":\"unknown\"}";
}

int main() {
  @autoreleasepool {
    [NSApplication sharedApplication];
    NSApp.activationPolicy = NSApplicationActivationPolicyProhibited;
    dispatch_async(dispatch_get_global_queue(0, 0), ^{
      std::string line;
      while (std::getline(std::cin, line)) {
        __block std::string answer;
        dispatch_sync(dispatch_get_main_queue(), ^{ @autoreleasepool { answer = Answer(line); } });
        std::cout << answer << std::endl;
      }
      dispatch_async(dispatch_get_main_queue(), ^{ display = nil; exit(0); });
    });
    [NSApp run];
  }
}
