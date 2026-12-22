#pragma once
#include <algorithm>
#include <cmath>
#include <compare>
#include <cstdint>
#include <iterator>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <tuple>
#include <utility>
#include <variant>
#include <vector>

#include "../cookies_import/base/functional/bind.h"
#include "../cookies_import/base/functional/callback.h"
#include "../cookies_import/base/memory/weak_ptr.h"

#define FROM_HERE 0
#define AC_PROFILE_CALL(name) void name(ardia::Call& call)

namespace base {
class DictValue;
class ListValue;
class Value {
 public:
  template <typename T>
  Value(T value) : data_(std::move(value)) {}
  Value(const char* value) : data_(std::string(value)) {}
  Value(size_t value) : data_(static_cast<int>(value)) {}
  Value(DictValue value);
  Value(ListValue value);
  bool is_dict() const { return Holds<std::shared_ptr<DictValue>>(); }
  bool is_int() const { return Holds<int>(); }
  bool is_double() const { return Holds<double>(); }
  bool is_string() const { return Holds<std::string>(); }
  double GetDouble() const { return is_int() ? std::get<int>(data_) : std::get<double>(data_); }
  const std::string& GetString() const { return std::get<std::string>(data_); }
  const DictValue& GetDict() const { return *std::get<std::shared_ptr<DictValue>>(data_); }
  const ListValue& GetList() const { return *std::get<std::shared_ptr<ListValue>>(data_); }
  template <typename T>
  bool Holds() const { return std::holds_alternative<T>(data_); }

 private:
  std::variant<bool, int, double, std::string, std::shared_ptr<DictValue>, std::shared_ptr<ListValue>> data_;
};
class ListValue {
 public:
  template <typename T>
  void Append(T value) { items_.emplace_back(std::move(value)); }
  size_t size() const { return items_.size(); }
  bool empty() const { return items_.empty(); }
  auto begin() const { return items_.begin(); }
  auto end() const { return items_.end(); }

 private:
  std::vector<Value> items_;
};
class DictValue {
 public:
  template <typename T>
  DictValue&& Set(std::string_view key, T value) && {
    entries_.insert_or_assign(std::string(key), Value(std::move(value)));
    return std::move(*this);
  }
  template <typename T>
  DictValue& Set(std::string_view key, T value) & {
    entries_.insert_or_assign(std::string(key), Value(std::move(value)));
    return *this;
  }
  const Value* Find(std::string_view key) const {
    auto found = entries_.find(key);
    return found == entries_.end() ? nullptr : &found->second;
  }
  const std::string* FindString(std::string_view key) const {
    const Value* value = Find(key);
    return value && value->is_string() ? &value->GetString() : nullptr;
  }
  std::optional<int> FindInt(std::string_view key) const {
    const Value* value = Find(key);
    return value && value->is_int() ? std::optional<int>(value->GetDouble()) : std::nullopt;
  }
  std::optional<double> FindDouble(std::string_view key) const {
    const Value* value = Find(key);
    return value && (value->is_int() || value->is_double()) ? std::optional(value->GetDouble()) : std::nullopt;
  }
  const ListValue* FindList(std::string_view key) const {
    const Value* value = Find(key);
    return value && value->Holds<std::shared_ptr<ListValue>>() ? &value->GetList() : nullptr;
  }

 private:
  std::map<std::string, Value, std::less<>> entries_;
};
inline Value::Value(DictValue value) : data_(std::make_shared<DictValue>(std::move(value))) {}
inline Value::Value(ListValue value) : data_(std::make_shared<ListValue>(std::move(value))) {}

struct TimeDelta {
  int64_t us = 0;
  bool is_zero() const { return us == 0; }
  auto operator<=>(const TimeDelta&) const = default;
};
constexpr TimeDelta Milliseconds(double ms) { return {static_cast<int64_t>(ms * 1000)}; }
struct Time {
  int64_t us = 0;
  static Time FromMillisecondsSinceUnixEpoch(double ms) { return {static_cast<int64_t>(ms * 1000)}; }
  double InMillisecondsFSinceUnixEpoch() const { return us / 1000.0; }
  Time operator+(TimeDelta delta) const { return {us + delta.us}; }
  Time operator-(TimeDelta delta) const { return {us - delta.us}; }
  TimeDelta operator-(Time other) const { return {us - other.us}; }
  auto operator<=>(const Time&) const = default;
};

template <typename T>
class NoDestructor {
 public:
  T& operator*() { return value_; }

 private:
  T value_;
};
template <typename T>
T saturated_cast(double value) { return static_cast<T>(value); }
inline std::string UTF16ToUTF8(const std::u16string& text) { return {text.begin(), text.end()}; }
inline std::u16string UTF8ToUTF16(const std::string& text) { return {text.begin(), text.end()}; }
class CancelableTaskTracker {};
class OneShotTimer {
 public:
  bool IsRunning() const { return false; }
  void Start(int, TimeDelta, OnceCallback<void()>) {}
  void Stop() {}
};
template <typename Source, typename Observer>
class ScopedObservation {
 public:
  explicit ScopedObservation(Observer*) {}
  bool IsObserving() const { return false; }
  void Observe(Source*) {}
  void Reset() {}
};
}

class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string spec) : spec_(std::move(spec)) {}
  bool is_valid() const { return !spec_.empty(); }
  bool is_empty() const { return spec_.empty(); }
  const std::string& spec() const { return spec_; }

 private:
  std::string spec_;
};
inline bool CanAddURLToHistory(const GURL&) { return true; }

namespace ui {
enum PageTransition : int32_t {
  PAGE_TRANSITION_LINK = 0,
  PAGE_TRANSITION_TYPED = 1,
  PAGE_TRANSITION_AUTO_SUBFRAME = 3,
  PAGE_TRANSITION_MANUAL_SUBFRAME = 4,
  PAGE_TRANSITION_CORE_MASK = 0xFF,
  PAGE_TRANSITION_CHAIN_START = 0x10000000,
  PAGE_TRANSITION_CHAIN_END = 0x20000000,
};
inline PageTransition PageTransitionFromInt(int32_t value) { return static_cast<PageTransition>(value); }
inline bool PageTransitionCoreTypeIs(PageTransition a, PageTransition b) {
  return (a & PAGE_TRANSITION_CORE_MASK) == (b & PAGE_TRANSITION_CORE_MASK);
}
}

enum class ServiceAccessType { EXPLICIT_ACCESS };

namespace history {
using URLID = int64_t;
using VisitID = int64_t;
constexpr VisitID kInvalidVisitID = 0;
enum VisitSource { SOURCE_SYNCED = 0, SOURCE_BROWSED = 1 };
enum class VisitResponseCodeCategory { kNot404 };
using RedirectList = std::vector<GURL>;
struct VisitContextAnnotations {};

class URLRow {
 public:
  URLRow() = default;
  explicit URLRow(GURL url) : url_(std::move(url)) {}
  const GURL& url() const { return url_; }
  const std::u16string& title() const { return title_; }
  void set_title(std::u16string title) { title_ = std::move(title); }
  int visit_count() const { return visit_count_; }
  void set_visit_count(int count) { visit_count_ = count; }
  int typed_count() const { return typed_count_; }
  void set_typed_count(int count) { typed_count_ = count; }
  base::Time last_visit() const { return last_visit_; }
  void set_last_visit(base::Time at) { last_visit_ = at; }
  bool hidden() const { return false; }

 private:
  GURL url_;
  std::u16string title_;
  int visit_count_ = 0;
  int typed_count_ = 0;
  base::Time last_visit_;
};
using URLRows = std::vector<URLRow>;

struct VisitRow {
  VisitID visit_id = kInvalidVisitID;
  URLID url_id = 0;
  base::Time visit_time;
  VisitID referring_visit = kInvalidVisitID;
  GURL external_referrer_url;
  ui::PageTransition transition = ui::PAGE_TRANSITION_LINK;
  base::TimeDelta visit_duration;
  bool incremented_omnibox_typed_score = false;
  VisitID opener_visit = kInvalidVisitID;
  std::string originator_cache_guid;
};
using VisitVector = std::vector<VisitRow>;

class HistoryDatabase {
 public:
  URLID GetRowForURL(const GURL& url, URLRow* row) {
    for (const auto& [id, known] : urls) {
      if (known.url().spec() == url.spec()) {
        *row = known;
        return id;
      }
    }
    return 0;
  }
  bool UpdateURLRow(URLID id, const URLRow& row) {
    urls[id] = row;
    return true;
  }
  bool GetVisitsForURL(URLID id, VisitVector* found) {
    for (const auto& [_, visit] : visits) {
      if (visit.url_id == id) found->push_back(visit);
    }
    std::stable_sort(found->begin(), found->end(),
                     [](const VisitRow& a, const VisitRow& b) { return a.visit_time < b.visit_time; });
    return true;
  }
  bool UpdateVisitRow(const VisitRow& visit) {
    visits[visit.visit_id] = visit;
    return true;
  }
  bool GetContextAnnotationsForVisit(VisitID id, VisitContextAnnotations*) { return page_loads.contains(id); }
  VisitID Add(const GURL& url, base::Time at, ui::PageTransition transition) {
    URLRow row;
    URLID id = GetRowForURL(url, &row);
    if (!id) {
      id = static_cast<URLID>(urls.size()) + 1;
      row = URLRow(url);
    }
    const bool typed = ui::PageTransitionCoreTypeIs(transition, ui::PAGE_TRANSITION_TYPED);
    row.set_visit_count(row.visit_count() + 1);
    row.set_typed_count(row.typed_count() + typed);
    row.set_last_visit(std::max(row.last_visit(), at));
    urls[id] = row;
    VisitRow visit;
    visit.visit_id = static_cast<VisitID>(visits.size()) + 1;
    visit.url_id = id;
    visit.visit_time = at;
    visit.transition = transition;
    visit.incremented_omnibox_typed_score = typed;
    visits[visit.visit_id] = visit;
    return visit.visit_id;
  }
  std::map<URLID, URLRow> urls;
  std::map<VisitID, VisitRow> visits;
  std::set<VisitID> page_loads;
};

class HistoryBackend {
 public:
  void AddPagesWithDetails(const URLRows& rows, VisitSource) {
    ++commits;
    for (const auto& row : rows) {
      db.Add(row.url(), row.last_visit(),
             ui::PageTransitionFromInt(ui::PAGE_TRANSITION_LINK | ui::PAGE_TRANSITION_CHAIN_START |
                                       ui::PAGE_TRANSITION_CHAIN_END));
    }
  }
  HistoryDatabase db;
  int commits = 0;
};

class HistoryDBTask {
 public:
  virtual ~HistoryDBTask() = default;
  virtual bool RunOnDBThread(HistoryBackend*, HistoryDatabase*) = 0;
  virtual void DoneRunOnMainThread() = 0;
};

struct HistoryAddPageArgs {
  HistoryAddPageArgs(GURL url, base::Time time, int, int, std::optional<int64_t>, GURL, RedirectList,
                     ui::PageTransition transition, bool, VisitSource, VisitResponseCodeCategory, bool, bool)
      : url(std::move(url)), time(time), transition(transition) {}
  GURL url;
  base::Time time;
  ui::PageTransition transition;
  std::optional<std::u16string> title;
};

struct QueryOptions {
  enum DuplicateHandling { KEEP_ALL_DUPLICATES };
  DuplicateHandling duplicate_policy = KEEP_ALL_DUPLICATES;
  int max_count = 0;
};
class URLResult : public URLRow {
 public:
  URLResult(const URLRow& row, base::Time at) : URLRow(row), at_(at) {}
  base::Time visit_time() const { return at_; }

 private:
  base::Time at_;
};
using QueryResults = std::vector<URLResult>;

class HistoryService {
 public:
  base::WeakPtr<HistoryService> AsWeakPtr() { return weak_factory_.GetWeakPtr(); }
  void ScheduleDBTask(int, std::unique_ptr<HistoryDBTask> task, base::CancelableTaskTracker*) {
    task->RunOnDBThread(&backend, &backend.db);
    task->DoneRunOnMainThread();
  }
  void AddPage(HistoryAddPageArgs args) { backend.db.Add(args.url, args.time, args.transition); }
  void AddPagesWithDetails(const URLRows& rows, VisitSource source) { backend.AddPagesWithDetails(rows, source); }
  void DeleteURLs(const std::vector<GURL>&) {}
  void QueryHistory(const std::u16string&, const QueryOptions&, base::OnceCallback<void(QueryResults)> done,
                    base::CancelableTaskTracker*) {
    QueryResults results;
    for (const auto& [_, visit] : backend.db.visits) {
      results.emplace_back(backend.db.urls[visit.url_id], visit.visit_time);
    }
    std::move(done).Run(std::move(results));
  }
  HistoryBackend backend;

 private:
  base::WeakPtrFactory<HistoryService> weak_factory_{this};
};

struct VisitedURLInfo {
  URLRow url_row;
  VisitRow visit_row;
};
struct TimeRange {
  bool IsValid() const { return false; }
};
struct DeletionInfo {
  TimeRange time_range() const { return {}; }
  bool IsAllHistory() const { return false; }
  const URLRows& deleted_rows() const { return rows; }
  URLRows rows;
};
class HistoryServiceObserver {
 public:
  virtual ~HistoryServiceObserver() = default;
  virtual void OnURLVisited(HistoryService*, const VisitedURLInfo&) {}
  virtual void OnURLsModified(HistoryService*, const URLRows&) {}
  virtual void OnHistoryDeletions(HistoryService*, const DeletionInfo&) {}
  virtual void HistoryServiceBeingDeleted(HistoryService*) {}
};
}

struct Profile {
  bool IsOffTheRecord() const { return false; }
  history::HistoryService history;
};
struct HistoryServiceFactory {
  static history::HistoryService* GetForProfile(Profile* profile, ServiceAccessType) { return &profile->history; }
};

namespace ardia {
class ProfileState {
 public:
  explicit ProfileState(Profile* profile) : profile_(profile) {}
  virtual ~ProfileState() = default;
  Profile* profile() const { return profile_; }

 private:
  virtual void Release() {}
  Profile* profile_;
};
template <typename T>
T& StateFor(Profile* profile) {
  static T state(profile);
  return state;
}
inline void Emit(const char*, Profile*, base::DictValue) {}
class Reply {
 public:
  explicit Reply(base::DictValue* out) : out_(out) {}
  void Error(const char*) {}
  void Ok() {}
  void Send(base::DictValue value) { *out_ = std::move(value); }
  void BuildAndSend(base::OnceCallback<base::DictValue()> build) { Send(std::move(build).Run()); }

 private:
  base::DictValue* out_;
};
class Call {
 public:
  Call(Profile* profile, base::DictValue args) : profile_(profile), args_(std::move(args)) {}
  Profile* profile() const { return profile_; }
  const base::DictValue& args() const { return args_; }
  double Double(const char* key, double fallback) const { return args_.FindDouble(key).value_or(fallback); }
  Reply TakeReply() { return Reply(&result); }
  base::DictValue result;

 private:
  Profile* profile_;
  base::DictValue args_;
};
}
