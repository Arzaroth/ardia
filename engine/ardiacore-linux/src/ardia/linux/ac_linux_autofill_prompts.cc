#include <optional>
#include <string>
#include <utility>

#include "ardia/linux/ac_linux_page_prompt_policy.h"
#include "ardia/linux/ac_linux_page_prompts_internal.h"
#include "base/functional/bind.h"
#include "chrome/browser/ardia/ac_autofill_prompts.h"
#include "chrome/browser/ui/autofill/autofill_bubble_handler.h"

namespace autofill {
extern AutofillBubbleHandler* (*g_ardia_linux_autofill_bubble_handler)(content::WebContents* web_contents);
}

namespace ardiacore::linux_page_prompts {
namespace {

bool ShowsTab(content::WebContents* contents) {
  return contents && TabFor(contents).window;
}

autofill::AutofillBubbleHandler* HandlerFor(content::WebContents* contents) {
  return ShowsTab(contents) ? &ardia::AutofillPromptBubbles() : nullptr;
}

}

void InstallAutofillPrompts() {
  ardia::AutofillPromptHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.tell = base::BindRepeating([](content::WebContents* contents, base::DictValue prompt) {
    PageEvent(contents, "autofillPrompt", base::Value(std::move(prompt)));
  });
  ardia::InstallAutofillPrompts(std::move(host));
  autofill::g_ardia_linux_autofill_bubble_handler = &HandlerFor;
}

std::optional<base::DictValue> OpenAutofillPrompt(content::WebContents* contents) {
  return ardia::OpenAutofillPrompt(contents);
}

std::string ResolveAutofillPrompt(content::WebContents* contents, const base::ListValue& args) {
  if (args.size() != 2 || !args[0].is_int() || !args[1].is_string()) {
    return "resolveAutofillPrompt requires a prompt id and accept, decline or dismiss";
  }
  if (!ParseAutofillAnswer(args[1].GetString())) {
    return "resolveAutofillPrompt requires accept, decline or dismiss";
  }
  ardia::ResolveAutofillPrompt(contents, args[0].GetInt(), args[1].GetString());
  return std::string();
}

}
