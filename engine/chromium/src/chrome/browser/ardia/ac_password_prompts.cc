#include "chrome/browser/ardia/ac_password_prompts.h"

#include <set>
#include <utility>

#include "ardia/core/ac_hooks.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "chrome/browser/ui/passwords/passwords_model_delegate.h"
#include "components/password_manager/core/browser/password_form.h"
#include "components/password_manager/core/browser/password_string.h"
#include "components/password_manager/core/common/password_manager_ui.h"
#include "content/public/browser/web_contents.h"
#include "url/origin.h"

namespace ardia {

namespace {

using password_manager::ui::State;

PasswordPromptHost& Host() {
  static base::NoDestructor<PasswordPromptHost> host;
  return *host;
}

base::WeakPtr<PasswordsModelDelegate> ModelFor(content::WebContents* contents) {
  return contents ? PasswordsModelDelegateFromWebContents(contents) : nullptr;
}

bool Confirms(State state) {
  return state == State::SAVE_CONFIRMATION_STATE ||
         state == State::UPDATE_CONFIRMATION_STATE;
}

const char* NameOf(State state) {
  switch (state) {
    case State::PENDING_PASSWORD_STATE:
      return "save";
    case State::PENDING_PASSWORD_UPDATE_STATE:
      return "update";
    case State::SAVE_CONFIRMATION_STATE:
    case State::UPDATE_CONFIRMATION_STATE:
      return "saved";
    default:
      return nullptr;
  }
}

std::set<const content::WebContents*>& Asking() {
  static base::NoDestructor<std::set<const content::WebContents*>> asking;
  return *asking;
}

bool Accepts(State state, std::string_view action) {
  if (action == "save" || action == "update") {
    return state == State::PENDING_PASSWORD_STATE ||
           state == State::PENDING_PASSWORD_UPDATE_STATE;
  }
  if (action == "never") {
    return state == State::PENDING_PASSWORD_STATE;
  }
  if (action == "nope") {
    return state == State::PENDING_PASSWORD_UPDATE_STATE;
  }
  return action == "dismiss";
}

bool HandlePasswordBubble(content::WebContents* contents) {
  if (!contents || !Host().shows || !Host().shows.Run(contents)) {
    return false;
  }
  std::optional<base::DictValue> prompt = OpenPasswordPrompt(contents);
  if (!prompt) {
    return false;
  }
  base::WeakPtr<PasswordsModelDelegate> model = ModelFor(contents);
  model->OnBubbleShown();
  if (Confirms(model->GetState())) {
    Asking().erase(contents);
  } else {
    Asking().insert(contents);
  }
  Host().tell.Run(contents, std::move(*prompt));
  if (model && Confirms(model->GetState())) {
    model->OnBubbleHidden();
  }
  return true;
}

}

PasswordPromptHost::PasswordPromptHost() = default;
PasswordPromptHost::PasswordPromptHost(PasswordPromptHost&&) = default;
PasswordPromptHost& PasswordPromptHost::operator=(PasswordPromptHost&&) =
    default;
PasswordPromptHost::~PasswordPromptHost() = default;

void InstallPasswordPrompts(PasswordPromptHost host) {
  Host() = std::move(host);
  g_ardia_password_bubble = &HandlePasswordBubble;
}

bool PasswordPromptWaits(content::WebContents* contents) {
  base::WeakPtr<PasswordsModelDelegate> model = ModelFor(contents);
  return model && Asking().contains(contents) &&
         (model->GetState() == State::PENDING_PASSWORD_STATE ||
          model->GetState() == State::PENDING_PASSWORD_UPDATE_STATE);
}

void WithdrawPasswordPrompt(content::WebContents* contents) {
  if (contents && contents->IsBeingDestroyed()) {
    Asking().erase(contents);
  }
  if (!contents || contents->IsBeingDestroyed() ||
      contents->GetVisibility() == content::Visibility::HIDDEN ||
      !Host().shows || !Host().shows.Run(contents)) {
    return;
  }
  Asking().erase(contents);
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(
                     [](base::WeakPtr<PasswordsModelDelegate> model) {
                       if (model) {
                         model->OnBubbleHidden();
                       }
                     },
                     ModelFor(contents)));
  base::DictValue prompt;
  prompt.Set("state", "saved");
  prompt.Set("origin", "");
  prompt.Set("username", "");
  prompt.Set("passwordLength", 0);
  prompt.Set("federation", "");
  prompt.Set("usernames", base::ListValue());
  Host().tell.Run(contents, std::move(prompt));
}

std::optional<base::DictValue> OpenPasswordPrompt(
    content::WebContents* contents) {
  base::WeakPtr<PasswordsModelDelegate> model = ModelFor(contents);
  const char* name = model ? NameOf(model->GetState()) : nullptr;
  if (!name) {
    return std::nullopt;
  }
  std::string username;
  std::string federation;
  int length = 0;
  if (model->GetState() != State::UPDATE_CONFIRMATION_STATE) {
    const password_manager::PasswordForm& form = model->GetPendingPassword();
    username = base::UTF16ToUTF8(form.username_value);
    length = static_cast<int>(form.password_value.size());
    if (form.federation_origin.IsValid()) {
      federation = form.federation_origin.Serialize();
    }
  }
  base::ListValue usernames;
  for (const auto& form : model->GetCurrentForms()) {
    if (form && !form->username_value.empty()) {
      usernames.Append(base::UTF16ToUTF8(form->username_value));
    }
  }
  base::DictValue prompt;
  prompt.Set("state", name);
  prompt.Set("origin", model->GetOrigin().Serialize());
  prompt.Set("username", username);
  prompt.Set("passwordLength", length);
  prompt.Set("federation", federation);
  prompt.Set("usernames", std::move(usernames));
  return prompt;
}

void ResolvePasswordPrompt(content::WebContents* contents,
                           std::string_view action,
                           const std::u16string& username,
                           std::u16string password) {
  base::WeakPtr<PasswordsModelDelegate> model = ModelFor(contents);
  if (!model || !Accepts(model->GetState(), action)) {
    return;
  }
  Asking().erase(contents);
  if (action == "save" || action == "update") {
    const password_manager::PasswordForm& pending = model->GetPendingPassword();
    model->SavePassword(
        username.empty() ? pending.username_value : username,
        password.empty() ? pending.password_value
                         : password_manager::PasswordString(std::move(password)));
  } else if (action == "never") {
    model->NeverSavePassword();
  } else if (action == "nope") {
    model->OnNopeUpdateClicked();
  }
  if (model) {
    model->OnBubbleHidden();
  }
}

}
