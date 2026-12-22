#include <cstdio>
#include <cstdlib>
#include <optional>
#include <set>
#include <string>
#include <string_view>

#include "chrome/browser/ardia/ac_container_partitions.h"

namespace {

int failures = 0;

void Expect(bool ok, const std::string& scenario, const std::string& what) {
  if (!ok) {
    ++failures;
    std::printf("FAIL %s: %s\n", scenario.c_str(), what.c_str());
  }
}

std::string PartitionOf(Profile& profile, content::WebContents* contents) {
  content::StoragePartition* partition =
      profile.GetStoragePartition(contents->GetSiteInstance(), false);
  return partition ? partition->GetConfig().partition_domain() : "(unloaded)";
}

void EveryFirstPageStartsInItsContainer() {
  const char* kFirstPages[] = {
      "about:blank",          "about:blank#top",  "about:blank?x=1",
      "https://example.com/", "chrome://newtab/", "",
  };
  for (const char* spec : kFirstPages) {
    const std::string scenario =
        std::string("a container tab opening '") + spec + "'";
    Profile profile;
    const GURL first(spec);
    std::unique_ptr<content::WebContents> contents =
        ardia::NewContainerContents(&profile, "work", first);
    Expect(contents != nullptr, scenario, "the container tab opens");
    if (!contents) {
      continue;
    }
    const std::string expected = ardia::ContainerPartitionDomain("work");
    Expect(PartitionOf(profile, contents.get()) == expected, scenario,
           "its first page runs in the container's partition, not the "
           "profile's, got '" +
               PartitionOf(profile, contents.get()) + "'");
    Expect(ardia::ClaimPageForContainer(&profile, "work", contents.get()),
           scenario, "the engine sees it in the container it asked for");
    Expect(!ardia::ClaimPageForContainer(&profile, "", contents.get()),
           scenario, "the engine never takes it for a default-storage tab");
    Expect(!ardia::ClaimPageForContainer(&profile, "personal", contents.get()),
           scenario, "the engine never takes it for another container's tab");
    Expect(content::SiteInstance::ShouldAssignSiteForURL(
               contents->GetSiteInstance()->created_for()),
           scenario,
           "its site instance is made for a URL that gives it a site");
    if (first == GURL("about:blank")) {
      Expect(contents->GetController().loaded.empty(), scenario,
             "bare about:blank stays on its initial empty document, so it "
             "never commits in a site instance that reports the default "
             "partition");
    } else {
      Expect(contents->GetController().loaded.size() == 1 &&
                 contents->GetController().loaded[0] == first,
             scenario,
             "it still loads the page it was asked for, keeping any query or "
             "fragment on about:blank");
    }
  }
}

void RestoredPagesKeepTheirContainer() {
  const std::string scenario = "a restored container page";
  Profile profile;
  for (const char* spec : {"about:blank", "https://example.com/a"}) {
    scoped_refptr<content::SiteInstance> site =
        ardia::ContainerSiteInstance(&profile, "work", GURL(spec));
    Expect(static_cast<bool>(site), scenario, "a site instance is made");
    Expect(site && site->GetStoragePartitionConfig().partition_domain() ==
                       ardia::ContainerPartitionDomain("work"),
           scenario,
           std::string("restoring '") + spec +
               "' keeps the container's partition");
  }
}

void ContainersNeverShareAPartition() {
  const std::string scenario = "two containers and the default storage";
  Profile profile;
  std::set<std::string> seen;
  for (const char* container : {"work", "personal", "banking"}) {
    std::unique_ptr<content::WebContents> contents =
        ardia::NewContainerContents(&profile, container, GURL("about:blank"));
    const std::string partition =
        contents ? PartitionOf(profile, contents.get()) : "";
    Expect(ardia::IsContainerPartitionDomain(partition), scenario,
           std::string(container) + " gets a container partition");
    Expect(seen.insert(partition).second, scenario,
           std::string(container) + " gets its own partition");
  }
  Expect(!seen.contains(std::string()), scenario,
         "no container uses the default storage");
}

void PrivateAndBadContainersOpenNothing() {
  const std::string scenario = "a private profile or a bad container id";
  Profile otr;
  otr.off_the_record = true;
  Expect(!ardia::NewContainerContents(&otr, "work", GURL("about:blank")),
         scenario, "a private profile never opens a container tab");
  Profile profile;
  Expect(!ardia::NewContainerContents(&profile, "", GURL("about:blank")),
         scenario, "an empty container id opens nothing");
  Expect(!ardia::NewContainerContents(
             &profile, std::string(ardia::kMaxContainerIdBytes + 1, 'x'),
             GURL("about:blank")),
         scenario, "an over-long container id opens nothing");
}

bool IsLoaded(Profile& profile, std::string_view container) {
  return profile.GetStoragePartition(
             *ardia::ContainerPartitionConfig(&profile, container), false) !=
         nullptr;
}

void ClearsSkipAContainerWhoseFolderIsBeingDeleted() {
  for (const bool site_clear : {false, true}) {
    const std::string scenario =
        std::string(site_clear ? "a site clear" : "a profile-wide clear") +
        " while a deleted container's folder is still being deleted";
    fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work"),
                                      ardia::ContainerPartitionDomain("home")};
    Profile profile;
    std::optional<bool> deleted;
    ardia::DeleteContainerPartition(&profile, "work",
                                    [&deleted](bool ok) { deleted = ok; });
    bool cleared = false;
    ardia::ClearContainerPartitions(
        &profile, content::BrowsingDataRemover::DATA_TYPE_COOKIES,
        base::Time(), site_clear ? "example.com" : "",
        [&cleared] { cleared = true; });
    Expect(cleared, scenario, "the clear finishes");
    Expect(!IsLoaded(profile, "work"), scenario,
           "the clear never loads the container being deleted");
    Expect(IsLoaded(profile, "home"), scenario,
           "the clear still reaches every other container on disk");
    profile.RunQueuedFolderDeletes();
    Expect(deleted == true, scenario, "the deletion finishes");
    Expect(profile.folders_deleted_under_a_live_partition.empty(), scenario,
           "no folder is deleted under a loaded partition");
    Expect(!fake::ContainerFoldersOnDisk().contains(
               ardia::ContainerPartitionDomain("work")),
           scenario, "the deleted container's folder is gone");
  }
}

void ClearsReachAContainerAgainOnceItsDeletionFinished() {
  const std::string scenario = "a clear after a container deletion finished";
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Profile profile;
  ardia::DeleteContainerPartition(&profile, "work", [](bool) {});
  profile.RunQueuedFolderDeletes();
  fake::ContainerFoldersOnDisk().insert(ardia::ContainerPartitionDomain("work"));
  ardia::ClearContainerPartitions(
      &profile, content::BrowsingDataRemover::DATA_TYPE_COOKIES, base::Time(),
      "", [] {});
  Expect(IsLoaded(profile, "work"), scenario,
         "a folder that is not being deleted is cleared as before");
}

void ADroppedCacheReplyFailsTheDeletionButStillFinishesIt() {
  const std::string scenario =
      "deleting a loaded container while the network service drops replies";
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Profile profile;
  profile.GetStoragePartition(
      *ardia::ContainerPartitionConfig(&profile, "work"));
  fake::NetworkServiceDropsReplies() = true;
  std::optional<bool> deleted;
  ardia::DeleteContainerPartition(&profile, "work",
                                  [&deleted](bool ok) { deleted = ok; });
  Expect(!deleted.has_value(), scenario, "deletion waits for folder cleanup");
  profile.RunQueuedFolderDeletes();
  fake::NetworkServiceDropsReplies() = false;
  Expect(deleted == false, scenario,
         "the deletion finishes and reports that the cache was not cleared");
  Profile same_profile_path;
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  ardia::ClearContainerPartitions(
      &same_profile_path, content::BrowsingDataRemover::DATA_TYPE_COOKIES,
      base::Time(), "", [] {});
  Expect(IsLoaded(same_profile_path, "work"), scenario,
         "a later clear reaches the container again");
}

void ADroppedCacheReplyFailsAContainerClear() {
  const std::string scenario =
      "clearing a container's cache while the network service drops replies";
  fake::ContainerFoldersOnDisk().clear();
  Profile profile;
  ardia::ContainerClearRequest request;
  request.mask = content::StoragePartition::REMOVE_DATA_MASK_COOKIES;
  request.cache = true;
  fake::NetworkServiceDropsReplies() = true;
  std::optional<bool> cleared;
  ardia::ClearContainer(&profile, "work", request,
                        [&cleared](bool ok) { cleared = ok; });
  fake::NetworkServiceDropsReplies() = false;
  Expect(cleared == false, scenario,
         "the clear finishes and reports that the cache was not cleared");
  ardia::ClearContainer(&profile, "work", request,
                        [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == true, scenario,
         "a clear whose replies all arrive reports success");
}

void ADroppedCacheReplyFailsAProfileWideClear() {
  const std::string scenario =
      "a profile-wide cache clear while the network service drops replies";
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work"),
                                    ardia::ContainerPartitionDomain("home")};
  Profile profile;
  const uint64_t cookies_and_cache =
      content::BrowsingDataRemover::DATA_TYPE_COOKIES |
      content::BrowsingDataRemover::DATA_TYPE_CACHE;
  fake::NetworkServiceDropsReplies() = true;
  std::optional<bool> cleared;
  ardia::ClearContainerPartitionsWithOutcome(
      &profile, cookies_and_cache, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  fake::NetworkServiceDropsReplies() = false;
  Expect(cleared == false, scenario,
         "the clear finishes and reports that the cache was not cleared");
  bool site_clear_finished = false;
  fake::NetworkServiceDropsReplies() = true;
  ardia::ClearContainerPartitions(&profile, cookies_and_cache, base::Time(),
                                  "example.com",
                                  [&site_clear_finished] {
                                    site_clear_finished = true;
                                  });
  fake::NetworkServiceDropsReplies() = false;
  Expect(site_clear_finished, scenario, "a site clear still finishes");
  ardia::ClearContainerPartitionsWithOutcome(
      &profile, cookies_and_cache, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == true, scenario,
         "a clear whose replies all arrive reports success");
  fake::ContainerFoldersOnDisk().clear();
  Profile empty;
  cleared.reset();
  ardia::ClearContainerPartitionsWithOutcome(
      &empty, cookies_and_cache, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == true, scenario,
         "a clear with no containers to reach reports success");
}

fake::ContainerNote& NoteOf(std::string_view container) {
  return fake::ContainerNotes()[ardia::ContainerPartitionDomain(container)];
}

bool IsNoted(std::string_view container) {
  return fake::HasValidNote(ardia::ContainerPartitionDomain(container));
}

void StartWithoutNotes() {
  fake::ContainerNotes().clear();
  fake::ContainerFoldersOnDisk().clear();
}

std::optional<bool> Delete(Profile& profile, std::string_view container) {
  std::optional<bool> deleted;
  ardia::DeleteContainerPartition(&profile, container,
                                  [&deleted](bool ok) { deleted = ok; });
  profile.RunQueuedFolderDeletes();
  return deleted;
}

void OnlyAFullyClearedLoadedContainerIsNoted() {
  const std::string scenario = "noting a deleted container";
  StartWithoutNotes();
  Profile profile;
  const auto page = ardia::NewContainerContents(&profile, "work", GURL("https://a.test/"));
  bool noted_early = false;
  ardia::DeleteContainerPartition(
      &profile, "work", [&noted_early](bool) { noted_early = !IsNoted("work"); });
  Expect(!IsNoted("work"), scenario, "nothing is noted before all is cleared");
  profile.RunQueuedFolderDeletes();
  Expect(IsNoted("work") && !noted_early, scenario,
         "it is noted once all is cleared, before the answer");
  StartWithoutNotes();
  Profile unloaded;
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Expect(Delete(unloaded, "work") == true && !IsNoted("work"), scenario,
         "a container that wasn't loaded gets no note");
  StartWithoutNotes();
  Profile offline;
  const auto open = ardia::NewContainerContents(&offline, "work", GURL("https://a.test/"));
  fake::NetworkServiceDropsReplies() = true;
  Expect(Delete(offline, "work") == false && !IsNoted("work"), scenario,
         "a clearing that failed leaves no note");
  fake::NetworkServiceDropsReplies() = false;
  StartWithoutNotes();
  Profile closed;
  const auto last = ardia::NewContainerContents(&closed, "work", GURL("https://a.test/"));
  int answers = 0;
  ardia::DeleteContainerPartition(&closed, "work", [&answers](bool) { ++answers; });
  closed.Close();
  closed.RunQueuedFolderDeletes();
  Expect(answers == 1 && !IsNoted("work"), scenario,
         "a profile that closed first leaves no note and still answers");
}

void EveryEntryForALivingContainerIsAUse() {
  const GURL url("https://a.test/");
  ardia::ContainerClearRequest cookies;
  cookies.mask = content::StoragePartition::REMOVE_DATA_MASK_COOKIES;
  const std::pair<const char*, std::function<void(Profile&, content::WebContents*)>> kEntries[] = {
      {"opening a page", [&](Profile& profile, content::WebContents*) {
         ardia::NewContainerContents(&profile, "work", url);
       }},
      {"restoring a page", [&](Profile& profile, content::WebContents*) {
         ardia::ContainerSiteInstance(&profile, "work", url);
       }},
      {"claiming a page", [&](Profile& profile, content::WebContents* page) {
         Expect(ardia::ClaimPageForContainer(&profile, "work", page), "claiming a page", "the page is given");
       }},
      {"clearing it", [&](Profile& profile, content::WebContents*) {
         ardia::ClearContainer(&profile, "work", cookies, [](bool) {});
       }},
      {"clearing the profile", [&](Profile& profile, content::WebContents*) {
         ardia::ClearContainerPartitions(&profile, content::BrowsingDataRemover::DATA_TYPE_COOKIES, base::Time(), "", [] {});
       }},
  };
  for (const auto& [name, enter] : kEntries) {
    StartWithoutNotes();
    Profile profile;
    const auto page = ardia::NewContainerContents(&profile, "work", url);
    Delete(profile, "work");
    Expect(IsNoted("work"), name, "the deleted container is noted");
    enter(profile, page.get());
    Expect(!IsNoted("work"), name, "the note is gone afterwards");
  }
  for (const auto& [name, enter] : kEntries) {
    if (std::string(name) == "clearing the profile") {
      continue;
    }
    StartWithoutNotes();
    Profile profile;
    const auto page = ardia::NewContainerContents(&profile, "work", url);
    ardia::DeleteContainerPartition(&profile, "work", [](bool) {});
    enter(profile, page.get());
    profile.RunQueuedFolderDeletes();
    Expect(!IsNoted("work"), name, "a use during the deletion prevents the note");
  }
}

void ClosingOrMovingPagesOutIsNoUse() {
  const std::string scenario = "closing pages and moving them out";
  const GURL url("https://a.test/");
  StartWithoutNotes();
  Profile profile;
  auto page = ardia::NewContainerContents(&profile, "work", url);
  auto slow = ardia::NewContainerContents(&profile, "work", url);
  const int uses = NoteOf("work").uses;
  const auto touch = [&](content::WebContents* contents) {
    Expect(!ardia::ClaimPageForContainer(&profile, "", contents), scenario,
           "a container's page is never given to the regular profile");
    Expect(!ardia::ClaimPageForContainer(&profile, "home", contents), scenario,
           "nor to another container");
    profile.GetStoragePartition(contents->GetSiteInstance());
  };
  ardia::DeleteContainerPartition(&profile, "work", [](bool) {});
  touch(page.get());
  page.reset();
  touch(slow.get());
  profile.RunQueuedFolderDeletes();
  Expect(IsNoted("work"), scenario, "the deleted container is noted");
  touch(slow.get());
  slow.reset();
  auto regular = content::WebContents::Create(
      content::WebContents::CreateParams(&profile, content::SiteInstance::CreateForFixedStoragePartition(
          &profile, url, content::StoragePartitionConfig::CreateDefault(&profile)).get()));
  Expect(ardia::ClaimPageForContainer(&profile, "", regular.get()), scenario,
         "the regular profile gets its own page");
  Expect(IsNoted("work") && NoteOf("work").uses == uses, scenario,
         "none of it counts as a use");
}

void AContainerWhoseNoteStaysValidIsRefused() {
  const std::string scenario = "a note and a mark that can't be changed";
  const GURL url("https://a.test/");
  StartWithoutNotes();
  {
    Profile before;
    const auto page = ardia::NewContainerContents(&before, "work", url);
    Delete(before, "work");
  }
  NoteOf("work").note_stays = true;
  NoteOf("work").mark_fails = true;
  Profile profile;
  const content::StoragePartition* regular = profile.GetStoragePartition(
      content::StoragePartitionConfig::CreateDefault(&profile));
  Expect(!ardia::NewContainerContents(&profile, "work", url), scenario, "no page opens");
  Expect(!ardia::ContainerSiteInstance(&profile, "work", url), scenario, "no page is restored");
  std::optional<bool> cleared;
  ardia::ContainerClearRequest everything;
  everything.mask = content::StoragePartition::REMOVE_DATA_MASK_COOKIES;
  ardia::ClearContainer(&profile, "work", everything, [&cleared](bool ok) { cleared = ok; });
  Expect(cleared == false, scenario, "clearing it reports a failure");
  Expect(!IsLoaded(profile, "work"), scenario, "its storage is never loaded");
  const content::StoragePartitionConfig config = *ardia::ContainerPartitionConfig(&profile, "work");
  const auto elsewhere = content::WebContents::Create(content::WebContents::CreateParams(
      &profile, content::SiteInstance::CreateForFixedStoragePartition(&profile, url, config).get()));
  Expect(profile.GetStoragePartition(config, false)->unsaved, scenario,
         "a page Chromium opens by itself stays out of the noted folder");
  Expect(!ardia::ClaimPageForContainer(&profile, "work", elsewhere.get()), scenario, "and is never handed over");
  Expect(!regular->cleared && !regular->unsaved, scenario, "the regular profile's storage is untouched");
}

void ClearDataSkipsNotedContainersThatArentLoaded() {
  const std::string scenario = "clearing a profile with a deleted container";
  StartWithoutNotes();
  {
    Profile before;
    const auto page = ardia::NewContainerContents(&before, "work", GURL("https://a.test/"));
    ardia::NewContainerContents(&before, "home", GURL("https://a.test/"));
    Delete(before, "work");
  }
  Profile profile;
  bool cleared = false;
  ardia::ClearContainerPartitionsWithOutcome(
      &profile, content::BrowsingDataRemover::DATA_TYPE_COOKIES, base::Time(), "",
      [&cleared](bool ok) { cleared = ok; });
  Expect(cleared, scenario, "the clear succeeds");
  Expect(!IsLoaded(profile, "work") && IsNoted("work"), scenario, "the deleted container stays unloaded and noted");
  Expect(IsLoaded(profile, "home"), scenario, "the living container is cleared");
}

void AnOldNoteThatStaysLeavesOnlyTheDataToClear() {
  for (const bool loaded : {true, false}) {
    const std::string scenario = std::string("deleting again a ") + (loaded ? "loaded" : "unloaded") + " container whose old note stays";
    StartWithoutNotes();
    NoteOf("work") = {.noted = true, .note_stays = true};
    Profile profile;
    if (loaded) {
      ardia::NewContainerContents(&profile, "work", GURL("https://a.test/"));
    } else {
      fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
    }
    Expect(Delete(profile, "work") == true, scenario, "it answers");
    Expect(!IsNoted("work"), scenario, "the old note isn't trusted");
    Expect(fake::ContainerFoldersOnDisk().contains(ardia::ContainerPartitionDomain("work")), scenario, "the folder stays");
    const content::StoragePartition* storage =
        profile.GetStoragePartition(*ardia::ContainerPartitionConfig(&profile, "work"), false);
    Expect(storage && (storage->cleared | content::StoragePartition::REMOVE_DATA_MASK_SHADER_CACHE) == ~0u, scenario, "all of its data is cleared");
  }
}

void ALinkInPlaceOfAFolderIsLeftAlone() {
  const std::string scenario = "deleting a container whose folder is a link";
  StartWithoutNotes();
  NoteOf("work").folder_is_link = true;
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Profile profile;
  Expect(Delete(profile, "work") == false, scenario, "it reports that it wasn't deleted");
  Expect(!IsLoaded(profile, "work") && !IsNoted("work"), scenario, "it is neither loaded nor noted");
  Expect(fake::ContainerFoldersOnDisk().contains(ardia::ContainerPartitionDomain("work")), scenario, "the link stays");
}

network::mojom::NetworkContext& NetworkOf(Profile& profile,
                                          std::string_view container) {
  return *profile
              .GetStoragePartition(
                  container.empty()
                      ? content::StoragePartitionConfig::CreateDefault(&profile)
                      : *ardia::ContainerPartitionConfig(&profile, container))
              ->GetNetworkContext();
}

void DeletingALoadedContainerClearsOnlyItsOwnNetworkData() {
  const std::string scenario = "deleting a loaded container";
  StartWithoutNotes();
  Profile profile;
  for (const std::string_view container : {"work", "home", ""}) {
    NetworkOf(profile, container).FillWithData();
  }
  const std::set<std::string> everything = NetworkOf(profile, "home").held;
  int answers = 0;
  bool deleted = false;
  ardia::DeleteContainerPartition(&profile, "work", [&](bool ok) {
    ++answers;
    deleted = ok;
  });
  Expect(answers == 0, scenario, "the answer waits for the folder clean-up");
  NetworkOf(profile, "work").FillWithData();
  profile.RunQueuedFolderDeletes();
  Expect(answers == 1 && deleted, scenario, "the deletion succeeds once");
  for (const std::string& left : NetworkOf(profile, "work").held) {
    Expect(false, scenario, "this is cleared too: " + left);
  }
  Expect(!NetworkOf(profile, "work").has_open_connections, scenario,
         "no connection is left to write network data back");
  for (const std::string_view kept : {"home", ""}) {
    const std::string whose = kept.empty() ? "the profile" : "another container";
    Expect(NetworkOf(profile, kept).held == everything, scenario,
           whose + " keeps all of its network data");
    Expect(NetworkOf(profile, kept).has_open_connections, scenario,
           whose + " keeps its connections");
  }
}

void DeletingAnUnloadedContainerNeverLoadsIt() {
  const std::string scenario = "deleting a container that isn't loaded";
  StartWithoutNotes();
  fake::ContainerFoldersOnDisk() = {ardia::ContainerPartitionDomain("work")};
  Profile profile;
  NetworkOf(profile, "home").FillWithData();
  const std::set<std::string> everything = NetworkOf(profile, "home").held;
  std::optional<bool> deleted;
  ardia::DeleteContainerPartition(&profile, "work",
                                  [&deleted](bool ok) { deleted = ok; });
  profile.RunQueuedFolderDeletes();
  Expect(deleted == true, scenario, "the deletion succeeds");
  Expect(!IsLoaded(profile, "work"), scenario, "it stays unloaded");
  Expect(!fake::ContainerFoldersOnDisk().contains(
             ardia::ContainerPartitionDomain("work")),
         scenario, "its folder is gone");
  Expect(NetworkOf(profile, "home").held == everything, scenario,
         "another container keeps all of its network data");
}

void ADeletionAlwaysAnswersWhenTheNetworkServiceGoesAway() {
  constexpr int kNetworkCalls = 10;
  for (const bool comes_back : {false, true}) {
    for (int answered = 0; answered <= kNetworkCalls; ++answered) {
      const std::string scenario =
          "a network service that " +
          std::string(comes_back ? "restarts" : "goes away") + " after " +
          std::to_string(answered) + " answers";
      StartWithoutNotes();
      Profile profile;
      NetworkOf(profile, "work").FillWithData();
      fake::NextNetworkOutage() = fake::NetworkOutage{answered, comes_back};
      int answers = 0;
      bool deleted = false;
      ardia::DeleteContainerPartition(&profile, "work", [&](bool ok) {
        ++answers;
        deleted = ok;
      });
      profile.RunQueuedFolderDeletes();
      fake::NextNetworkOutage().reset();
      Expect(answers == 1, scenario, "the deletion answers exactly once");
      Expect(deleted == (answered == kNetworkCalls), scenario,
             "it reports success only when every call was answered");
      Expect(IsNoted("work") == deleted, scenario,
             "it is noted only when every call was answered");
    }
  }
}

void ADeletionAnswersWhenItsProfileClosesFirst() {
  const std::string scenario = "a profile that closes during a deletion";
  StartWithoutNotes();
  Profile profile;
  NetworkOf(profile, "work").FillWithData();
  int answers = 0;
  bool deleted = true;
  ardia::DeleteContainerPartition(&profile, "work", [&](bool ok) {
    ++answers;
    deleted = ok;
  });
  profile.Close();
  profile.RunQueuedFolderDeletes();
  Expect(answers == 1 && !deleted, scenario,
         "the deletion answers once and reports that it didn't finish");
}

}

int main() {
  EveryFirstPageStartsInItsContainer();
  RestoredPagesKeepTheirContainer();
  ContainersNeverShareAPartition();
  PrivateAndBadContainersOpenNothing();
  ClearsSkipAContainerWhoseFolderIsBeingDeleted();
  ClearsReachAContainerAgainOnceItsDeletionFinished();
  ADroppedCacheReplyFailsTheDeletionButStillFinishesIt();
  ADroppedCacheReplyFailsAContainerClear();
  ADroppedCacheReplyFailsAProfileWideClear();
  OnlyAFullyClearedLoadedContainerIsNoted();
  EveryEntryForALivingContainerIsAUse();
  ClosingOrMovingPagesOutIsNoUse();
  AContainerWhoseNoteStaysValidIsRefused();
  ClearDataSkipsNotedContainersThatArentLoaded();
  AnOldNoteThatStaysLeavesOnlyTheDataToClear();
  ALinkInPlaceOfAFolderIsLeftAlone();
  DeletingALoadedContainerClearsOnlyItsOwnNetworkData();
  DeletingAnUnloadedContainerNeverLoadsIt();
  ADeletionAlwaysAnswersWhenTheNetworkServiceGoesAway();
  ADeletionAnswersWhenItsProfileClosesFirst();
  if (failures) {
    std::printf("%d container partition scenario(s) failed\n", failures);
    return EXIT_FAILURE;
  }
  std::printf("container partition scenarios passed\n");
  return EXIT_SUCCESS;
}
