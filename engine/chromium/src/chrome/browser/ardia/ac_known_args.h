// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_KNOWN_ARGS_H_
#define CHROME_BROWSER_ARDIA_AC_KNOWN_ARGS_H_

#include <algorithm>
#include <string_view>
#include <vector>

#include "base/values.h"

namespace ardia {

inline constexpr char kUnknownArgument[] = "unknown argument";

inline bool HasOnly(const base::DictValue& args,
                    const std::vector<std::string_view>& names,
                    const std::vector<std::string_view>& secrets = {}) {
  const auto is_in = [](const auto& list, std::string_view name) {
    return std::ranges::find(list, name) != list.end();
  };
  for (const auto [key, value] : args) {
    const std::string_view name = key;
    if (name == "offTheRecord" || is_in(names, name) || is_in(secrets, name)) {
      continue;
    }
    if (!name.ends_with("Hex") ||
        !is_in(secrets, name.substr(0, name.size() - 3))) {
      return false;
    }
  }
  return true;
}

}

#endif
