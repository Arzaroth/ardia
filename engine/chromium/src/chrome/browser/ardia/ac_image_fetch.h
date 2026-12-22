// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_IMAGE_FETCH_H_
#define CHROME_BROWSER_ARDIA_AC_IMAGE_FETCH_H_

#include <cstddef>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "content/public/browser/weak_document_ptr.h"
#include "services/network/public/mojom/ip_address_space.mojom-shared.h"
#include "services/network/public/mojom/url_response_head.mojom-forward.h"

class GURL;

namespace content {
class BrowserContext;
class RenderFrameHost;
class WebContents;
}

namespace net {
struct RedirectInfo;
}

namespace network {
class SimpleURLLoader;
}

namespace ardia {

class ImagePage {
 public:
  ImagePage(content::WebContents* tab, std::string reporting_origin);
  ImagePage(const ImagePage&);
  ImagePage& operator=(const ImagePage&);
  ~ImagePage();

  bool IsGone() const;
  std::optional<network::mojom::IPAddressSpace> AddressSpaceIn(
      const content::BrowserContext* context) const;

 private:
  content::RenderFrameHost* MainFrame() const;

  content::WeakDocumentPtr document_;
  std::string reporting_origin_;
};

class ImageLoad {
 public:
  using Answer = base::OnceCallback<void(std::optional<std::string> body,
                                         std::string mime_type)>;

  ImageLoad();
  ImageLoad(const ImageLoad&) = delete;
  ImageLoad& operator=(const ImageLoad&) = delete;
  ~ImageLoad();

  void Start(content::BrowserContext* context,
             const GURL& url,
             size_t max_bytes,
             std::optional<ImagePage> page,
             Answer answer);

 private:
  void OnRedirect(const GURL& from,
                  const net::RedirectInfo& redirect,
                  const network::mojom::URLResponseHead& head,
                  std::vector<std::string>* removed_headers);
  void OnLoaded(std::optional<std::string> body);
  void Refuse();

  std::optional<ImagePage> page_;
  Answer answer_;
  std::unique_ptr<network::SimpleURLLoader> loader_;
};

}

#endif
