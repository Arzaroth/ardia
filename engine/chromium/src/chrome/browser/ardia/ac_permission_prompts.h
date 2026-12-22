#ifndef CHROME_BROWSER_ARDIA_AC_PERMISSION_PROMPTS_H_
#define CHROME_BROWSER_ARDIA_AC_PERMISSION_PROMPTS_H_

#include <string>

#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class WebContents;
}

namespace ardia {

struct PermissionPromptHost {
  PermissionPromptHost();
  PermissionPromptHost(PermissionPromptHost&&);
  PermissionPromptHost& operator=(PermissionPromptHost&&);
  ~PermissionPromptHost();

  base::RepeatingCallback<bool(content::WebContents*)> shows;
  base::RepeatingCallback<bool(content::WebContents*, base::DictValue)> ask;
  base::RepeatingCallback<void(const std::string&)> dismissed;
};

void InstallPermissionPrompts(PermissionPromptHost host);

bool PermissionPromptWaits(content::WebContents* contents);

void ResolvePermissionPrompt(const std::string& id,
                             const std::string& result,
                             bool remember);

}

#endif
