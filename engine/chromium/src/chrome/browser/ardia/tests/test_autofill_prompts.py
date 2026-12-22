import os
import pathlib
import re
import subprocess
import tempfile
import unittest

from test_permission_prompts import SOURCE, STUBS as SHARED_STUBS

CORE = SOURCE / 'chrome/browser/ardia/ac_autofill_prompts.cc'

STUBS = {
    **{name: SHARED_STUBS[name] for name in (
        'base/functional/callback.h', 'base/location.h', 'base/memory/raw_ptr.h', 'base/memory/weak_ptr.h',
        'base/no_destructor.h')},
    'base/functional/bind.h': r'''
#pragma once
#include <type_traits>
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
namespace base {
template <class T, class R>
auto BindOnce(R (T::*method)(), WeakPtr<T> target) {
  return [=] { if (T* live = target.get()) (live->*method)(); };
}
template <class F, class... A>
  requires(!std::is_member_function_pointer_v<F>)
auto BindOnce(F f, A... a) {
  return [=](auto... rest) { f(a..., rest...); };
}
}
''',
    'base/strings/utf_string_conversions.h': r'''
#pragma once
#include <string>
namespace base {
inline std::string UTF16ToUTF8(const std::u16string& s) {
  std::string out;
  for (char16_t c : s) out += c < 128 ? static_cast<char>(c) : '*';
  return out;
}
}
''',
    'base/values.h': r'''
#pragma once
#include <map>
#include <string>
#include <string_view>
#include <vector>
#include "base/strings/utf_string_conversions.h"
namespace base {
struct DictValue;
struct ListValue {
  std::vector<std::string> items;
  std::vector<DictValue> dicts;
  ListValue&& Append(std::string item) { items.push_back(std::move(item)); return std::move(*this); }
  ListValue&& Append(const std::u16string& item) { return Append(UTF16ToUTF8(item)); }
  ListValue&& Append(DictValue item);
};
struct DictValue {
  std::map<std::string, std::string> text;
  std::map<std::string, int> numbers;
  std::map<std::string, ListValue> lists;
  DictValue&& Set(std::string_view key, std::string_view value) { text[std::string(key)] = value; return std::move(*this); }
  DictValue&& Set(std::string_view key, const char* value) { return Set(key, std::string_view(value)); }
  DictValue&& Set(std::string_view key, const std::u16string& value) { return Set(key, std::string_view(UTF16ToUTF8(value))); }
  DictValue&& Set(std::string_view key, int value) { numbers[std::string(key)] = value; return std::move(*this); }
  DictValue&& Set(std::string_view key, bool value) { return Set(key, value ? "true" : "false"); }
  DictValue&& Set(std::string_view key, ListValue value) { lists[std::string(key)] = std::move(value); return std::move(*this); }
};
inline ListValue&& ListValue::Append(DictValue item) { dicts.push_back(std::move(item)); return std::move(*this); }
}
''',
    'base/supports_user_data.h': r'''
#pragma once
#include <map>
#include <memory>
#include <string>
namespace base {
struct SupportsUserData {
  struct Data { virtual ~Data() = default; };
  std::map<std::string, std::unique_ptr<Data>> data;
  void SetUserData(const char* key, std::unique_ptr<Data> value) { data[key] = std::move(value); }
  Data* GetUserData(const char* key) { auto it = data.find(key); return it == data.end() ? nullptr : it->second.get(); }
  void RemoveUserData(const char* key) { data.erase(key); }
};
}
''',
    'base/task/sequenced_task_runner.h': r'''
#pragma once
#include <vector>
#include "base/functional/callback.h"
#include "base/location.h"
namespace base {
inline std::vector<OnceClosure> tasks;
struct SequencedTaskRunner {
  static SequencedTaskRunner* GetCurrentDefault() { static SequencedTaskRunner runner; return &runner; }
  void PostTask(int, OnceClosure task) { tasks.push_back(std::move(task)); }
  template <class T> void DeleteSoon(int, T* target) { tasks.push_back([target] { delete target; }); }
};
}
''',
    'base/time/time.h': '#pragma once\nnamespace base { struct Time { static Time Now() { return {}; } }; }\n',
    'url/origin.h': '#pragma once\n#include <string>\nnamespace url { struct Origin { std::string Serialize() const { return "https://shop.test"; } }; }\n',
    'content/public/browser/render_frame_host.h': r'''
#pragma once
#include "url/origin.h"
namespace content { struct RenderFrameHost { url::Origin GetLastCommittedOrigin() const { return {}; } }; }
''',
    'content/public/browser/web_contents.h': r'''
#pragma once
#include "base/memory/weak_ptr.h"
#include "base/supports_user_data.h"
#include "content/public/browser/render_frame_host.h"
namespace content {
class WebContents : public base::SupportsUserData {
 public:
  RenderFrameHost frame;
  RenderFrameHost* GetPrimaryMainFrame() { return &frame; }
  base::WeakPtr<WebContents> GetWeakPtr() { return weak.GetWeakPtr(); }
  base::WeakPtrFactory<WebContents> weak{this};
};
}
''',
    'chrome/browser/browser_process.h': r'''
#pragma once
#include <string>
struct BrowserProcess { std::string locale = "en"; const std::string& GetApplicationLocale() { return locale; } };
inline BrowserProcess process;
inline BrowserProcess* g_browser_process = &process;
''',
    'components/strings/grit/components_strings.h': r'''
#pragma once
#define IDS_AUTOFILL_UPDATE_ADDRESS_PROMPT_NEW_VALUES_SECTION_LABEL 1
#define IDS_AUTOFILL_UPDATE_ADDRESS_PROMPT_OLD_VALUES_SECTION_LABEL 2
''',
    'ui/base/l10n/l10n_util.h': '#pragma once\n#include <string>\nnamespace l10n_util { inline std::u16string GetStringUTF16(int id) { return id == 1 ? u"New" : u"Old"; } }\n',
    'chrome/browser/ui/autofill/autofill_bubble_base.h': r'''
#pragma once
#include <optional>
#include <string>
#include <vector>
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/time/time.h"
#include "content/public/browser/web_contents.h"
#define BUILDFLAG(x) 1
namespace autofill {
inline std::string log;
class AutofillBubbleBase {
 public:
  virtual ~AutofillBubbleBase() = default;
  virtual void Hide() = 0;
  virtual bool IsMouseHovered() const = 0;
};
struct AutofillProfile { std::string name; };
struct AutofillClient { enum class AddressPromptUserDecision { kAccepted, kDeclined, kNever }; };
using Decision = AutofillClient::AddressPromptUserDecision;
enum class PaymentsUiClosedReason { kAccepted, kCancelled, kClosed, kNotInteracted };
enum class PaymentsBubbleType { kLocalSave, kLocalCvcSave, kUploadSave };
enum class IbanBubbleType { kLocalSave };
enum class MandatoryReauthBubbleType { kOptIn };
enum FieldType { NAME_FULL, ADDRESS_HOME_ADDRESS, EMAIL_ADDRESS, PHONE_HOME, COMPANY };
enum class AddressUIComponentIconType { kNoIcon, kName, kAddress, kEmail, kPhone };
inline AddressUIComponentIconType GetAddressUIComponentIconTypeForFieldType(FieldType type) {
  switch (type) {
    case NAME_FULL: return AddressUIComponentIconType::kName;
    case ADDRESS_HOME_ADDRESS: return AddressUIComponentIconType::kAddress;
    case EMAIL_ADDRESS: return AddressUIComponentIconType::kEmail;
    case PHONE_HOME: return AddressUIComponentIconType::kPhone;
    default: return AddressUIComponentIconType::kNoIcon;
  }
}
struct ProfileValueDifference { FieldType type; std::u16string first_value; std::u16string second_value; };
inline std::vector<ProfileValueDifference> difference;
inline std::vector<ProfileValueDifference> GetProfileDifferenceForUi(const AutofillProfile&, const AutofillProfile&, const std::string&) { return difference; }
inline std::u16string GetProfileDescription(const AutofillProfile&, const std::string&, bool with_address) { return with_address ? u"Sam, 1 Road" : u"Sam"; }
struct CreditCard {
  bool expired = false;
  std::u16string CardNameAndLastFourDigits(const std::u16string&, int) const { return u"Visa 1234"; }
  bool IsExpired(base::Time) const { return expired; }
  std::u16string AbbreviatedExpirationDateForDisplay(bool) const { return u"12/30"; }
};
inline void Decide(Decision decision, const std::optional<AutofillProfile>& profile) {
  log += decision == Decision::kAccepted ? "accepted" : decision == Decision::kDeclined ? "declined" : "never";
  log += ":" + (profile ? profile->name : std::string("none")) + " ";
}
struct SaveAddressBubbleController {
  AutofillProfile profile{"sam"};
  std::u16string GetWindowTitle() const { return u"Save address?"; }
  std::u16string GetBodyText() const { return u"Body"; }
  std::u16string GetAddressSummary() const { return u"Sam\n\n1 Road"; }
  std::u16string GetProfileEmail() const { return u"sam@shop.test"; }
  std::u16string GetProfilePhone() const { return u""; }
  std::u16string GetOkButtonLabel() const { return u"Save"; }
  std::u16string GetNegativeButtonLabel() const { return u"No thanks"; }
  std::u16string GetFooterMessage() const { return u"Footer"; }
  const AutofillProfile& GetAutofillProfile() const { return profile; }
  Decision GetCancelCallbackValue() const { return Decision::kNever; }
  void OnUserDecision(Decision decision, std::optional<AutofillProfile> chosen) { Decide(decision, chosen); }
  void OnBubbleClosed() { log += "closed "; }
};
struct UpdateAddressBubbleController {
  AutofillProfile next{"new"}, original{"old"};
  std::u16string GetWindowTitle(bool adds) const { return adds ? u"Add?" : u"Update?"; }
  std::u16string GetPositiveButtonText(bool) const { return u"Update"; }
  std::u16string GetNegativeButtonText(bool) const { return u"No"; }
  std::u16string GetFooterMessage() const { return u""; }
  const AutofillProfile& GetProfileToSave() const { return next; }
  const AutofillProfile& GetOriginalProfile() const { return original; }
  void OnUserDecision(Decision decision, std::optional<AutofillProfile> chosen) { Decide(decision, chosen); }
  void OnBubbleClosed() { log += "closed "; }
};
struct SaveCardBubbleController {
  PaymentsBubbleType type = PaymentsBubbleType::kLocalSave;
  CreditCard card;
  struct Extra {};
  PaymentsBubbleType GetPaymentsBubbleType() const { return type; }
  const CreditCard& GetCard() const { return card; }
  std::u16string GetWindowTitle() const { return u"Save card?"; }
  std::u16string GetExplanatoryMessage() const { return u""; }
  std::u16string GetAcceptButtonText() const { return u"Save"; }
  std::u16string GetDeclineButtonText() const { return u"No"; }
  void OnSaveButton(Extra) { log += "saved "; }
  base::OnceCallback<void(PaymentsUiClosedReason)> GetOnBubbleClosedCallback() {
    return [](PaymentsUiClosedReason reason) {
      log += "reason" + std::to_string(static_cast<int>(reason)) + " ";
    };
  }
};
template <int> struct Skippable {
  AutofillBubbleBase* view = nullptr;
  static Skippable* FromWebContents(content::WebContents*) { static Skippable controller; return &controller; }
  AutofillBubbleBase* GetPaymentBubbleView() { return view; }
  AutofillBubbleBase* GetOfferNotificationBubbleView() { return view; }
  AutofillBubbleBase* GetBubbleView() { return view; }
  void OnBubbleClosed(PaymentsUiClosedReason = PaymentsUiClosedReason::kNotInteracted) { log += "skipped "; view = nullptr; }
};
using SaveCardBubbleControllerImpl = Skippable<0>;
using IbanBubbleControllerImpl = Skippable<1>;
using OfferNotificationBubbleControllerImpl = Skippable<2>;
using AddressBubblesController = Skippable<3>;
}
''',
    'chrome/browser/ui/autofill/autofill_bubble_handler.h': r'''
#pragma once
#include <memory>
#include "chrome/browser/ui/autofill/autofill_bubble_base.h"
namespace autofill {
class IbanBubbleController;
class OfferNotificationBubbleController;
class AutofillAiImportDataController;
class FilledCardInformationBubbleController;
class VirtualCardEnrollBubbleController;
class MandatoryReauthBubbleController;
class OmniboxAutofillBubbleController;
class PaymentsChurnedUsersBubbleController;
class WalletReminderNoticeBubbleController;
class AutofillBubbleHandler {
 public:
  using View = AutofillBubbleBase*;
  using Page = content::WebContents*;
  virtual ~AutofillBubbleHandler() = default;
  virtual View ShowSaveCreditCardBubble(Page, SaveCardBubbleController*, bool) = 0;
  virtual View ShowIbanBubble(Page, IbanBubbleController*, bool, IbanBubbleType) = 0;
  virtual View ShowOfferNotificationBubble(Page, OfferNotificationBubbleController*, bool) = 0;
  virtual View ShowSaveAutofillAiDataBubble(Page, AutofillAiImportDataController*) = 0;
  virtual View ShowAutofillAiLocalSaveNotification(Page, AutofillAiImportDataController*) = 0;
  virtual View ShowSaveAddressProfileBubble(Page, std::unique_ptr<SaveAddressBubbleController>, bool) = 0;
  virtual View ShowAddressSignInPromo(Page, const AutofillProfile&) = 0;
  virtual View ShowUpdateAddressProfileBubble(Page, std::unique_ptr<UpdateAddressBubbleController>, bool) = 0;
  virtual View ShowFilledCardInformationBubble(Page, FilledCardInformationBubbleController*, bool) = 0;
  virtual View ShowVirtualCardEnrollBubble(Page, VirtualCardEnrollBubbleController*, bool) = 0;
  virtual View ShowVirtualCardEnrollConfirmationBubble(Page, VirtualCardEnrollBubbleController*) = 0;
  virtual View ShowMandatoryReauthBubble(Page, MandatoryReauthBubbleController*, bool, MandatoryReauthBubbleType) = 0;
  virtual View ShowSaveCardConfirmationBubble(Page, SaveCardBubbleController*) = 0;
  virtual View ShowSaveIbanConfirmationBubble(Page, IbanBubbleController*) = 0;
  virtual View ShowOmniboxAutofillBubble(Page, OmniboxAutofillBubbleController*) = 0;
  virtual View ShowPaymentsChurnedUsersBubble(Page, PaymentsChurnedUsersBubbleController*, bool) = 0;
  virtual View ShowPaymentsChurnedUsersConfirmationBubble(Page, PaymentsChurnedUsersBubbleController*) = 0;
  virtual View ShowWalletReminderNoticeBubble(Page, WalletReminderNoticeBubbleController*, bool) = 0;
};
}
''',
}

MAIN = r'''
#include "chrome/browser/ardia/ac_autofill_prompts.h"
#include <cassert>
#include <utility>
#include "base/task/sequenced_task_runner.h"
#include "chrome/browser/ui/autofill/autofill_bubble_handler.h"

using namespace autofill;
using Lines = std::vector<std::string>;
std::vector<base::DictValue> told;
std::string Log() { return std::exchange(autofill::log, ""); }
void RunTasks() {
  while (!base::tasks.empty()) {
    auto tasks = std::exchange(base::tasks, {});
    for (auto& task : tasks) task();
  }
}

int main() {
  bool ours = true;
  auto tab = std::make_unique<content::WebContents>();
  content::WebContents* page = tab.get();
  ardia::AutofillPromptHost host;
  host.shows = [&](content::WebContents*) { return ours; };
  host.tell = [](content::WebContents*, base::DictValue prompt) { told.push_back(std::move(prompt)); };
  ardia::InstallAutofillPrompts(std::move(host));
  AutofillBubbleHandler& bubbles = ardia::AutofillPromptBubbles();
  assert(&bubbles == &ardia::AutofillPromptBubbles());

  auto save = [&] { return bubbles.ShowSaveAddressProfileBubble(page, std::make_unique<SaveAddressBubbleController>(), false); };
  assert(!ardia::OpenAutofillPrompt(page) && !ardia::OpenAutofillPrompt(nullptr));
  save();
  assert(told.empty());
  RunTasks();
  assert(told.size() == 1 && told[0].text["kind"] == "saveAddress" && told[0].text["origin"] == "https://shop.test");
  assert((told[0].lists["lines"].items == Lines{"Sam", "1 Road", "sam@shop.test"}));
  const int first = told[0].numbers["id"];
  assert(ardia::OpenAutofillPrompt(page)->numbers["id"] == first);
  ardia::ResolveAutofillPrompt(page, first + 1, "accept");
  ardia::ResolveAutofillPrompt(page, first, "unknown");
  ardia::ResolveAutofillPrompt(nullptr, first, "accept");
  assert(Log().empty() && told.size() == 1);
  ardia::ResolveAutofillPrompt(page, first, "accept");
  assert(Log() == "accepted:sam closed ");
  assert(told.size() == 2 && told[1].numbers["id"] == first && told[1].text["closed"] == "true");
  assert(!ardia::OpenAutofillPrompt(page));
  ardia::ResolveAutofillPrompt(page, first, "accept");
  RunTasks();
  assert(Log().empty() && told.size() == 2);

  auto answer = [&](const char* action) {
    RunTasks();
    const int id = ardia::OpenAutofillPrompt(page)->numbers["id"];
    ardia::ResolveAutofillPrompt(page, id, action);
    RunTasks();
    return Log();
  };
  save();
  assert(answer("decline") == "never:none closed ");
  save();
  assert(answer("dismiss") == "closed ");

  save()->Hide();
  assert(Log() == "closed ");
  told.clear();
  RunTasks();
  assert(told.empty());

  AutofillBubbleBase* replaced = save();
  RunTasks();
  save();
  RunTasks();
  const int newer = ardia::OpenAutofillPrompt(page)->numbers["id"];
  replaced->Hide();
  assert(ardia::OpenAutofillPrompt(page)->numbers["id"] == newer);
  assert(answer("dismiss") == "closed closed ");

  auto update = [&] { bubbles.ShowUpdateAddressProfileBubble(page, std::make_unique<UpdateAddressBubbleController>(), false); };
  difference = {{NAME_FULL, u"Sam B", u"Sam"}, {EMAIL_ADDRESS, u"b@shop.test", u""}};
  update();
  RunTasks();
  base::DictValue change = std::move(*ardia::OpenAutofillPrompt(page));
  assert(change.text["title"] == "Update?" && change.text["message"] == "Sam, 1 Road");
  assert(change.text["newLabel"] == "New" && change.text["oldLabel"] == "Old");
  assert(change.lists["changes"].dicts.size() == 2);
  assert(change.lists["changes"].dicts[0].text["field"] == "name" && change.lists["changes"].dicts[0].text["from"] == "Sam");
  assert(answer("accept") == "accepted:new closed ");
  difference = {{ADDRESS_HOME_ADDRESS, u"2 Road", u""}};
  update();
  RunTasks();
  change = std::move(*ardia::OpenAutofillPrompt(page));
  assert(change.text["title"] == "Add?" && change.text["message"] == "Sam" && change.text["newLabel"].empty());
  assert(answer("decline") == "declined:none closed ");

  SaveCardBubbleController card;
  auto offer = [&] { return bubbles.ShowSaveCreditCardBubble(page, &card, false); };
  offer();
  RunTasks();
  assert(ardia::OpenAutofillPrompt(page)->lists["lines"].items == Lines{"Visa 1234 * 12/30"});
  assert(answer("accept") == "saved reason0 ");
  offer();
  assert(answer("decline") == "reason1 ");
  offer();
  assert(answer("dismiss") == "reason2 ");
  offer()->Hide();
  assert(Log() == "reason3 ");
  RunTasks();
  card.type = PaymentsBubbleType::kUploadSave;
  SaveCardBubbleControllerImpl::FromWebContents(page)->view = offer();
  IbanBubbleControllerImpl::FromWebContents(page)->view = bubbles.ShowIbanBubble(page, nullptr, false, IbanBubbleType::kLocalSave);
  OfferNotificationBubbleControllerImpl::FromWebContents(page)->view = bubbles.ShowOfferNotificationBubble(page, nullptr, false);
  AddressBubblesController::FromWebContents(page)->view = bubbles.ShowAddressSignInPromo(page, AutofillProfile());
  offer()->Hide();
  assert(!ardia::OpenAutofillPrompt(page));
  RunTasks();
  assert(Log() == "skipped skipped skipped skipped ");

  told.clear();
  AutofillBubbleBase* unseen = save();
  ours = false;
  RunTasks();
  unseen->Hide();
  RunTasks();
  assert(told.empty());
  ours = true;
  AutofillBubbleBase* orphan = save();
  tab.reset();
  orphan->Hide();
  RunTasks();
  assert(told.empty());
}
'''


class AutofillPromptTests(unittest.TestCase):
    def test_every_answer_and_close_reaches_chromium_once(self):
        with tempfile.TemporaryDirectory(prefix='ardia-autofill-prompts-') as scratch:
            root = pathlib.Path(scratch)
            stubs = dict(STUBS)
            for name in re.findall(r'#include "((?:chrome/browser/ui|components)/[^"]*autofill[^"]*)"', CORE.read_text()):
                stubs.setdefault(name, '#pragma once\n#include "chrome/browser/ui/autofill/autofill_bubble_base.h"\n')
            for name, content in stubs.items():
                path = root / 'stubs' / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            (root / 'main.cc').write_text(MAIN)
            built = subprocess.run(
                [os.environ.get('CXX', 'c++'), '-std=c++20', '-Wall', '-Wextra', '-Werror', '-fsanitize=address,undefined',
                 '-I', str(root / 'stubs'), '-I', str(SOURCE), str(CORE), str(root / 'main.cc'), '-o', str(root / 'prompts')],
                capture_output=True, text=True, timeout=120)
            self.assertEqual(built.returncode, 0, built.stderr)
            ran = subprocess.run([str(root / 'prompts')], capture_output=True, text=True, timeout=30)
            self.assertEqual(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
