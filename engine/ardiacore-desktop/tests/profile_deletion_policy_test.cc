#include <cassert>
#include <string_view>

#include "ardia/desktop/ac_desktop_profile_deletion_policy.h"

using ardia::desktop_profile_deletion::IsDeletableProfileName;

int main() {
  assert(IsDeletableProfileName("work-profile_2"));
  assert(IsDeletableProfileName("Profile Work"));
  assert(!IsDeletableProfileName(""));
  assert(!IsDeletableProfileName("Default"));
  assert(!IsDeletableProfileName("private@work"));
  assert(!IsDeletableProfileName("@work"));
  assert(!IsDeletableProfileName("."));
  assert(!IsDeletableProfileName(".."));
  assert(!IsDeletableProfileName("../work"));
  assert(!IsDeletableProfileName("..\\work"));
  assert(!IsDeletableProfileName("C:work"));
  assert(!IsDeletableProfileName(std::string_view("work\0other", 10)));
  return 0;
}
