#include "ardia/desktop/ac_desktop_prompts.h"

#include <string>
#include <string_view>
#include <utility>

#include "ardia/desktop/ac_desktop_tab_observer.h"
#include "base/functional/bind.h"
#include "base/no_destructor.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_autofill_prompts.h"
#include "chrome/browser/ardia/ac_device_choosers.h"
#include "chrome/browser/ardia/ac_password_prompts.h"
#include "chrome/browser/ardia/ac_permission_prompts.h"
#include "chrome/browser/ui/autofill/autofill_bubble_handler.h"
#include "content/public/browser/web_contents.h"

namespace autofill {
extern AutofillBubbleHandler* (*g_ardia_linux_autofill_bubble_handler)(
    content::WebContents* web_contents);
}

extern void (*g_ardia_linux_password_bubble_hidden)(
    content::WebContents* web_contents);

extern bool (*g_ardia_linux_tab_leaves_page)(content::WebContents* source,
                                             bool reverse);

namespace ardia::desktop {

namespace {

std::string KeyOf(content::WebContents* contents) {
  DesktopTabObserver* observer = DesktopTabObserver::FromWebContents(contents);
  return observer ? observer->key() : std::string();
}

bool ShowsTab(content::WebContents* contents) {
  return !KeyOf(contents).empty();
}

bool EmitForTab(const DesktopBridgeEventEmitter& emit,
                std::string_view name,
                std::string_view field,
                content::WebContents* contents,
                base::DictValue payload) {
  std::string key = KeyOf(contents);
  if (key.empty()) {
    return false;
  }
  base::DictValue event;
  event.Set("event", name);
  event.Set("key", std::move(key));
  event.Set(field, std::move(payload));
  emit.Run(std::move(event));
  return true;
}

void InstallPermissions(const DesktopBridgeEventEmitter& emit) {
  PermissionPromptHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.ask = base::BindRepeating(&EmitForTab, emit, "permissionRequest",
                                 "request");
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

void InstallDevices(const DesktopBridgeEventEmitter& emit) {
  DeviceChooserHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.tell = base::BindRepeating(
      [](const DesktopBridgeEventEmitter& emit, content::WebContents* contents,
         base::DictValue state) {
        EmitForTab(emit, "deviceChooser", "chooser", contents,
                   std::move(state));
      },
      emit);
  host.offers_help = true;
  InstallDeviceChoosers(std::move(host));
}

void InstallPasswords(const DesktopBridgeEventEmitter& emit) {
  PasswordPromptHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.tell = base::BindRepeating(
      [](const DesktopBridgeEventEmitter& emit, content::WebContents* contents,
         base::DictValue prompt) {
        EmitForTab(emit, "passwordPrompt", "prompt", contents,
                   std::move(prompt));
      },
      emit);
  InstallPasswordPrompts(std::move(host));
  g_ardia_linux_password_bubble_hidden = &WithdrawPasswordPrompt;
}

autofill::AutofillBubbleHandler* AutofillBubblesFor(
    content::WebContents* contents) {
  return ShowsTab(contents) ? &AutofillPromptBubbles() : nullptr;
}

void InstallAutofill(const DesktopBridgeEventEmitter& emit) {
  AutofillPromptHost host;
  host.shows = base::BindRepeating(&ShowsTab);
  host.tell = base::BindRepeating(
      [](const DesktopBridgeEventEmitter& emit, content::WebContents* contents,
         base::DictValue prompt) {
        EmitForTab(emit, "autofillPrompt", "prompt", contents,
                   std::move(prompt));
      },
      emit);
  InstallAutofillPrompts(std::move(host));
  autofill::g_ardia_linux_autofill_bubble_handler = &AutofillBubblesFor;
}

DesktopBridgeEventEmitter& TabEmitter() {
  static base::NoDestructor<DesktopBridgeEventEmitter> emitter;
  return *emitter;
}

bool TabLeavesPage(content::WebContents* contents, bool reverse) {
  std::string key = contents ? KeyOf(contents) : std::string();
  if (key.empty() ||
      !(PermissionPromptWaits(contents) || DevicePromptWaits(contents) ||
        PasswordPromptWaits(contents) || OpenAutofillPrompt(contents))) {
    return false;
  }
  base::DictValue event;
  event.Set("event", "tabLeavesPage");
  event.Set("key", std::move(key));
  event.Set("back", reverse);
  TabEmitter().Run(std::move(event));
  return true;
}

}

void InstallDesktopPrompts(DesktopBridgeEventEmitter emit) {
  TabEmitter() = emit;
  g_ardia_linux_tab_leaves_page = &TabLeavesPage;
  InstallPermissions(emit);
  InstallDevices(emit);
  InstallPasswords(emit);
  InstallAutofill(emit);
}

}
