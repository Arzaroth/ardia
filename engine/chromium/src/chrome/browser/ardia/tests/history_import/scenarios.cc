#include <cstdio>

#include "chromium.h"

AC_PROFILE_CALL(ac_history_add);
AC_PROFILE_CALL(ac_history_import);
AC_PROFILE_CALL(ac_history_query);

namespace {

constexpr double kStart = 1'790'000'000'000.0;
constexpr char kPage[] = "https://page.example/";
const ui::PageTransition kLink = ui::PageTransitionFromInt(
    ui::PAGE_TRANSITION_LINK | ui::PAGE_TRANSITION_CHAIN_START | ui::PAGE_TRANSITION_CHAIN_END);
const ui::PageTransition kTyped = ui::PageTransitionFromInt(kLink | ui::PAGE_TRANSITION_TYPED);

int failures = 0;

void Expect(bool ok, const char* what) {
  if (!ok && ++failures < 20) std::printf("FAIL %s\n", what);
}

base::Time At(double ms) { return base::Time::FromMillisecondsSinceUnixEpoch(kStart + ms); }

base::ListValue List(const std::vector<double>& times) {
  base::ListValue list;
  for (double ms : times) list.Append(kStart + ms);
  return list;
}

void Add(Profile& profile, const std::vector<double>& visits, const std::vector<double>* typed) {
  auto page = base::DictValue().Set("u", kPage).Set("t", "Page").Set("v", List(visits));
  if (typed) page.Set("y", List(*typed));
  base::ListValue pages;
  pages.Append(std::move(page));
  ardia::Call call(&profile, base::DictValue().Set("pages", std::move(pages)).Set("toleranceMs", 1.0));
  ac_history_add(call);
}

using Seen = std::vector<std::tuple<int64_t, int, bool>>;

Seen Visits(Profile& profile) {
  Seen seen;
  for (const auto& [_, visit] : profile.history.backend.db.visits) {
    seen.emplace_back(visit.visit_time.us, visit.transition, visit.incremented_omnibox_typed_score);
  }
  return seen;
}

int TypedCount(Profile& profile) {
  history::URLRow row;
  profile.history.backend.db.GetRowForURL(GURL(kPage), &row);
  return row.typed_count();
}

void AddsTypedVisitsOnceAndReportsTheCount() {
  Profile profile;
  const std::vector<double> typed{10, 777};
  Add(profile, {0, 10, 20}, &typed);
  Expect(Visits(profile) == Seen{{At(0).us, kLink, false}, {At(10).us, kTyped, true}, {At(20).us, kLink, false}},
         "only the typed visit is typed, and a time with no visit is ignored");
  Expect(TypedCount(profile) == 1, "one typed visit counts once");
  const Seen first = Visits(profile);
  Add(profile, {0, 10, 20}, &typed);
  Expect(Visits(profile) == first && TypedCount(profile) == 1, "a second import changes nothing");
  Expect(profile.history.backend.commits == 0, "nothing was repaired");
  ardia::Call query(&profile, base::DictValue());
  ac_history_query(query);
  const auto* entries = query.result.FindList("entries");
  Expect(entries && entries->size() == 1 && entries->begin()->GetDict().FindInt("y") == 1,
         "the query sends the typed count");
}

void AnOlderAppStillAddsLinks() {
  Profile profile;
  Add(profile, {0, 10}, nullptr);
  Expect(Visits(profile) == Seen{{At(0).us, kLink, false}, {At(10).us, kLink, false}}, "no typed list means links");
}

void RepairsEarlierImportsOnce() {
  const std::vector<double> typed{10.4};
  Profile added;
  Add(added, {0, 10.4}, nullptr);
  Profile rounded;
  Add(rounded, {0, 10}, nullptr);
  Profile twice;
  for (int run = 0; run < 2; ++run) {
    base::ListValue rows;
    rows.Append(base::DictValue().Set("u", kPage).Set("t", "Page").Set("n", 3).Set("l", kStart + 10.4));
    ardia::Call call(&twice, base::DictValue().Set("rows", std::move(rows)));
    ac_history_import(call);
  }
  for (Profile* profile : {&added, &rounded, &twice}) {
    const int commits = profile->history.backend.commits;
    for (int run = 0; run < 4; ++run) {
      Add(*profile, {0, 10.4}, &typed);
      Expect(TypedCount(*profile) == 1, "an earlier import's visit is marked typed exactly once");
      Expect(profile->history.backend.commits == commits + 1, "the repair is saved once");
    }
  }
}

void ReadsAPagesVisitsInTimeOrderHoweverTheyWereStored() {
  Profile profile;
  auto& db = profile.history.backend.db;
  for (double ms : {30, 10, 20, 0}) db.Add(GURL(kPage), At(ms), kLink);
  history::URLRow row;
  history::VisitVector stored;
  db.GetVisitsForURL(db.GetRowForURL(GURL(kPage), &row), &stored);
  Expect(std::is_sorted(stored.begin(), stored.end(),
                        [](const auto& a, const auto& b) { return a.visit_time < b.visit_time; }),
         "Chromium returns a page's visits oldest first");
  const std::vector<double> typed{10, 30};
  Add(profile, {0, 10, 20, 30}, &typed);
  Expect(Visits(profile) == Seen{{At(30).us, kTyped, true}, {At(10).us, kTyped, true}, {At(20).us, kLink, false},
                                 {At(0).us, kLink, false}},
         "visits stored out of order are matched, not added again");
}

void LeavesVisitsMadeInArdiaAlone() {
  const std::vector<double> typed{10};
  for (int kind = 0; kind < 7; ++kind) {
    Profile profile;
    auto& db = profile.history.backend.db;
    auto& visit = db.visits[db.Add(GURL(kPage), At(10), kind == 6 ? kTyped : kLink)];
    if (kind == 0) db.page_loads.insert(visit.visit_id);
    if (kind == 1) visit.referring_visit = 9;
    if (kind == 2) visit.opener_visit = 9;
    if (kind == 3) visit.external_referrer_url = GURL("https://from.example/");
    if (kind == 4) visit.visit_duration = base::Milliseconds(5);
    if (kind == 5) visit.originator_cache_guid = "device";
    const Seen before = Visits(profile);
    const int count = TypedCount(profile);
    Add(profile, {10}, &typed);
    Expect(Visits(profile) == before && TypedCount(profile) == count, "a visit made in Ardia never changes");
  }
}

void EverySmallCaseSettlesAfterOneImport() {
  constexpr int kTimes = 4;
  const int kinds = 1 << (2 * kTimes);
  for (int kept = 0; kept < kinds; ++kept) {
    for (int wanted = 1; wanted < kinds; ++wanted) {
      std::vector<double> visits, typed;
      for (int n = 0; n < kTimes; ++n) {
        const int kind = wanted >> (2 * n) & 3;
        if (kind == 3) break;
        if (kind) visits.push_back(n * 0.5);
        if (kind == 2) typed.push_back(n * 0.5);
      }
      if (visits.empty()) continue;
      Profile profile;
      auto& db = profile.history.backend.db;
      std::set<history::VisitID> imported;
      for (int n = 0; n < kTimes; ++n) {
        const int kind = kept >> (2 * n) & 3;
        if (!kind) continue;
        const auto id = db.Add(GURL(kPage), At(n * 0.5), kind == 2 ? kTyped : kLink);
        if (kind == 3) db.page_loads.insert(id);
        if (kind == 1) imported.insert(id);
      }
      const auto before = db.visits;
      const int count = TypedCount(profile);
      Add(profile, visits, &typed);
      for (const auto& [id, visit] : before) {
        Expect(imported.contains(id) || db.visits[id].transition == visit.transition,
               "only an imported link is ever marked typed");
      }
      const int raised = TypedCount(profile) - count;
      Expect(raised >= 0 && raised <= static_cast<int>(typed.size()), "at most one typed visit per typed time");
      const auto rows = std::count_if(db.visits.begin(), db.visits.end(), [](const auto& entry) {
        return entry.second.incremented_omnibox_typed_score;
      });
      Expect(rows == TypedCount(profile), "the count matches the typed visits");
      const Seen settled = Visits(profile);
      for (int run = 0; run < 2; ++run) Add(profile, visits, &typed);
      Expect(Visits(profile) == settled && TypedCount(profile) == count + raised, "repeating an import changes nothing");
    }
  }
}

}

int main() {
  AddsTypedVisitsOnceAndReportsTheCount();
  AnOlderAppStillAddsLinks();
  RepairsEarlierImportsOnce();
  ReadsAPagesVisitsInTimeOrderHoweverTheyWereStored();
  LeavesVisitsMadeInArdiaAlone();
  EverySmallCaseSettlesAfterOneImport();
  if (failures) {
    std::printf("%d failures\n", failures);
    return 1;
  }
  std::puts("history import scenarios passed");
  return 0;
}
