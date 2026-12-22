#ifndef CHROME_BROWSER_ARDIA_AC_PASSWORD_PROMPTS_H_
#define CHROME_BROWSER_ARDIA_AC_PASSWORD_PROMPTS_H_

#include <optional>
#include <string>
#include <string_view>

#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class WebContents;
}

namespace ardia {

struct PasswordPromptHost {
  PasswordPromptHost();
  PasswordPromptHost(PasswordPromptHost&&);
  PasswordPromptHost& operator=(PasswordPromptHost&&);
  ~PasswordPromptHost();

  base::RepeatingCallback<bool(content::WebContents*)> shows;
  base::RepeatingCallback<void(content::WebContents*, base::DictValue)> tell;
};

void InstallPasswordPrompts(PasswordPromptHost host);

void WithdrawPasswordPrompt(content::WebContents* contents);

bool PasswordPromptWaits(content::WebContents* contents);

std::optional<base::DictValue> OpenPasswordPrompt(
    content::WebContents* contents);

void ResolvePasswordPrompt(content::WebContents* contents,
                           std::string_view action,
                           const std::u16string& username,
                           std::u16string password);

}

#endif
