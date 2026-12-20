#ifndef ARDIA_DESKTOP_AC_DESKTOP_PROFILE_DELETION_POLICY_H_
#define ARDIA_DESKTOP_AC_DESKTOP_PROFILE_DELETION_POLICY_H_

#include <string_view>

namespace ardia::desktop_profile_deletion {

inline bool IsDeletableProfileName(std::string_view name) {
  return !name.empty() && name != "." && name != ".." && name != "Default" &&
         name.find_first_of("@:/\\") == std::string_view::npos &&
         name.find('\0') == std::string_view::npos;
}

}

#endif
