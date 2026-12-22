#ifndef ARDIA_LINUX_AC_LINUX_PROFILE_HOLDS_H_
#define ARDIA_LINUX_AC_LINUX_PROFILE_HOLDS_H_

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <utility>
#include <vector>

#include "ardia/linux/ac_linux_app_core.h"

namespace ardiacore::linux_app {

template <typename Profile, typename KeepAlive>
class ProfileHolds {
 public:
  ProfileHolds() = default;
  ProfileHolds(const ProfileHolds&) = delete;
  ProfileHolds& operator=(const ProfileHolds&) = delete;

  template <typename Acquire>
  bool Take(uint64_t window, const Profile* profile, Acquire&& acquire) {
    if (window == 0 || IsHiddenParent(window) || !profile) {
      return false;
    }
    if (Holds(window, profile)) {
      return true;
    }
    std::unique_ptr<KeepAlive> keep_alive = acquire();
    if (!keep_alive) {
      return false;
    }
    holds_.push_back(Hold{window, profile, std::move(keep_alive)});
    return true;
  }

  bool Holds(uint64_t window, const Profile* profile) const {
    return std::ranges::any_of(holds_, [&](const Hold& hold) {
      return hold.window == window && hold.profile == profile;
    });
  }

  size_t Count() const { return holds_.size(); }

  void Release(uint64_t window, const Profile* profile) {
    ReleaseMatching([window, profile](const Hold& hold) {
      return hold.window == window && hold.profile == profile;
    });
  }

  void ReleaseWindow(uint64_t window) {
    ReleaseMatching([window](const Hold& hold) { return hold.window == window; });
  }

  void ReleaseProfile(const Profile* profile) {
    ReleaseMatching([profile](const Hold& hold) { return hold.profile == profile; });
  }

  void ReleaseAll() {
    ReleaseMatching([](const Hold&) { return true; });
  }

 private:
  struct Hold {
    uint64_t window;
    const Profile* profile;
    std::unique_ptr<KeepAlive> keep_alive;
  };

  template <typename Matches>
  void ReleaseMatching(Matches matches) {
    std::vector<Hold> kept;
    std::vector<Hold> released;
    for (Hold& hold : holds_) {
      (matches(hold) ? released : kept).push_back(std::move(hold));
    }
    holds_ = std::move(kept);
  }

  std::vector<Hold> holds_;
};

}

#endif
