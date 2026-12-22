#include <cstdio>

#include "ardia/linux/ac_linux_credentials.h"
#include "base/json/json_reader.h"
#include "chrome/browser/ardia/ac_known_args.h"
#include "chrome/browser/ardia/public/ac_engine.h"
#include "fake_chromium.h"

extern "C" {
void ac_passwords_add(const char*, const char*, ac_engine_reply_t, void*);
void ac_passwords_update(const char*, const char*, ac_engine_reply_t, void*);
}

namespace {

namespace host = ardia::linux_credentials;
using host::Arg;
using Row = extensions::PasswordsPrivateDelegate::Row;

const std::string kOld = "old \"q\" secret";
const std::string kNew = "new \"q\" \\ secret";
constexpr char kOk[] = R"({"ok":true})";
constexpr char kUnknown[] = R"({"error":"unknown argument"})";
constexpr char kNothing[] = R"({"error":"newPassword or newUsername required"})";

int failures = 0;

void Expect(const std::string& what, bool passed) {
  std::printf("%s %s\n", passed ? "ok" : "FAILED", what.c_str());
  failures += !passed;
}

struct Store {
  Profile profile;
  std::vector<std::string> answers;

  Store() {
    fake_browser_process.manager.profile = &profile;
    profile.passwords->rows[1] = {"https://a.test", "pat", kOld};
    ardia::unlocks = 0;
  }
  const std::map<int, Row>& rows() const { return profile.passwords->rows; }

  void Ask(ac_engine_call_t service, const std::string& args) {
    service("/profile", args.c_str(), [](void* to, const char* json) { static_cast<Store*>(to)->answers.push_back(json); }, this);
    base::SequencedTaskRunner::GetCurrentDefault()->RunAll();
  }
  bool Holds(const std::string& username, const std::string& password) const {
    return answers == std::vector<std::string>{kOk} && rows().size() == 1 && rows().at(1).username == username && rows().at(1).password == password;
  }
  bool Untouched(const char* answer) const {
    return answers == std::vector<std::string>{answer} && rows().size() == 1 && rows().at(1).username == "pat" && rows().at(1).password == kOld &&
           profile.passwords->changes == 0 && ardia::unlocks == 0;
  }
};

std::string FromLinux(const char* method, const char* service, std::vector<Arg> values) {
  values.insert(values.begin(), Arg::String(""));
  const host::Plan plan = host::PlanInvoke(method, values);
  Expect(std::string("the Linux host sends ") + method + " to " + service, plan.ok() && plan.service == service);
  return std::string(plan.args.value());
}

std::string LinuxEdit(Arg new_username, Arg new_password) {
  return FromLinux("ArdiaPasswords.update", "ac_passwords_update",
                   {Arg::String("https://a.test"), Arg::String("pat"), std::move(new_username), std::move(new_password)});
}

Store Edited(const std::string& args) {
  Store store;
  store.Ask(&ac_passwords_update, args);
  return store;
}

std::string Edit(const std::string& more) { return R"({"origin":"https://a.test","username":"pat")" + more + "}"; }

}

int main() {
  const std::string changed = LinuxEdit(Arg::Null(), Arg::String(kNew));
  Expect("its text carries the password only as newPasswordHex",
         changed.find("newPasswordHex") != std::string::npos && changed.find("secret") == std::string::npos);
  Expect("Linux: a changed password is read back changed", Edited(changed).Holds("pat", kNew));
  Expect("Linux: a rename with only newUsername", Edited(LinuxEdit(Arg::String("sam"), Arg::Null())).Holds("sam", kOld));
  Expect("Linux: a rename to no username", Edited(LinuxEdit(Arg::String(""), Arg::Null())).Holds("", kOld));
  Expect("Linux: both at once", Edited(LinuxEdit(Arg::String("sam"), Arg::String(kNew))).Holds("sam", kNew));
  Expect("Linux: the password it already has", Edited(LinuxEdit(Arg::Null(), Arg::String(kOld))).Holds("pat", kOld));
  Expect("Linux: the username it already has", Edited(LinuxEdit(Arg::String("pat"), Arg::Null())).Holds("pat", kOld));
  Expect("Linux: nothing to change is an error", Edited(LinuxEdit(Arg::Null(), Arg::Null())).Untouched(kNothing));
  std::string misnamed = changed;
  misnamed.replace(misnamed.find("newPasswordHex"), 14, "passwordHex");
  Expect("Linux: the same text with an unknown name is an error", Edited(misnamed).Untouched(kUnknown));

  Expect("app: newPassword is read back changed", Edited(Edit(R"(,"newPassword":"new \"q\" \\ secret")")).Holds("pat", kNew));
  Expect("app: password is not a name an edit knows", Edited(Edit(R"(,"password":"new")")).Untouched(kUnknown));
  Expect("app: an unknown name beside a known one", Edited(Edit(R"(,"newPassword":"new","note":"x")")).Untouched(kUnknown));
  Expect("app: the hex form of a name that isn't secret", Edited(Edit(R"(,"newPassword":"new","usernameHex":"70")")).Untouched(kUnknown));
  Expect("app: nothing to change", Edited(Edit("")).Untouched(kNothing));
  Expect("app: a new password that is not text", Edited(Edit(R"(,"newPassword":5)")).Untouched(kNothing));
  Expect("app: broken hex", Edited(Edit(R"(,"newPasswordHex":"abc")")).Untouched(R"({"error":"bad arguments"})"));
  Expect("a private profile's mark still gets its own answer",
         Edited(Edit(R"(,"newPassword":"new","offTheRecord":true)")).Untouched(R"({"error":"no engine data for a private profile"})"));

  Store added;
  added.Ask(&ac_passwords_add, FromLinux("ArdiaPasswords.save", "ac_passwords_add",
                                         {Arg::String("https://b.test"), Arg::String("sam"), Arg::String(kNew)}));
  Expect("Linux: a login is still added", added.answers == std::vector<std::string>{kOk} && added.rows().size() == 2 &&
                                              added.rows().at(2).username == "sam" && added.rows().at(2).password == kNew);
  Store misspelt;
  misspelt.Ask(&ac_passwords_add, R"({"origin":"https://b.test","user":"sam","password":"new"})");
  Expect("app: a misspelt username when adding", misspelt.Untouched(kUnknown));

  const auto known = [](const char* json, std::vector<std::string_view> names, std::vector<std::string_view> secrets) {
    return ardia::HasOnly(base::JSONReader::Read(json)->GetDict(), names, secrets);
  };
  const std::string card = FromLinux("ArdiaAutofill.saveCard", "ac_autofill_save_card",
                                     {Arg::Object({{"name", Arg::String("Pat")}, {"expMonth", Arg::Number(4)}, {"expYear", Arg::Number(2031)}}),
                                      Arg::String("4111111111111111")});
  Expect("Linux: a card's text has only known names", known(card.c_str(), {"card"}, {"number"}));
  Expect("Linux: and so has the card in it", ardia::HasOnly(*base::JSONReader::Read(card)->GetDict().FindDict("card"), {"id", "name", "expMonth", "expYear"}));
  Expect("the mark of a private profile is known everywhere", known(R"({"offTheRecord":true})", {}, {}));
  Expect("Hex alone is unknown", !known(R"({"Hex":""})", {"card"}, {"number"}));

  std::puts(failures ? "passwords update scenarios failed" : "passwords update scenarios passed");
  return failures != 0;
}
