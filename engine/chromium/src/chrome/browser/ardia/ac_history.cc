// Copyright 2026 Ardia. Apache-2.0.

#include <algorithm>
#include <cmath>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/no_destructor.h"
#include "base/numerics/safe_conversions.h"
#include "base/scoped_observation.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/cancelable_task_tracker.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "chrome/browser/history/history_service_factory.h"
#include "chrome/browser/history/history_utils.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "components/history/core/browser/history_backend.h"
#include "components/history/core/browser/history_database.h"
#include "components/history/core/browser/history_db_task.h"
#include "components/history/core/browser/history_service.h"
#include "components/history/core/browser/history_service_observer.h"
#include "components/history/core/browser/history_types.h"
#include "components/keyed_service/core/service_access_type.h"
#include "ui/base/page_transition_types.h"
#include "url/gurl.h"

namespace ardia {

namespace {

const base::ListValue& EmptyList() {
  static base::NoDestructor<base::ListValue> empty;
  return *empty;
}

constexpr size_t kDefaultMaxUrls = 5000;
constexpr size_t kDefaultMaxVisits = 50;

base::CancelableTaskTracker& Tracker() {
  static base::NoDestructor<base::CancelableTaskTracker> tracker;
  return *tracker;
}

history::HistoryService* HistoryFor(Profile* profile) {
  if (!profile || profile->IsOffTheRecord()) {
    return nullptr;
  }
  return HistoryServiceFactory::GetForProfile(
      profile, ServiceAccessType::EXPLICIT_ACCESS);
}

double Ms(base::Time time) {
  return std::floor(time.InMillisecondsFSinceUnixEpoch());
}

bool Visible(ui::PageTransition transition) {
  return (transition & ui::PAGE_TRANSITION_CHAIN_END) &&
         !ui::PageTransitionCoreTypeIs(transition,
                                       ui::PAGE_TRANSITION_AUTO_SUBFRAME) &&
         !ui::PageTransitionCoreTypeIs(transition,
                                       ui::PAGE_TRANSITION_MANUAL_SUBFRAME);
}

base::DictValue Row(const history::URLRow& row) {
  return base::DictValue()
      .Set("u", row.url().spec())
      .Set("t", base::UTF16ToUTF8(row.title()))
      .Set("n", row.visit_count())
      .Set("y", row.typed_count());
}

base::DictValue HistoryEntries(size_t max_urls,
                               size_t max_visits,
                               history::QueryResults results) {
  struct Entry {
    const history::URLResult* row;
    std::vector<double> visits;
  };
  std::vector<Entry> entries;
  std::map<std::string_view, size_t> index;
  for (const auto& result : results) {
    const std::string_view url = result.url().spec();
    auto it = index.find(url);
    if (it == index.end()) {
      if (entries.size() >= max_urls) {
        continue;
      }
      it = index.emplace(url, entries.size()).first;
      entries.push_back({&result, {}});
    }
    auto& visits = entries[it->second].visits;
    if (visits.size() < max_visits) {
      visits.push_back(ardia::Ms(result.visit_time()));
    }
  }
  base::ListValue list;
  for (auto& entry : entries) {
    base::ListValue visits;
    for (auto t = entry.visits.rbegin(); t != entry.visits.rend(); ++t) {
      visits.Append(*t);
    }
    list.Append(ardia::Row(*entry.row).Set("v", std::move(visits)));
  }
  return base::DictValue().Set("entries", std::move(list));
}

constexpr base::TimeDelta kBatchDelay = base::Milliseconds(20);
constexpr size_t kBatchMax = 256;

class Watcher : public ProfileState, public history::HistoryServiceObserver {
 public:
  explicit Watcher(Profile* profile) : ProfileState(profile) {}

  void Start(history::HistoryService* service) {
    if (!observation_.IsObserving()) {
      observation_.Observe(service);
    }
  }

  void OnURLVisited(history::HistoryService*,
                    const history::VisitedURLInfo& info) override {
    if (!Visible(info.visit_row.transition) || info.url_row.hidden()) {
      return;
    }
    Add(Row(info.url_row)
            .Set("kind", "visit")
            .Set("at", Ms(info.visit_row.visit_time)));
  }

  void OnURLsModified(history::HistoryService*,
                      const history::URLRows& changed) override {
    AddRows(changed, ChangeKind::kModified);
  }

  void OnHistoryDeletions(history::HistoryService*,
                          const history::DeletionInfo& info) override {
    if (info.time_range().IsValid() || info.IsAllHistory()) {
      Add(base::DictValue()
              .Set("kind", "deleted")
              .Set("all", true)
              .Set("urls", base::ListValue()));
      return;
    }
    AddRows(info.deleted_rows(), ChangeKind::kDeleted);
  }

  void HistoryServiceBeingDeleted(history::HistoryService*) override {
    Flush();
    observation_.Reset();
  }

 private:
  void Release() override {
    flush_.Stop();
    observation_.Reset();
  }

  enum class ChangeKind { kModified, kDeleted };

  void AddRows(const history::URLRows& rows, ChangeKind kind) {
    auto row = rows.begin();
    while (row != rows.end()) {
      base::ListValue batch;
      while (row != rows.end() && batch.size() < kBatchMax) {
        if (kind == ChangeKind::kDeleted) {
          batch.Append(row->url().spec());
        } else {
          batch.Append(Row(*row));
        }
        ++row;
      }
      const size_t count = batch.size();
      if (kind == ChangeKind::kDeleted) {
        Add(base::DictValue()
                .Set("kind", "deleted")
                .Set("all", false)
                .Set("urls", std::move(batch)),
            count);
      } else {
        Add(base::DictValue()
                .Set("kind", "modified")
                .Set("rows", std::move(batch)),
            count);
      }
    }
  }

  void Add(base::DictValue change, size_t count = 1) {
    if (pending_rows_ + count > kBatchMax) {
      Flush();
    }
    pending_rows_ += count;
    pending_.Append(std::move(change));
    if (pending_rows_ >= kBatchMax) {
      Flush();
    } else if (!flush_.IsRunning()) {
      flush_.Start(FROM_HERE, kBatchDelay,
                   base::BindOnce(&Watcher::Flush, base::Unretained(this)));
    }
  }

  void Flush() {
    flush_.Stop();
    if (pending_.empty()) {
      return;
    }
    pending_rows_ = 0;
    Emit("history.changed", profile(),
         base::DictValue().Set("kind", "batch").Set("changes",
                                                    std::move(pending_)));
    pending_ = base::ListValue();
  }

  size_t pending_rows_ = 0;
  base::ListValue pending_;
  base::OneShotTimer flush_;
  base::ScopedObservation<history::HistoryService,
                          history::HistoryServiceObserver>
      observation_{this};
};

struct Page {
  GURL url;
  std::u16string title;
  std::vector<base::Time> visits;
  std::set<base::Time> typed;
};

std::vector<base::Time> Times(const base::ListValue* list) {
  std::vector<base::Time> times;
  for (const base::Value& at : list ? *list : EmptyList()) {
    if (at.is_double() || at.is_int()) {
      times.push_back(
          base::Time::FromMillisecondsSinceUnixEpoch(at.GetDouble()));
    }
  }
  return times;
}

ui::PageTransition WholeChain(ui::PageTransition core) {
  return ui::PageTransitionFromInt(core | ui::PAGE_TRANSITION_CHAIN_START |
                                   ui::PAGE_TRANSITION_CHAIN_END);
}

bool AddedByImport(history::HistoryDatabase* db,
                   const history::VisitRow& visit) {
  history::VisitContextAnnotations page_load;
  return visit.transition == WholeChain(ui::PAGE_TRANSITION_LINK) &&
         visit.referring_visit == history::kInvalidVisitID &&
         visit.opener_visit == history::kInvalidVisitID &&
         visit.external_referrer_url.is_empty() &&
         visit.visit_duration.is_zero() &&
         visit.originator_cache_guid.empty() &&
         !db->GetContextAnnotationsForVisit(visit.visit_id, &page_load);
}

std::vector<base::Time> MissingVisits(const std::vector<base::Time>& kept,
                                      std::vector<base::Time> wanted,
                                      base::TimeDelta tolerance) {
  std::sort(wanted.begin(), wanted.end());
  std::vector<bool> used(kept.size(), false);
  std::vector<base::Time> missing;
  size_t from = 0;
  for (base::Time at : wanted) {
    while (from < kept.size() && kept[from] < at - tolerance) {
      ++from;
    }
    size_t match = from;
    while (match < kept.size() && kept[match] <= at + tolerance &&
           used[match]) {
      ++match;
    }
    if (match < kept.size() && kept[match] <= at + tolerance) {
      used[match] = true;
    } else {
      missing.push_back(at);
    }
  }
  return missing;
}

std::optional<size_t> VisitToMarkTyped(history::HistoryDatabase* db,
                                       const history::VisitVector& existing,
                                       base::Time at,
                                       base::TimeDelta tolerance) {
  const auto distance = [&](size_t index) {
    const base::Time kept = existing[index].visit_time;
    return kept < at ? at - kept : kept - at;
  };
  std::optional<size_t> nearest;
  for (size_t index = 0; index < existing.size(); ++index) {
    if (distance(index) > tolerance) {
      continue;
    }
    if (!AddedByImport(db, existing[index])) {
      return std::nullopt;
    }
    if (!nearest || distance(index) < distance(*nearest)) {
      nearest = index;
    }
  }
  return nearest;
}

class MissingVisitsTask : public history::HistoryDBTask {
 public:
  MissingVisitsTask(std::vector<Page> pages,
                    base::TimeDelta tolerance,
                    base::OnceCallback<void(std::vector<Page>)> done)
      : pages_(std::move(pages)),
        tolerance_(tolerance),
        done_(std::move(done)) {}

  bool RunOnDBThread(history::HistoryBackend* backend,
                     history::HistoryDatabase* db) override {
    bool marked = false;
    for (Page& page : pages_) {
      history::URLRow row;
      const history::URLID id = db->GetRowForURL(page.url, &row);
      if (!id) {
        continue;
      }
      history::VisitVector existing;
      db->GetVisitsForURL(id, &existing);
      std::vector<base::Time> kept;
      for (const auto& visit : existing) {
        kept.push_back(visit.visit_time);
      }
      std::vector<base::Time> missing =
          MissingVisits(kept, std::move(page.visits), tolerance_);
      marked |= MarkTyped(db, id, row, existing, missing, page.typed);
      page.visits = std::move(missing);
      if (!row.title().empty()) {
        page.title.clear();
      }
    }
    if (marked) {
      backend->AddPagesWithDetails(history::URLRows(),
                                   history::SOURCE_BROWSED);
    }
    return true;
  }

  void DoneRunOnMainThread() override {
    std::move(done_).Run(std::move(pages_));
  }

 private:
  bool MarkTyped(history::HistoryDatabase* db,
                 history::URLID id,
                 history::URLRow row,
                 history::VisitVector& existing,
                 const std::vector<base::Time>& missing,
                 const std::set<base::Time>& typed) {
    int marked = 0;
    for (base::Time at : typed) {
      if (std::binary_search(missing.begin(), missing.end(), at)) {
        continue;
      }
      const std::optional<size_t> found =
          VisitToMarkTyped(db, existing, at, tolerance_);
      if (!found) {
        continue;
      }
      history::VisitRow& visit = existing[*found];
      visit.transition = WholeChain(ui::PAGE_TRANSITION_TYPED);
      visit.incremented_omnibox_typed_score = true;
      marked += db->UpdateVisitRow(visit);
    }
    if (marked) {
      row.set_typed_count(row.typed_count() + marked);
      db->UpdateURLRow(id, row);
    }
    return marked > 0;
  }

  std::vector<Page> pages_;
  base::TimeDelta tolerance_;
  base::OnceCallback<void(std::vector<Page>)> done_;
};

}

}

using ardia::Call;
using ardia::Reply;

AC_PROFILE_CALL(ac_history_query) {
  history::HistoryService* service = ardia::HistoryFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no history");
  }
  const size_t max_urls = base::saturated_cast<size_t>(
      call.Double("maxUrls", ardia::kDefaultMaxUrls));
  const size_t max_visits = base::saturated_cast<size_t>(
      call.Double("maxVisits", ardia::kDefaultMaxVisits));
  history::QueryOptions options;
  options.duplicate_policy = history::QueryOptions::KEEP_ALL_DUPLICATES;
  options.max_count = 0;
  service->QueryHistory(
      std::u16string(), options,
      base::BindOnce(
          [](Reply reply, size_t max_urls, size_t max_visits,
             history::QueryResults results) {
            reply.BuildAndSend(base::BindOnce(&ardia::HistoryEntries, max_urls,
                                               max_visits, std::move(results)));
          },
          call.TakeReply(), max_urls, max_visits),
      &ardia::Tracker());
}

AC_PROFILE_CALL(ac_history_add) {
  history::HistoryService* service = ardia::HistoryFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no history");
  }
  std::vector<ardia::Page> pages;
  const base::ListValue* list = call.args().FindList("pages");
  for (const base::Value& value : list ? *list : ardia::EmptyList()) {
    if (!value.is_dict()) {
      continue;
    }
    const base::DictValue& dict = value.GetDict();
    const std::string* url = dict.FindString("u");
    const std::string* title = dict.FindString("t");
    const base::ListValue* visits = dict.FindList("v");
    GURL gurl(url ? *url : std::string());
    if (!gurl.is_valid() || !CanAddURLToHistory(gurl) || !visits) {
      continue;
    }
    ardia::Page page{gurl, title ? base::UTF8ToUTF16(*title) : u"",
                     ardia::Times(visits), {}};
    const std::vector<base::Time> typed = ardia::Times(dict.FindList("y"));
    page.typed.insert(typed.begin(), typed.end());
    if (!page.visits.empty()) {
      pages.push_back(std::move(page));
    }
  }
  const base::TimeDelta tolerance =
      base::Milliseconds(std::max(0.0, call.Double("toleranceMs", 1000)));
  service->ScheduleDBTask(
      FROM_HERE,
      std::make_unique<ardia::MissingVisitsTask>(
          std::move(pages), tolerance,
          base::BindOnce(
              [](Reply reply, base::WeakPtr<history::HistoryService> service,
                 std::vector<ardia::Page> pages) {
                if (!service) {
                  return reply.Error("history went away");
                }
                int added = 0;
                for (const auto& page : pages) {
                  for (size_t i = 0; i < page.visits.size(); ++i) {
                    history::HistoryAddPageArgs args(
                        page.url, page.visits[i], 0,
                        0, std::nullopt,
                        GURL(), history::RedirectList(),
                        ardia::WholeChain(page.typed.contains(page.visits[i])
                                              ? ui::PAGE_TRANSITION_TYPED
                                              : ui::PAGE_TRANSITION_LINK),
                        false, history::SOURCE_BROWSED,
                        history::VisitResponseCodeCategory::kNot404,
                        false,
                        true);
                    if (i == page.visits.size() - 1 && !page.title.empty()) {
                      args.title = page.title;
                    }
                    service->AddPage(std::move(args));
                    added++;
                  }
                }
                reply.Send(base::DictValue().Set("added", added));
              },
              call.TakeReply(), service->AsWeakPtr())),
      &ardia::Tracker());
}

AC_PROFILE_CALL(ac_history_import) {
  history::HistoryService* service = ardia::HistoryFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no history");
  }
  history::URLRows rows;
  const base::ListValue* list = call.args().FindList("rows");
  for (const base::Value& value : list ? *list : ardia::EmptyList()) {
    if (!value.is_dict()) {
      continue;
    }
    const base::DictValue& dict = value.GetDict();
    const std::string* url = dict.FindString("u");
    GURL gurl(url ? *url : std::string());
    const double last = dict.FindDouble("l").value_or(0);
    if (!gurl.is_valid() || !CanAddURLToHistory(gurl) || last <= 0) {
      continue;
    }
    history::URLRow row(gurl);
    if (const std::string* title = dict.FindString("t")) {
      row.set_title(base::UTF8ToUTF16(*title));
    }
    row.set_visit_count(std::max(1, dict.FindInt("n").value_or(1)));
    row.set_last_visit(base::Time::FromMillisecondsSinceUnixEpoch(last));
    rows.push_back(std::move(row));
  }
  service->AddPagesWithDetails(rows, history::SOURCE_BROWSED);
  call.TakeReply().Ok();
}

AC_PROFILE_CALL(ac_history_delete_urls) {
  history::HistoryService* service = ardia::HistoryFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no history");
  }
  std::vector<GURL> urls;
  const base::ListValue* list = call.args().FindList("urls");
  for (const base::Value& value : list ? *list : ardia::EmptyList()) {
    if (value.is_string() && GURL(value.GetString()).is_valid()) {
      urls.emplace_back(value.GetString());
    }
  }
  service->DeleteURLs(urls);
  call.TakeReply().Ok();
}

AC_PROFILE_CALL(ac_history_watch) {
  history::HistoryService* service = ardia::HistoryFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no history");
  }
  ardia::StateFor<ardia::Watcher>(call.profile()).Start(service);
  call.TakeReply().Ok();
}
