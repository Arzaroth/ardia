import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const patch = readFileSync(new URL("../../../engine/patches/chromium-mac-password-prompt-on-worker.patch", import.meta.url), "utf8");
const after = patch.slice(patch.indexOf("\n--- a/")).split("\n").filter((line) => /^[ +](?!\+\+ )/.test(line)).map((line) => line.slice(1)).join("\n");
const prompts = after.match(/namespace \{\n\nstruct PasswordPrompt \{[^]+?\n\}  \/\/ namespace/)[0];
const ask = after.match(/void AuthenticatorMac::AuthenticateUserWithNonBiometrics\([^]+?\n\}/)[0];
const start = after.match(/void DeviceAuthenticatorMac::AuthenticateWithNonBiometricsAsync\([^]+?\n\}/)[0];
const cancel = after.match(/void DeviceAuthenticatorMac::Cancel\(\) \{\n[^]+?  if \(callback_\) \{/)[0];

const program = (parts) => `
  #include <cstdio>
  #include <cstdlib>
  #include <deque>
  #include <functional>
  #include <memory>
  #include <optional>
  #include <string>
  #include <tuple>
  #include <utility>
  #include <vector>
  #define FROM_HERE 0
  #define IDS_PASSWORDS_AUTHENTICATION_PROMPT_PREFIX 0
  using Live = std::shared_ptr<bool>;
  namespace base {
  template <typename T> struct OnceCallback;
  template <> struct OnceCallback<void(bool)> {
    std::function<void(bool)> run;
    Live live;
    explicit operator bool() const { return !!run; }
    bool IsCancelled() const { return live && !*live; }
    void Run(bool value) && { auto once = std::move(run); run = nullptr; if (!IsCancelled()) once(value); }
  };
  template <typename T> struct WeakPtr { T* object; Live live; };
  template <typename T> struct WeakPtrFactory {
    T* object;
    Live live = std::make_shared<bool>(true);
    explicit WeakPtrFactory(T* o) : object(o) {}
    ~WeakPtrFactory() { *live = false; }
    WeakPtr<T> GetWeakPtr() { return {object, live}; }
    void InvalidateWeakPtrs() { *live = false; live = std::make_shared<bool>(true); }
  };
  template <typename T> OnceCallback<void(bool)> BindOnce(void (T::*method)(bool), WeakPtr<T> weak) {
    return {[=](bool value) { (weak.object->*method)(value); }, weak.live};
  }
  inline std::function<void(bool)> BindOnce(void (*f)(OnceCallback<void(bool)>, bool), OnceCallback<void(bool)> callback) {
    auto held = std::make_shared<OnceCallback<void(bool)>>(std::move(callback));
    return [=](bool value) { f(std::move(*held), value); };
  }
  inline std::function<bool()> BindOnce(bool (*f)(std::u16string), std::u16string text) { return [=] { return f(text); }; }
  template <typename T> struct circular_deque : std::deque<T> {
    void emplace_back(const std::u16string& m, OnceCallback<void(bool)> c) { this->push_back(T{m, std::move(c)}); }
  };
  template <typename T> struct NoDestructor { T value; T& operator*() { return value; } };
  struct MayBlock {};
  enum class TaskPriority { USER_BLOCKING };
  enum class TaskShutdownBehavior { CONTINUE_ON_SHUTDOWN };
  struct Traits { MayBlock a; TaskPriority b; TaskShutdownBehavior c; };
  struct ThreadPool {
    static inline std::function<void(bool)> reply;
    static inline char16_t shown = 0;
    static void PostTaskAndReplyWithResult(int, Traits, std::function<bool()> work, std::function<void(bool)> done);
  };
  }
  void Fail(const char* why);
  namespace password_manager_util_mac {
  bool AuthenticateUser(std::u16string text) { base::ThreadPool::shown = text[0]; return true; }
  }
  void base::ThreadPool::PostTaskAndReplyWithResult(int, Traits, std::function<bool()> work, std::function<void(bool)> done) {
    if (reply) Fail("two prompts at once");
    work();
    reply = std::move(done);
  }
  namespace l10n_util { inline std::u16string GetStringFUTF16(int, const std::u16string& text) { return text; } }
  struct AuthenticatorMac { void AuthenticateUserWithNonBiometrics(const std::u16string&, base::OnceCallback<void(bool)>); };
  ${parts.prompts}
  ${parts.ask}
  struct DeviceAuthenticatorMac {
    base::OnceCallback<void(bool)> callback_;
    void* touch_id_auth_context_ = nullptr;
    std::unique_ptr<AuthenticatorMac> authenticator_ = std::make_unique<AuthenticatorMac>();
    base::WeakPtrFactory<DeviceAuthenticatorMac> weak_ptr_factory_{this};
    void Cancel();
    void AuthenticateWithNonBiometricsAsync(const std::u16string& message);
    void OnAuthenticationCompleted(bool success) {
      if (!callback_) return;
      std::move(callback_).Run(success);
    }
  };
  ${parts.cancel}
      std::move(callback_).Run(false);
    }
  }
  ${parts.start}

  struct Request { int owner; bool ended = false; int answers = 0; bool granted = false; bool shown = false; bool yes = false; };
  std::vector<Request> requests;
  std::deque<std::function<void()>> posted;
  std::unique_ptr<DeviceAuthenticatorMac> owners[2];
  std::string trail;
  void Fail(const char* why) { printf("%s after %s\\n", why, trail.c_str()); exit(1); }

  void Reset() {
    WaitingPrompts().clear();
    g_password_prompt_open = false;
    base::ThreadPool::reply = nullptr;
    requests.clear(); posted.clear(); trail.clear();
    for (auto& owner : owners) owner = std::make_unique<DeviceAuthenticatorMac>();
  }
  void End(int owner) { for (auto& r : requests) if (r.owner == owner && !r.answers) r.ended = true; }
  void NoteShown() {
    if (!base::ThreadPool::reply) return;
    Request& r = requests[base::ThreadPool::shown];
    if (r.shown) return;
    if (r.ended) Fail("a prompt for a request that was gone");
    r.shown = true;
  }
  bool Step(int event) {
    const int owner = event % 2;
    DeviceAuthenticatorMac* self = owners[owner].get();
    if (event < 2) {
      if (self->callback_) return false;
      const int id = requests.size();
      requests.push_back({owner});
      self->callback_ = {[id](bool value) {
        if (requests[id].answers++) Fail("a request answered twice");
        requests[id].granted = value;
      }, nullptr};
      auto weak = self->weak_ptr_factory_.GetWeakPtr();
      posted.push_back([=] { if (*weak.live) weak.object->AuthenticateWithNonBiometricsAsync(std::u16string(1, char16_t(id))); });
    } else if (event < 4) {
      if (!self->callback_) return false;
      End(owner);
      self->Cancel();
    } else if (event < 6) {
      if (!self->callback_) return false;
      End(owner);
      owners[owner] = std::make_unique<DeviceAuthenticatorMac>();
    } else if (event == 6) {
      if (posted.empty()) return false;
      auto task = std::move(posted.front());
      posted.pop_front();
      task();
    } else {
      if (!base::ThreadPool::reply) return false;
      requests[base::ThreadPool::shown].yes = event == 7;
      auto reply = std::move(base::ThreadPool::reply);
      base::ThreadPool::reply = nullptr;
      reply(event == 7);
    }
    trail += "aAcCdDpyn"[event];
    NoteShown();
    for (const Request& r : requests) {
      if (r.granted && (!r.yes || r.ended)) Fail("granted without its own yes");
      if (!r.ended && r.answers && !r.granted && r.yes) Fail("a yes was lost");
    }
    return true;
  }
  void Settle() {
    for (int guard = 0; (!posted.empty() || base::ThreadPool::reply) && guard < 100; guard++) if (!Step(6)) Step(7);
    for (const Request& r : requests) if (!r.ended && !r.answers) Fail("a request never answered");
  }
  int main() {
    long walked = 0;
    const int length = 9;
    std::vector<int> events(length);
    while (true) {
      Reset();
      int done = 0;
      while (done < length && Step(events[done])) done++;
      if (done == length) { walked++; Settle(); }
      int at = done == length ? length - 1 : done;
      for (int rest = at + 1; rest < length; rest++) events[rest] = 0;
      while (at >= 0 && ++events[at] == 9) events[at--] = 0;
      if (at < 0) break;
    }
    printf("ok %ld\\n", walked);
  }
`;

function run(parts) {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-password-prompt-"));
  try {
    const binary = join(scratch, "prompts");
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-O1", "-x", "c++", "-", "-o", binary], { input: program(parts), timeout: 60_000 });
    return spawnSync(binary, { encoding: "utf8", timeout: 60_000 }).stdout.trim();
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("a password prompt answers only the request that asked, one at a time, in every order of events", () => {
  const parts = { prompts, ask, start, cancel };
  const result = run(parts);
  assert.match(result, /^ok \d+$/);
  assert.ok(Number(result.slice(3)) > 100_000, `every order was walked: ${result}`);
  assert.match(run({ ...parts, cancel: cancel.replace("  weak_ptr_factory_.InvalidateWeakPtrs();\n", "") }), /granted without its own yes|a prompt for a request that was gone/);
  assert.match(run({ ...parts, prompts: prompts.replace("!g_password_prompt_open && ", "") }), /two prompts at once/);
  assert.match(run({ ...parts, prompts: prompts.replace(/    if \(next\.callback\.IsCancelled\(\)\) \{\n      continue;\n    \}\n/, "") }), /a prompt for a request that was gone/);
  assert.match(run({ ...parts, prompts: prompts.replace("(authenticated);\n  ShowNextPasswordPrompt();", "(authenticated);") }), /a request never answered/);
});

test("the prompt is asked on a worker that quitting doesn't wait for", () => {
  assert.match(prompts, /ThreadPool::PostTaskAndReplyWithResult\(\s*FROM_HERE,\s*\{base::MayBlock\(\)[^}]+CONTINUE_ON_SHUTDOWN\},\s*base::BindOnce\(&password_manager_util_mac::AuthenticateUser,/);
  assert.equal(after.match(/AuthenticateUser[,(]/g).length, 1);
});
