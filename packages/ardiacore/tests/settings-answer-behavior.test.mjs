import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const at = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const patch = at("../../../engine/patches/chromium-settings-answer-only-open-pages.patch");
const original = { cards: at("fixtures/settings-answer/cards.txt"), passwords: at("fixtures/settings-answer/passwords.txt") };

const hunks = patch.split(/^@@ .*\n/m).slice(1).map((text) => text.split(/^--- a\//m)[0].split("\n").filter((line) => /^[ +-]/.test(line) && !/^.\s*\/\//.test(line)));

function applied(source) {
  let count = 0;
  for (const hunk of hunks) {
    let [from, to] = [0, hunk.length];
    const first = hunk.findIndex((line) => line[0] !== " ");
    const last = hunk.findLastIndex((line) => line[0] !== " ");
    const side = (drop) => hunk.slice(from, to).filter((line) => line[0] !== drop).map((line) => `${line.slice(1)}\n`).join("");
    while (!source.includes(side("+")) && (from < first || to > last + 1)) {
      if (from < first) from += 1;
      if (to > last + 1) to -= 1;
    }
    const before = side("+");
    if (!before.trim() || source.split(before).length !== 2) continue;
    source = source.replace(before, () => side("-"));
    count += 1;
  }
  return { source, count };
}

const shared = `
  #include <cstdio>
  #include <cstdlib>
  #include <functional>
  #include <memory>
  #include <optional>
  #include <string>
  #include <tuple>
  #include <utility>
  #include <vector>
  #define CHECK(condition) if (!(condition)) { printf("crash"); fflush(stdout); _Exit(0); }
  namespace base {
  struct UserMetricsAction { explicit UserMetricsAction(const char*) {} };
  inline void RecordAction(UserMetricsAction) {}
  inline std::string StrCat(std::initializer_list<std::string> parts) { std::string all; for (auto& part : parts) all += part; return all; }
  }
`;

const cards = (source, closed) => `${shared}
  namespace content { struct WebContents {}; }
  struct Card {};
  namespace autofill {
  struct PaymentsDataManager { Card card; Card* GetCreditCardByGUID(int) { return &card; } };
  struct PersonalDataManager { PaymentsDataManager payments; PaymentsDataManager& payments_data_manager() { return payments; } };
  struct ContentAutofillClient {
    PersonalDataManager data;
    PersonalDataManager& GetPersonalDataManager() { return data; }
    static ContentAutofillClient* FromWebContents(content::WebContents* page) { static ContentAutofillClient client; return page ? &client : nullptr; }
  };
  }
  using autofill::PaymentsDataManager;
  struct AutofillPrivateEventRouterFactory { static void GetForProfile(void*) {} };
  enum class MandatoryReauthAuthenticationFlowEvent { kFlowFailed, kFlowSucceeded };
  void LogMandatoryReauthSettingsPageEditCardEvent(MandatoryReauthAuthenticationFlowEvent) {}
  const char kErrorPaymentMethodUnavailable[] = "no card", kErrorAutofillClientUnavailable[] = "no page";
  namespace autofill_util { std::string CreditCardToCreditCardEntry(Card&, PaymentsDataManager&, bool) { return "revealed"; } }
  namespace autofill_private { struct GetLocalCard {
    struct Params { int guid; static std::optional<Params> Create(int) { return Params{1}; } };
    struct Results { static std::string Create(std::string value) { return value; } };
  }; }
  struct AutofillPrivateExtensionFunction {
    content::WebContents* page = nullptr;
    void* browser_context() { return this; }
    content::WebContents* GetSenderWebContents() { return page; }
    int args() { return 0; }
    std::string NoArguments() { return "refused"; }
    std::string ArgumentList(std::string value) { return value; }
    std::string Error(std::string value) { return "error: " + value; }
    void Respond(std::string value) { printf("%s", value.c_str()); }
    autofill::ContentAutofillClient* autofill_client();
    PaymentsDataManager* payments_data_manager();
  };
  struct AutofillPrivateGetLocalCardFunction : AutofillPrivateExtensionFunction {
    void OnReauthFinished(bool can_retrieve);
    void ReturnCreditCard();
  };
  ${source}
  int main() {
    content::WebContents page;
    AutofillPrivateGetLocalCardFunction call;
    call.page = ${closed ? "nullptr" : "&page"};
    call.OnReauthFinished(true);
  }
`;

const passwords = (source, scenario) => `${shared}
  #define BUILDFLAG(flag) flag
  #define IS_MAC 1
  #define IS_WIN 0
  #define IS_CHROMEOS 0
  namespace base {
  template <typename Signature> struct OnceCallback;
  template <typename Result, typename... Args> struct OnceCallback<Result(Args...)> {
    std::function<Result(Args...)> run;
    std::shared_ptr<bool> live;
    explicit operator bool() const { return !!run; }
    Result Run(Args... args) && {
      auto once = std::move(run);
      run = nullptr;
      if (live && !*live) return Result();
      return once(args...);
    }
    template <typename Next> OnceCallback<void(Args...)> Then(Next next) && {
      auto first = std::make_shared<OnceCallback>(std::move(*this));
      auto second = std::make_shared<Next>(std::move(next));
      return {[=](Args... args) { auto value = std::move(*first).Run(args...); std::move(*second).Run(value); }, nullptr};
    }
  };
  template <typename T> struct WeakPtr { T* object; std::shared_ptr<bool> live; };
  template <typename T> struct WeakPtrFactory {
    T* object;
    std::shared_ptr<bool> live = std::make_shared<bool>(true);
    explicit WeakPtrFactory(T* o) : object(o) {}
    ~WeakPtrFactory() { *live = false; }
    WeakPtr<T> GetWeakPtr() { return {object, live}; }
  };
  template <typename T> OnceCallback<void(bool)> BindOnce(void (T::*method)(bool), WeakPtr<T> weak) {
    return {[=](bool value) { (weak.object->*method)(value); }, weak.live};
  }
  template <typename T, typename Bound> OnceCallback<void(bool)> BindOnce(void (T::*method)(Bound, bool), WeakPtr<T> weak, Bound bound) {
    auto held = std::make_shared<Bound>(std::move(bound));
    return {[=](bool value) { (weak.object->*method)(std::move(*held), value); }, weak.live};
  }
  template <typename F, typename Bound> OnceCallback<bool(bool)> BindOnce(F f, Bound bound) {
    auto held = std::make_shared<Bound>(std::move(bound));
    return {[=](bool value) { return f(std::move(*held), value); }, nullptr};
  }
  struct TimeDelta {};
  inline TimeDelta Seconds(int) { return {}; }
  }
  enum { IDS_PASSWORDS_PAGE_DELETE_ALL_DATA_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX, IDS_PASSWORD_MANAGER_BRAND_NAME };
  namespace l10n_util {
  inline std::u16string GetStringUTF16(int) { return {}; }
  inline std::u16string GetStringFUTF16(int, std::u16string) { return {}; }
  }
  namespace password_manager {
  enum class IsAccountStore : bool {};
  namespace metrics_util {
  enum class PasswordManagerCredentialRemovalReason { kDeleteAllPasswordManagerData };
  template <typename C> C TimeCallbackMediumTimes(C callback, const char*) { return callback; }
  }
  }
  void AddPasswordRemovalReason(void*, password_manager::IsAccountStore, password_manager::metrics_util::PasswordManagerCredentialRemovalReason) {}
  using AuthResultCallback = base::OnceCallback<void(bool)>;
  int deleted = 0, prompts = 0;
  struct DeviceAuthenticator;
  DeviceAuthenticator* asking = nullptr;
  struct DeviceAuthenticator {
    AuthResultCallback callback;
    ~DeviceAuthenticator() { if (asking == this) asking = nullptr; }
    void AuthenticateWithMessage(const std::u16string&, AuthResultCallback done) { prompts++; callback = std::move(done); asking = this; }
    void Cancel() { if (callback) { asking = nullptr; auto done = std::move(callback); callback.run = nullptr; std::move(done).Run(false); } }
  };
  void Answer(bool yes) { if (asking) { auto done = std::move(asking->callback); asking->callback.run = nullptr; asking = nullptr; std::move(done).Run(yes); } }
  struct PasswordsPrivateDelegateImpl {
    std::unique_ptr<DeviceAuthenticator> device_authenticator_;
    struct { void DeleteAllData(AuthResultCallback done) { deleted++; std::move(done).Run(true); } } saved_passwords_presenter_;
    struct { void OnUserReauthenticationResult(bool) {} } auth_timeout_handler_;
    void* prefs_ = nullptr;
    std::unique_ptr<DeviceAuthenticator> GetDeviceAuthenticator(base::TimeDelta) { return std::make_unique<DeviceAuthenticator>(); }
    void DeleteAllPasswordManagerData(AuthResultCallback);
    void OnDeleteAllDataAuthResult(AuthResultCallback, bool);
    void OnReauthCompleted(bool);
    void CancelAuthentication();
    void AuthenticateUser(base::TimeDelta, const std::u16string&, AuthResultCallback);
    base::WeakPtrFactory<PasswordsPrivateDelegateImpl> weak_ptr_factory_{this};
  };
  struct PasswordManagerUI {
    std::shared_ptr<PasswordsPrivateDelegateImpl> passwords_private_delegate_;
    explicit PasswordManagerUI(std::shared_ptr<PasswordsPrivateDelegateImpl> delegate) : passwords_private_delegate_(std::move(delegate)) {}
    ~PasswordManagerUI();
  };
  ${source}
  int main() {
    auto delegate = std::make_shared<PasswordsPrivateDelegateImpl>();
    auto asks = std::make_unique<PasswordManagerUI>(delegate), other = std::make_unique<PasswordManagerUI>(delegate);
    delegate.reset();
    std::string told;
    auto ask = [&] { asks->passwords_private_delegate_->DeleteAllPasswordManagerData({[&](bool done) { told += done ? "yes " : "no "; }, nullptr}); };
    ask();
    ${scenario}
    printf("deleted=%d prompts=%d told=%s", deleted, prompts, told.c_str());
  }
`;

function run(source) {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-settings-answer-"));
  try {
    const binary = join(scratch, "answer");
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-w", "-x", "c++", "-", "-o", binary], { input: source, timeout: 60_000 });
    return spawnSync(binary, { encoding: "utf8", timeout: 30_000 }).stdout.trim();
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

const patched = { cards: applied(original.cards), passwords: applied(original.passwords) };

test("the patch changes the pinned Chromium functions", () => {
  assert.equal(patched.cards.count, 2, "the client lookup and the card answer");
  assert.equal(patched.passwords.count, 2, "the cancel function and the closing page");
});

test("a yes for a card page that closed reveals nothing and doesn't crash", () => {
  assert.equal(run(cards(patched.cards.source, true)), "error: no page");
  assert.equal(run(cards(patched.cards.source, false)), "revealed", "an open page still gets its card");
  assert.equal(run(cards(original.cards, true)), "crash", "Chromium's own code ends the browser");
});

test("a yes for a closed password page deletes nothing while another password page is open", () => {
  const closeThenYes = "asks.reset(); Answer(true);";
  assert.equal(run(passwords(patched.passwords.source, closeThenYes)), "deleted=0 prompts=1 told=no");
  assert.equal(run(passwords(original.passwords, closeThenYes)), "deleted=1 prompts=1 told=yes", "Chromium's own code deletes everything");
  assert.equal(run(passwords(patched.passwords.source, "Answer(true);")), "deleted=1 prompts=1 told=yes", "an open page still works");
});

test("closing another password page ends the prompt with a no, and the person can ask again", () => {
  assert.equal(run(passwords(patched.passwords.source, "other.reset(); Answer(true); ask(); Answer(true);")), "deleted=1 prompts=2 told=no yes");
});
