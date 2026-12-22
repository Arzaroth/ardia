#include <cassert>
#include <cstdint>
#include <functional>
#include <iostream>
#include <memory>

#include "ardia/linux/ac_linux_app_core.h"
#include "ardia/linux/ac_linux_profile_holds.h"

namespace {

using ardiacore::linux_app::HiddenParents;
using ardiacore::linux_app::ProfileHolds;

struct Profile {
  int keep_alives = 0;
  bool unloaded = false;
};

struct KeepAlive {
  explicit KeepAlive(Profile* owner, std::function<void()> on_release = nullptr)
      : profile_(owner), on_release_(std::move(on_release)) {
    ++profile_->keep_alives;
  }
  ~KeepAlive() {
    if (--profile_->keep_alives == 0) {
      profile_->unloaded = true;
    }
    if (on_release_) {
      on_release_();
    }
  }
  KeepAlive(const KeepAlive&) = delete;
  KeepAlive& operator=(const KeepAlive&) = delete;

 private:
  Profile* profile_;
  std::function<void()> on_release_;
};

using Holds = ProfileHolds<Profile, KeepAlive>;

constexpr uint64_t kWindow = 0x400001;
constexpr uint64_t kOtherWindow = 0x400002;

auto Acquire(Profile* profile, int* acquired = nullptr) {
  return [profile, acquired] {
    if (acquired) {
      ++*acquired;
    }
    return std::make_unique<KeepAlive>(profile);
  };
}

void TheLastTabClosingLeavesTheProfileLoadedWhileAWindowHoldsIt() {
  Profile profile;
  Holds holds;
  auto browser = std::make_unique<KeepAlive>(&profile);
  assert(holds.Take(kWindow, &profile, Acquire(&profile)));
  assert(holds.Holds(kWindow, &profile));
  browser.reset();
  assert(!profile.unloaded && profile.keep_alives == 1);
  holds.ReleaseWindow(kWindow);
  assert(profile.unloaded && !holds.Holds(kWindow, &profile));
}

void AWindowHoldsAProfileOnceHoweverManyTabsAskForIt() {
  Profile profile;
  Holds holds;
  int acquired = 0;
  for (int tab = 0; tab < 5; ++tab) {
    assert(holds.Take(kWindow, &profile, Acquire(&profile, &acquired)));
  }
  assert(acquired == 1 && profile.keep_alives == 1 && holds.Count() == 1);
}

void EachWindowHoldsItsOwnAndOneClosingLeavesTheOther() {
  Profile profile;
  Holds holds;
  assert(holds.Take(kWindow, &profile, Acquire(&profile)));
  assert(holds.Take(kOtherWindow, &profile, Acquire(&profile)));
  assert(profile.keep_alives == 2);
  holds.ReleaseWindow(kWindow);
  assert(!profile.unloaded && holds.Holds(kOtherWindow, &profile));
  holds.ReleaseWindow(kOtherWindow);
  assert(profile.unloaded && holds.Count() == 0);
}

void AWindowHoldsEveryProfileItShowsAndReleasingAProfileLeavesTheRest() {
  Profile work;
  Profile home;
  Holds holds;
  assert(holds.Take(kWindow, &work, Acquire(&work)));
  assert(holds.Take(kWindow, &home, Acquire(&home)));
  assert(holds.Take(kOtherWindow, &work, Acquire(&work)));
  holds.ReleaseProfile(&work);
  assert(work.unloaded && !home.unloaded);
  assert(!holds.Holds(kWindow, &work) && !holds.Holds(kOtherWindow, &work));
  assert(holds.Holds(kWindow, &home));
  holds.ReleaseWindow(kWindow);
  assert(home.unloaded && holds.Count() == 0);
}

void ReleasingOneWindowsHoldOnAProfileLeavesTheRest() {
  Profile work;
  Profile home;
  Holds holds;
  assert(holds.Take(kWindow, &work, Acquire(&work)));
  assert(holds.Take(kWindow, &home, Acquire(&home)));
  assert(holds.Take(kOtherWindow, &work, Acquire(&work)));
  holds.Release(kWindow, &work);
  assert(!holds.Holds(kWindow, &work) && holds.Holds(kWindow, &home));
  assert(holds.Holds(kOtherWindow, &work) && !work.unloaded && holds.Count() == 2);
  holds.Release(kWindow, &work);
  assert(holds.Count() == 2);
  holds.Release(kOtherWindow, &work);
  assert(work.unloaded && !home.unloaded && holds.Count() == 1);
}

void WindowsThatAreNotAUsersWindowHoldNothing() {
  Profile profile;
  Holds holds;
  int acquired = 0;
  HiddenParents minted;
  const uint64_t hidden = *minted.Mint();
  assert(ardiacore::linux_app::IsHiddenParent(hidden));
  assert(!holds.Take(hidden, &profile, Acquire(&profile, &acquired)));
  assert(!holds.Take(0, &profile, Acquire(&profile, &acquired)));
  assert(!holds.Take(kWindow, nullptr, Acquire(&profile, &acquired)));
  assert(acquired == 0 && holds.Count() == 0 && profile.keep_alives == 0);
}

void AProfileChromiumRefusesToKeepIsNotRecordedAsHeld() {
  Profile profile;
  Holds holds;
  assert(!holds.Take(kWindow, &profile, [] { return std::unique_ptr<KeepAlive>(); }));
  assert(!holds.Holds(kWindow, &profile) && holds.Count() == 0);
  assert(holds.Take(kWindow, &profile, Acquire(&profile)));
}

void ReleaseAllDropsEveryHold() {
  Profile first;
  Profile second;
  Holds holds;
  assert(holds.Take(kWindow, &first, Acquire(&first)));
  assert(holds.Take(kOtherWindow, &second, Acquire(&second)));
  holds.ReleaseAll();
  assert(first.unloaded && second.unloaded && holds.Count() == 0);
  holds.ReleaseAll();
}

void AnUnloadThatReachesBackIntoTheHoldsIsSafe() {
  Profile profile;
  Profile other;
  Holds holds;
  assert(holds.Take(kWindow, &profile, [&] {
    return std::make_unique<KeepAlive>(&profile, [&] {
      holds.ReleaseWindow(kWindow);
      holds.Take(kOtherWindow, &other, Acquire(&other));
    });
  }));
  holds.ReleaseWindow(kWindow);
  assert(profile.unloaded && !holds.Holds(kWindow, &profile));
  assert(holds.Holds(kOtherWindow, &other) && holds.Count() == 1);
  holds.ReleaseAll();
  assert(other.unloaded && holds.Count() == 0);
}

}

int main() {
  TheLastTabClosingLeavesTheProfileLoadedWhileAWindowHoldsIt();
  AWindowHoldsAProfileOnceHoweverManyTabsAskForIt();
  EachWindowHoldsItsOwnAndOneClosingLeavesTheOther();
  AWindowHoldsEveryProfileItShowsAndReleasingAProfileLeavesTheRest();
  ReleasingOneWindowsHoldOnAProfileLeavesTheRest();
  WindowsThatAreNotAUsersWindowHoldNothing();
  AProfileChromiumRefusesToKeepIsNotRecordedAsHeld();
  ReleaseAllDropsEveryHold();
  AnUnloadThatReachesBackIntoTheHoldsIsSafe();
  std::cout << "ok\n";
  return 0;
}
