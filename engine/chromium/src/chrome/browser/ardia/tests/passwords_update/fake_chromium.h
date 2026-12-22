#pragma once

#include <algorithm>
#include <deque>
#include <functional>
#include <initializer_list>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>
#include <vector>

#include "base/strings/string_util.h"
#include "base/values.h"

#define FROM_HERE 0
#define DCHECK_CURRENTLY_ON(thread)
#define JSON_PARSE_CHROMIUM_EXTENSIONS JSON_PARSE_RFC
#define BUILDFLAG(flag) (BUILDFLAG_INTERNAL_##flag())
#define BUILDFLAG_INTERNAL_IS_LINUX() (0)
#define BUILDFLAG_INTERNAL_IS_WIN() (0)

inline void OPENSSL_cleanse(void* bytes, size_t size) { std::fill_n(static_cast<char*>(bytes), size, 0); }

namespace base {

struct TimeDelta {
  int ms = 0;
};
constexpr TimeDelta Milliseconds(int ms) { return {ms}; }
constexpr TimeDelta Seconds(int seconds) { return {seconds * 1000}; }

template <typename T>
class WeakPtr {
 public:
  WeakPtr() = default;
  WeakPtr(std::nullptr_t) {}
  WeakPtr(T* target, std::shared_ptr<bool> alive) : target_(target), alive_(std::move(alive)) {}
  T* get() const { return alive_ && *alive_ ? target_ : nullptr; }
  T* operator->() const { return get(); }
  explicit operator bool() const { return get(); }

 private:
  T* target_ = nullptr;
  std::shared_ptr<bool> alive_;
};

template <typename T>
class WeakPtrFactory {
 public:
  explicit WeakPtrFactory(T* target) : target_(target) {}
  ~WeakPtrFactory() { *alive_ = false; }
  WeakPtr<T> GetWeakPtr() { return {target_, alive_}; }
  void InvalidateWeakPtrs() {
    *alive_ = false;
    alive_ = std::make_shared<bool>(true);
  }

 private:
  T* target_;
  std::shared_ptr<bool> alive_ = std::make_shared<bool>(true);
};

template <typename Signature>
class OnceCallback;
template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename F>
    requires(!std::is_same_v<std::decay_t<F>, OnceCallback> && std::is_invocable_r_v<R, std::decay_t<F>&, Args...>)
  OnceCallback(F call) : call_(std::make_shared<std::decay_t<F>>(std::move(call))),
                         run_([](void* held, Args... args) -> R { return (*static_cast<std::decay_t<F>*>(held))(std::forward<Args>(args)...); }) {}
  OnceCallback(OnceCallback&&) = default;
  OnceCallback& operator=(OnceCallback&&) = default;
  explicit operator bool() const { return !!call_; }
  R Run(Args... args) && {
    auto call = std::exchange(call_, nullptr);
    return run_(call.get(), std::forward<Args>(args)...);
  }
  template <typename Next>
  auto Then(Next next) && {
    return [first = std::make_shared<OnceCallback>(std::move(*this)), next = std::move(next)](Args... args) mutable {
      return next(std::move(*first).Run(std::forward<Args>(args)...));
    };
  }

 private:
  std::shared_ptr<void> call_;
  R (*run_)(void*, Args...) = nullptr;
};
using OnceClosure = OnceCallback<void()>;
template <typename Signature>
class RepeatingCallback : public std::function<Signature> {
 public:
  using std::function<Signature>::function;
  template <typename... Args>
  auto Run(Args&&... args) const { return (*this)(std::forward<Args>(args)...); }
};

template <typename T>
struct IsWeak : std::false_type {};
template <typename T>
struct IsWeak<WeakPtr<T>> : std::true_type {};

template <typename F, typename First, typename... Rest>
auto Invoke(F& call, First&& first, Rest&&... rest) {
  if constexpr (std::is_member_function_pointer_v<F> && IsWeak<std::decay_t<First>>::value) {
    if (auto* target = first.get()) (target->*call)(std::forward<Rest>(rest)...);
  } else {
    return std::invoke(call, std::forward<First>(first), std::forward<Rest>(rest)...);
  }
}
template <typename F, typename... Bound>
auto BindOnce(F call, Bound... bound) {
  if constexpr (std::is_class_v<F>) {
    return [call = +call, ... bound = std::move(bound)](auto&&... rest) mutable {
      return std::invoke(call, std::move(bound)..., std::forward<decltype(rest)>(rest)...);
    };
  } else {
    return [call, ... bound = std::move(bound)](auto&&... rest) mutable {
      return Invoke(call, std::move(bound)..., std::forward<decltype(rest)>(rest)...);
    };
  }
}
template <typename F, typename... Bound>
auto BindRepeating(F call, Bound... bound) {
  return [call, ... bound = std::move(bound)](auto&&... rest) {
    auto held = call;
    if constexpr (sizeof...(Bound) == 0) {
      return std::invoke(held, std::forward<decltype(rest)>(rest)...);
    } else {
      return Invoke(held, bound..., std::forward<decltype(rest)>(rest)...);
    }
  };
}
struct Nothing {
  template <typename... Args>
  void operator()(Args&&...) const {}
};
inline Nothing DoNothing() { return {}; }
template <typename T>
T* Unretained(T* target) { return target; }

class ScopedClosureRunner {
 public:
  ScopedClosureRunner() = default;
  explicit ScopedClosureRunner(OnceClosure task) : task_(std::move(task)) {}
  ScopedClosureRunner(ScopedClosureRunner&&) = default;
  ScopedClosureRunner& operator=(ScopedClosureRunner&& other) {
    RunAndReset();
    task_ = std::move(other.task_);
    return *this;
  }
  ~ScopedClosureRunner() { RunAndReset(); }
  void RunAndReset() {
    if (task_) std::move(task_).Run();
  }
  void ReplaceClosure(OnceClosure task) { task_ = std::move(task); }

 private:
  OnceClosure task_;
};

class SequencedTaskRunner {
 public:
  static SequencedTaskRunner* GetCurrentDefault() {
    static SequencedTaskRunner runner;
    return &runner;
  }
  void PostTask(int, OnceClosure task) { tasks.push_back(std::move(task)); }
  void PostDelayedTask(int, OnceClosure task, TimeDelta) { tasks.push_back(std::move(task)); }
  template <typename T>
  void DeleteSoon(int, std::unique_ptr<T> held) {
    tasks.push_back([held = std::shared_ptr<T>(std::move(held))] {});
  }
  void RunAll() {
    while (!tasks.empty()) {
      OnceClosure task = std::move(tasks.front());
      tasks.pop_front();
      std::move(task).Run();
    }
  }
  std::deque<OnceClosure> tasks;
};

class OneShotTimer {
 public:
  void Start(int, TimeDelta, OnceClosure) {}
  void Stop() {}
};

enum class TaskPriority { USER_VISIBLE };
struct ThreadPool {
  template <typename Task, typename Done>
  static void PostTaskAndReplyWithResult(int, std::initializer_list<TaskPriority>, Task task, Done done) {
    done(task());
  }
};

class FilePath {
 public:
  FilePath() = default;
  explicit FilePath(std::string_view path) : path_(path) {}
  const std::string& value() const { return path_; }
  bool IsAbsolute() const { return path_.starts_with('/'); }

 private:
  std::string path_;
};

class SupportsUserData {
 public:
  struct Data {
    virtual ~Data() = default;
  };
  Data* GetUserData(const void* key) const {
    auto found = held_.find(key);
    return found == held_.end() ? nullptr : found->second.get();
  }
  void SetUserData(const void* key, std::unique_ptr<Data> data) { held_[key] = std::move(data); }

 private:
  std::map<const void*, std::unique_ptr<Data>> held_;
};

template <typename Source, typename Observer>
class ScopedObservation {
 public:
  explicit ScopedObservation(Observer*) {}
  void Observe(Source*) {}
  void Reset() {}
};

inline bool EndsWith(std::string_view text, std::string_view end) { return text.ends_with(end); }
inline bool IsHexDigit(char c) { return std::string_view("0123456789abcdefABCDEF").find(c) != std::string_view::npos; }
inline int HexDigitToInt(char c) { return c <= '9' ? c - '0' : (c | 0x20) - 'a' + 10; }
inline std::u16string UTF8ToUTF16(std::string_view text) { return {text.begin(), text.end()}; }
inline std::string UTF16ToUTF8(std::u16string_view text) { return {text.begin(), text.end()}; }
}

template <typename T>
using scoped_refptr = std::shared_ptr<T>;
template <typename T>
using raw_ptr = T*;

class Profile;

namespace extensions::api::passwords_private {
struct Domain {
  std::string signon_realm;
};
struct PasswordUiEntry {
  int id = 0;
  bool is_passkey = false;
  std::string username;
  std::optional<std::string> password;
  std::vector<Domain> affiliated_domains;
  int stored_in = 0;
};
struct ExceptionEntry {
  int id = 0;
  struct {
    std::string signon_realm;
    std::string link;
  } urls;
};
}

namespace password_manager {
enum class ExportProgressStatus { kNotStarted, kInProgress, kSucceeded, kFailedCancelled, kFailedWrite };
struct PasswordExportInfo {
  ExportProgressStatus status;
  std::string folder_name;
};
struct SavedPasswordsPresenter {};
class PasswordManagerExporter {
 public:
  template <typename Progress, typename Done>
  PasswordManagerExporter(SavedPasswordsPresenter&, Progress, Done) {}
  void PreparePasswordsForExport() {}
  void SetDestination(const base::FilePath&) {}
};
struct FakePasswordString {
  std::u16string text;
  bool operator==(const std::u16string& other) const { return text == other; }
  const std::u16string& value() const { return text; }
  void clear() { text.clear(); }
};
struct CredentialUIEntry {
  FakePasswordString password;
};
namespace constants {
inline constexpr base::TimeDelta kPasswordManagerAuthValidity = base::Seconds(60);
}
}

namespace extensions {

class PasswordsPrivateDelegate {
 public:
  using UiEntries = std::vector<api::passwords_private::PasswordUiEntry>;
  using ExceptionEntries = std::vector<api::passwords_private::ExceptionEntry>;

  struct Row {
    std::string origin;
    std::string username;
    std::string password;
  };
  std::map<int, Row> rows;
  int changes = 0;

  UiEntries Entries() const {
    UiEntries entries;
    for (const auto& [id, row] : rows) entries.push_back({id, false, row.username, std::nullopt, {{row.origin + "/"}}, 0});
    return entries;
  }
  base::WeakPtr<PasswordsPrivateDelegate> AsWeakPtr() { return weak_.GetWeakPtr(); }
  void GetSavedPasswordsList(base::OnceCallback<void(const UiEntries&)> then) { std::move(then).Run(Entries()); }
  void GetPasswordExceptionsList(base::OnceCallback<void(const ExceptionEntries&)> then) { std::move(then).Run({}); }
  std::optional<password_manager::CredentialUIEntry> GetCredentialFromId(int id) {
    return password_manager::CredentialUIEntry{{base::UTF8ToUTF16(rows.at(id).password)}};
  }
  bool AddPassword(const std::string& origin, const std::u16string& username, const std::u16string& password, const std::u16string&, bool) {
    rows[static_cast<int>(rows.size()) + 1] = {origin, base::UTF16ToUTF8(username), base::UTF16ToUTF8(password)};
    ++changes;
    return true;
  }
  bool ChangeCredential(const api::passwords_private::PasswordUiEntry& change) {
    Row& row = rows.at(change.id);
    row.username = change.username;
    if (change.password) row.password = *change.password;
    ++changes;
    return true;
  }
  void RemoveCredential(int id, int) { rows.erase(id); }
  void RemovePasswordException(int) {}
  password_manager::SavedPasswordsPresenter* GetSavedPasswordsPresenter() { return &presenter_; }

 private:
  password_manager::SavedPasswordsPresenter presenter_;
  base::WeakPtrFactory<PasswordsPrivateDelegate> weak_{this};
};

struct PasswordsPrivateDelegateFactory {
  static scoped_refptr<PasswordsPrivateDelegate> GetForBrowserContext(Profile* profile, bool);
};

}

namespace device_reauth {
enum class DeviceAuthSource { kPasswordManager };
}

enum {
  IDS_PASSWORDS_PAGE_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
  IDS_PASSWORDS_PAGE_EDIT_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
  IDS_PASSWORDS_PAGE_EXPORT_AUTHENTICATION_PROMPT_BIOMETRIC_SUFFIX,
};

namespace l10n_util {
inline std::u16string GetStringUTF16(int) { return u"prompt"; }
}

class Profile : public base::SupportsUserData {
 public:
  scoped_refptr<extensions::PasswordsPrivateDelegate> passwords = std::make_shared<extensions::PasswordsPrivateDelegate>();

  Profile* GetPrimaryOTRProfile(bool) { return nullptr; }
  Profile* GetOriginalProfile() { return this; }
  bool ShutdownStarted() const { return false; }
  bool IsOffTheRecord() const { return false; }
  base::FilePath GetPath() const { return base::FilePath("/profile"); }
};
struct ProfileObserver {
  virtual ~ProfileObserver() = default;
  virtual void OnProfileWillBeDestroyed(Profile*) {}
};
struct ProfileManager {
  Profile* profile = nullptr;
  Profile* GetProfileByPath(const base::FilePath& path) { return path.value() == "/profile" ? profile : nullptr; }
};
struct BrowserProcess {
  ProfileManager manager;
  ProfileManager* profile_manager() { return &manager; }
};
inline BrowserProcess fake_browser_process;
inline BrowserProcess* g_browser_process = &fake_browser_process;

inline scoped_refptr<extensions::PasswordsPrivateDelegate> extensions::PasswordsPrivateDelegateFactory::GetForBrowserContext(
    Profile* profile, bool) {
  return profile->passwords;
}

namespace content {
class WebContents;
}
struct TabStripModel {
  int count() const { return 0; }
  content::WebContents* GetWebContentsAt(int) const { return nullptr; }
};
struct BrowserWindowInterface {
  TabStripModel* GetTabStripModel() { return nullptr; }
};
struct GlobalBrowserCollection {
  static GlobalBrowserCollection* GetInstance() { return nullptr; }
  template <typename Visit>
  void ForEach(Visit) {}
};
namespace sessions {
struct SessionID {
  int id() const { return 0; }
};
struct SessionTabHelper {
  static SessionID IdForTab(content::WebContents*) { return {}; }
};
}

namespace ardia {

inline int unlocks = 0;
inline bool ReauthAvailable() { return true; }
inline void Reauth(Profile*, device_reauth::DeviceAuthSource, const std::u16string&, base::TimeDelta,
                   base::OnceCallback<void(bool)> done) {
  ++unlocks;
  std::move(done).Run(true);
}

}
