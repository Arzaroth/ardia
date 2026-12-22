// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_IMAGE_FETCH_H_
#define CHROME_BROWSER_ARDIA_AC_IMAGE_FETCH_H_

#include <memory>

#include "base/functional/callback_forward.h"

class GURL;

namespace network {
class SimpleURLLoader;
}

namespace ardia {

std::unique_ptr<network::SimpleURLLoader> CreatePublicImageLoader(
    const GURL& url,
    base::RepeatingClosure on_redirect_refused);

}

#endif
