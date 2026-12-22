#include "ardia/core/ac_permissions.h"

#include <utility>

#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_fake_media.h"
#include "ardia/core/ac_tab_info.h"
#include "ardia/core/ac_test_system_permissions.h"
#include "base/functional/bind.h"
#include "base/strings/sys_string_conversions.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

void InstallPermissionPrompts() {
  MaybeInstallTestSystemPermissions();
  InstallFakeMediaDevices();
  ardia::PermissionPromptHost host;
  host.shows = base::BindRepeating([](content::WebContents* contents) {
    return WindowHost::ForContents(contents) != nullptr;
  });
  host.ask = base::BindRepeating(
      [](content::WebContents* contents, base::DictValue request) {
        HostPermissionRequest(contents, DictionaryFromValue(std::move(request)));
        return true;
      });
  host.dismissed = base::BindRepeating([](const std::string& id) {
    HostPermissionRequestDismissed(base::SysUTF8ToNSString(id));
  });
  ardia::InstallPermissionPrompts(std::move(host));
}

void ResolvePermission(const std::string& request_id,
                       const std::string& result,
                       bool remember) {
  ardia::ResolvePermissionPrompt(request_id, result, remember);
}

}
