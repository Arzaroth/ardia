#include "ardia/core/ac_permissions.h"

#include <utility>

#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_fake_media.h"
#include "ardia/core/ac_test_system_permissions.h"
#include "base/functional/bind.h"
#include "base/strings/sys_string_conversions.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

namespace {

NSString* TextOf(const base::DictValue& request, std::string_view key) {
  const std::string* text = request.FindString(key);
  return base::SysUTF8ToNSString(text ? *text : std::string());
}

bool AskHost(content::WebContents* contents, base::DictValue request) {
  NSMutableArray<NSString*>* kinds = [NSMutableArray array];
  if (const base::ListValue* permissions = request.FindList("permissions")) {
    for (const base::Value& kind : *permissions) {
      [kinds addObject:base::SysUTF8ToNSString(kind.GetString())];
    }
  }
  HostPermissionRequest(contents, @{
    @"id" : TextOf(request, "id"),
    @"origin" : TextOf(request, "origin"),
    @"permissions" : kinds,
  });
  return true;
}

}

void InstallPermissionPrompts() {
  MaybeInstallTestSystemPermissions();
  InstallFakeMediaDevices();
  ardia::PermissionPromptHost host;
  host.shows = base::BindRepeating([](content::WebContents* contents) {
    return WindowHost::ForContents(contents) != nullptr;
  });
  host.ask = base::BindRepeating(&AskHost);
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
