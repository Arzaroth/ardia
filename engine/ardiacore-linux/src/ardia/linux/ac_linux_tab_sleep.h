#ifndef ARDIA_LINUX_AC_LINUX_TAB_SLEEP_H_
#define ARDIA_LINUX_AC_LINUX_TAB_SLEEP_H_

#include <optional>
#include <vector>

#include "ardia/desktop/ac_desktop_sleep_core.h"
#include "base/values.h"

namespace content {
class WebContents;
}

namespace ardiacore {

inline constexpr int kLinuxSleepUnavailable = ardia::desktop::kDesktopSleepUnavailable;
inline constexpr int kLinuxKeptByPostedDocument = 100;
inline constexpr int kLinuxKeptByBeforeUnload = 101;
inline constexpr int kLinuxKeptByDownload = 102;
inline constexpr int kLinuxKeptByCliSession = 103;
inline constexpr int kLinuxKeptByLiveConnection = 106;
inline constexpr int kLinuxKeptByWebLock = 107;
inline constexpr int kLinuxKeptByIndexedDBLock = 108;
inline constexpr int kLinuxSleptPastSoftKeeps = ardia::desktop::kDesktopSleptPastSoftKeeps;
inline constexpr double kLinuxSleepLongestHiddenSeconds = 7 * 24 * 60 * 60;

struct LinuxTabKeptAwake {
  bool posted_document = false;
  bool before_unload = false;
  bool download = false;
  bool cli_session = false;
  bool live_connection = false;
  bool web_lock = false;
  bool indexed_db_lock = false;
};

std::vector<int> LinuxKeptAwakeCodes(const LinuxTabKeptAwake& kept_awake);
std::optional<double> ParseLinuxSleepSeconds(const base::ListValue& args);
base::ListValue SleepLinuxTabIfHidden(content::WebContents* contents, double seconds, const LinuxTabKeptAwake& kept_awake = {});
base::ListValue SleepLinuxTabIfUnused(content::WebContents* contents, double seconds, const LinuxTabKeptAwake& kept_awake);

}

#endif
