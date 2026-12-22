#ifndef CHROME_BROWSER_ARDIA_AC_AUTOFILL_PROMPTS_H_
#define CHROME_BROWSER_ARDIA_AC_AUTOFILL_PROMPTS_H_

#include <optional>
#include <string_view>

#include "base/functional/callback.h"
#include "base/values.h"

namespace autofill {
class AutofillBubbleHandler;
}

namespace content {
class WebContents;
}

namespace ardia {

struct AutofillPromptHost {
  AutofillPromptHost();
  AutofillPromptHost(AutofillPromptHost&&);
  AutofillPromptHost& operator=(AutofillPromptHost&&);
  ~AutofillPromptHost();

  base::RepeatingCallback<bool(content::WebContents*)> shows;
  base::RepeatingCallback<void(content::WebContents*, base::DictValue)> tell;
};

void InstallAutofillPrompts(AutofillPromptHost host);

autofill::AutofillBubbleHandler& AutofillPromptBubbles();

std::optional<base::DictValue> OpenAutofillPrompt(
    content::WebContents* contents);

void ResolveAutofillPrompt(content::WebContents* contents,
                           int prompt_id,
                           std::string_view action);

}

#endif
