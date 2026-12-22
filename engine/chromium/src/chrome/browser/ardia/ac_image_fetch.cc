// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_image_fetch.h"

#include <utility>

#include "base/functional/bind.h"
#include "base/time/time.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/storage_partition.h"
#include "content/public/browser/web_contents.h"
#include "net/base/load_flags.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "net/url_request/redirect_info.h"
#include "services/network/public/cpp/ip_address_space_util.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/client_security_state.mojom.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "url/gurl.h"
#include "url/origin.h"
#include "url/url_constants.h"

namespace ardia {

namespace {

using network::mojom::IPAddressSpace;

constexpr base::TimeDelta kTimeout = base::Seconds(30);

constexpr net::NetworkTrafficAnnotationTag kTrafficAnnotation =
    net::DefineNetworkTrafficAnnotation("ardia_icon_fetch", R"(
      semantics {
        sender: "Ardia favicons and media artwork"
        description:
          "Downloads an icon for a tab, bookmark, history entry or website "
          "notification, or the artwork of playing media. Artwork may come from "
          "the local network when the page playing it does; everything else "
          "comes from the public web."
        trigger:
          "An icon is missing, a live page updates its favicon, a site shows a "
          "notification or a page plays media."
        data: "None: no cookies, credentials or client certificates are sent."
        destination: WEBSITE
      }
      policy {
        cookies_allowed: NO
        setting: "None."
        policy_exception_justification: "Not implemented."
      })");

bool MayFollow(const GURL& from, const GURL& to) {
  return to.SchemeIs(url::kHttpsScheme) ||
         (to.SchemeIs(url::kHttpScheme) && from.SchemeIs(url::kHttpScheme));
}

IPAddressSpace AddressSpaceOf(content::RenderFrameHost& frame) {
  const GURL& url = frame.GetLastCommittedURL();
  if (!frame.IsInPrimaryMainFrame() &&
      (url.is_empty() || url.SchemeIs(url::kAboutScheme) ||
       url.SchemeIs(url::kDataScheme) || url.SchemeIsBlob())) {
    return IPAddressSpace::kLoopback;
  }
  const network::mojom::URLResponseHead* head = frame.GetLastResponseHead();
  if (!url.SchemeIsHTTPOrHTTPS() || frame.IsErrorDocument() || !head) {
    return IPAddressSpace::kPublic;
  }
  if (head->was_fetched_via_service_worker) {
    return network::GetAddressSpaceFromUrl(url).value_or(
        IPAddressSpace::kPublic);
  }
  if (!head->proxy_chain.is_direct()) {
    return IPAddressSpace::kPublic;
  }
  return network::CalculateResourceAddressSpace(url, head->remote_endpoint);
}

std::unique_ptr<network::SimpleURLLoader> CreateLoader(const GURL& url,
                                                       IPAddressSpace client) {
  auto security = network::mojom::ClientSecurityState::New();
  security->ip_address_space = client;
  security->local_network_access_request_policy =
      network::mojom::LocalNetworkAccessRequestPolicy::kBlock;

  auto request = std::make_unique<network::ResourceRequest>();
  request->url = url;
  request->method = "GET";
  request->load_flags = net::LOAD_VALIDATE_CACHE;
  request->credentials_mode =
      network::mojom::CredentialsMode::kOmitBug_775438_Workaround;
  request->destination = network::mojom::RequestDestination::kImage;
  request->trusted_params.emplace().client_security_state = std::move(security);

  std::unique_ptr<network::SimpleURLLoader> loader =
      network::SimpleURLLoader::Create(std::move(request), kTrafficAnnotation);
  loader->SetTimeoutDuration(kTimeout);
  return loader;
}

}

ImagePage::ImagePage(content::WebContents* tab, std::string reporting_origin)
    : reporting_origin_(std::move(reporting_origin)) {
  if (tab) {
    document_ = tab->GetPrimaryMainFrame()->GetWeakDocumentPtr();
  }
}

ImagePage::ImagePage(const ImagePage&) = default;
ImagePage& ImagePage::operator=(const ImagePage&) = default;
ImagePage::~ImagePage() = default;

content::RenderFrameHost* ImagePage::MainFrame() const {
  content::RenderFrameHost* main = document_.AsRenderFrameHostIfValid();
  return main && main->IsRenderFrameLive() && main->IsActive() &&
                 main->IsInPrimaryMainFrame()
             ? main
             : nullptr;
}

bool ImagePage::IsGone() const {
  return !MainFrame();
}

std::optional<IPAddressSpace> ImagePage::AddressSpaceIn(
    const content::BrowserContext* context) const {
  content::RenderFrameHost* main = MainFrame();
  if (!main || main->GetBrowserContext() != context) {
    return std::nullopt;
  }
  IPAddressSpace most_public =
      content::WebContents::FromRenderFrameHost(main)->IsLoading()
          ? IPAddressSpace::kPublic
          : IPAddressSpace::kLoopback;
  bool reporter_is_here = reporting_origin_.empty();
  if (reporter_is_here) {
    most_public = IPAddressSpace::kPublic;
  }
  main->ForEachRenderFrameHost([&](content::RenderFrameHost* frame) {
    reporter_is_here |=
        frame->IsActive() &&
        frame->GetLastCommittedURL().SchemeIsHTTPOrHTTPS() &&
        frame->GetLastCommittedOrigin().Serialize() == reporting_origin_;
    const IPAddressSpace space = AddressSpaceOf(*frame);
    if (network::IsLessPublicAddressSpace(most_public, space)) {
      most_public = space;
    }
  });
  return reporter_is_here ? std::make_optional(most_public) : std::nullopt;
}

ImageLoad::ImageLoad() = default;
ImageLoad::~ImageLoad() = default;

void ImageLoad::Start(content::BrowserContext* context,
                      const GURL& url,
                      size_t max_bytes,
                      std::optional<ImagePage> page,
                      Answer answer) {
  page_ = std::move(page);
  answer_ = std::move(answer);
  const std::optional<IPAddressSpace> client =
      page_ ? page_->AddressSpaceIn(context) : IPAddressSpace::kPublic;
  content::StoragePartition* partition = context->GetDefaultStoragePartition();
  if (!client || !partition) {
    Refuse();
    return;
  }
  loader_ = CreateLoader(url, *client);
  loader_->SetOnRedirectCallback(
      base::BindRepeating(&ImageLoad::OnRedirect, base::Unretained(this)));
  loader_->DownloadToString(
      partition->GetURLLoaderFactoryForBrowserProcess().get(),
      base::BindOnce(&ImageLoad::OnLoaded, base::Unretained(this)), max_bytes);
}

void ImageLoad::OnRedirect(const GURL& from,
                           const net::RedirectInfo& redirect,
                           const network::mojom::URLResponseHead&,
                           std::vector<std::string>*) {
  if (!MayFollow(from, redirect.new_url) || (page_ && page_->IsGone())) {
    Refuse();
  }
}

void ImageLoad::OnLoaded(std::optional<std::string> body) {
  const network::mojom::URLResponseHead* head = loader_->ResponseInfo();
  if (loader_->NetError() != net::OK || !body || !head || !head->headers ||
      head->headers->response_code() != 200 || (page_ && page_->IsGone())) {
    Refuse();
    return;
  }
  std::string mime_type = head->mime_type;
  loader_.reset();
  std::move(answer_).Run(std::move(body), std::move(mime_type));
}

void ImageLoad::Refuse() {
  loader_.reset();
  std::move(answer_).Run(std::nullopt, std::string());
}

}
