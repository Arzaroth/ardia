#include "ardia/core/ac_autofill_prompt.h"

#include <optional>
#include <utility>

#include "ardia/core/ac_browser.h"
#include "ardia/core/ac_tab_info.h"
#import "ardia/core/ardiacore_internal.h"
#include "base/functional/bind.h"
#include "base/strings/sys_string_conversions.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_autofill_prompts.h"
#include "content/public/browser/web_contents.h"

namespace ardiacore {

void InstallAutofillPrompts() {
  ardia::AutofillPromptHost host;
  host.shows = base::BindRepeating([](content::WebContents* contents) {
    WindowHost* window = WindowHost::ForContents(contents);
    id<ArdiaCoreWindowDelegate> delegate = window ? window->owner().delegate : nil;
    return static_cast<bool>(
        [delegate respondsToSelector:@selector(window:autofillPrompt:forTab:)]);
  });
  host.tell = base::BindRepeating(
      [](content::WebContents* contents, base::DictValue prompt) {
        ArdiaCoreWindow* owner = WindowHost::ForContents(contents)->owner();
        [owner.delegate window:owner
                autofillPrompt:DictionaryFromValue(std::move(prompt))
                        forTab:TabBridge::GetOrCreate(contents)->tab()];
      });
  ardia::InstallAutofillPrompts(std::move(host));
}

NSDictionary<NSString*, id>* AutofillPrompt(content::WebContents* contents) {
  std::optional<base::DictValue> prompt = ardia::OpenAutofillPrompt(contents);
  return prompt ? DictionaryFromValue(std::move(*prompt)) : nil;
}

void ResolveAutofillPrompt(content::WebContents* contents,
                           NSInteger prompt_id,
                           NSString* action) {
  ardia::ResolveAutofillPrompt(contents, static_cast<int>(prompt_id),
                               base::SysNSStringToUTF8(action));
}

}
