#include "ardia/core/ac_password_prompt.h"

#include <optional>
#include <utility>

#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_tab_info.h"
#import "ardia/core/ardiacore_internal.h"
#include "base/functional/bind.h"
#include "base/strings/sys_string_conversions.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_password_prompts.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

void InstallPasswordPrompts() {
  ardia::PasswordPromptHost host;
  host.shows = base::BindRepeating([](content::WebContents* contents) {
    WindowHost* window = WindowHost::ForContents(contents);
    id<ArdiaCoreWindowDelegate> delegate = window ? window->owner().delegate : nil;
    return static_cast<bool>(
        [delegate respondsToSelector:@selector(window:passwordPrompt:forTab:)]);
  });
  host.tell = base::BindRepeating(
      [](content::WebContents* contents, base::DictValue prompt) {
        ArdiaCoreWindow* owner = WindowHost::ForContents(contents)->owner();
        [owner.delegate window:owner
                passwordPrompt:DictionaryFromValue(std::move(prompt))
                        forTab:TabBridge::GetOrCreate(contents)->tab()];
      });
  ardia::InstallPasswordPrompts(std::move(host));
}

NSDictionary<NSString*, id>* PasswordPrompt(content::WebContents* contents) {
  std::optional<base::DictValue> prompt = ardia::OpenPasswordPrompt(contents);
  return prompt ? DictionaryFromValue(std::move(*prompt)) : nil;
}

void ResolvePasswordPrompt(content::WebContents* contents,
                           NSString* action,
                           NSString* username,
                           NSString* password) {
  ardia::ResolvePasswordPrompt(contents, base::SysNSStringToUTF8(action),
                               base::SysNSStringToUTF16(username),
                               base::SysNSStringToUTF16(password));
}

}
