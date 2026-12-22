#include "ardia/desktop/ac_desktop_permission_prompts.h"

#include <string>
#include <utility>

#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/functional/bind.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include "content/public/browser/web_contents.h"

namespace ardia::desktop {

namespace {

std::string KeyOf(content::WebContents* contents) {
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
  return observer ? observer->key() : std::string();
}

}

void InstallDesktopPermissionPrompts(DesktopBridgeEventEmitter emit) {
  PermissionPromptHost host;
  host.shows = base::BindRepeating([](content::WebContents* contents) {
    return !KeyOf(contents).empty();
  });
  host.ask = base::BindRepeating(
      [](const DesktopBridgeEventEmitter& emit, content::WebContents* contents,
         base::DictValue request) {
        std::string key = KeyOf(contents);
        if (key.empty()) {
          return false;
        }
        base::DictValue event;
        event.Set("event", "permissionRequest");
        event.Set("key", std::move(key));
        event.Set("request", std::move(request));
        emit.Run(std::move(event));
        return true;
      },
      emit);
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

}
