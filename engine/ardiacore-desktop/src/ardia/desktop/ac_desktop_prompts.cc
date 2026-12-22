#include "ardia/desktop/ac_desktop_prompts.h"

#include <string>
#include <string_view>
#include <utility>

#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/functional/bind.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_device_choosers.h"
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include "content/public/browser/web_contents.h"

namespace ardia::desktop {

namespace {

std::string KeyOf(content::WebContents* contents) {
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
  return observer ? observer->key() : std::string();
}

bool ShowsTab(content::WebContents* contents) {
  return !KeyOf(contents).empty();
}

bool EmitForTab(const DesktopBridgeEventEmitter& emit,
                std::string_view name,
                std::string_view field,
                content::WebContents* contents,
                base::DictValue payload) {
  std::string key = KeyOf(contents);
  if (key.empty()) {
    return false;
  }
  base::DictValue event;
  event.Set("event", name);
  event.Set("key", std::move(key));
  event.Set(field, std::move(payload));
  emit.Run(std::move(event));
  return true;
}

void InstallPermissions(const DesktopBridgeEventEmitter& emit) {
  PermissionPromptHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.ask = base::BindRepeating(&EmitForTab, emit, "permissionRequest",
                                 "request");
  host.dismissed = base::BindRepeating(
      [](const DesktopBridgeEventEmitter& emit, const std::string& id) {
        base::DictValue event;
        event.Set("event", "permissionDismissed");
        event.Set("requestId", id);
        emit.Run(std::move(event));
      },
      emit);
  InstallPermissionPrompts(std::move(host));
}

void InstallDevices(const DesktopBridgeEventEmitter& emit) {
  DeviceChooserHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.tell = base::BindRepeating(
      [](const DesktopBridgeEventEmitter& emit, content::WebContents* contents,
         base::DictValue state) {
        EmitForTab(emit, "deviceChooser", "chooser", contents,
                   std::move(state));
      },
      emit);
  InstallDeviceChoosers(std::move(host));
}

}

void InstallDesktopPrompts(DesktopBridgeEventEmitter emit) {
  InstallPermissions(emit);
  InstallDevices(emit);
}

}
