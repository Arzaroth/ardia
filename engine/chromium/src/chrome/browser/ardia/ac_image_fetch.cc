// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_image_fetch.h"

#include <string>
#include <utility>
#include <vector>

#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/time/time.h"
#include "net/base/load_flags.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "net/url_request/redirect_info.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/client_security_state.mojom.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "url/gurl.h"
#include "url/url_constants.h"

namespace ardia {

namespace {

constexpr base::TimeDelta kTimeout = base::Seconds(30);

constexpr net::NetworkTrafficAnnotationTag kTrafficAnnotation =
    net::DefineNetworkTrafficAnnotation("ardia_icon_fetch", R"(
      semantics {
        sender: "Ardia favicons and media artwork"
        description:
          "Downloads an icon for a tab, bookmark, history entry or website "
          "notification, or the artwork of playing media, from the public web."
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

void OnRedirect(const base::RepeatingClosure& refused,
                const GURL& from,
                const net::RedirectInfo& redirect,
                const network::mojom::URLResponseHead&,
                std::vector<std::string>*) {
  if (!MayFollow(from, redirect.new_url)) {
    refused.Run();
  }
}

}

std::unique_ptr<network::SimpleURLLoader> CreatePublicImageLoader(
    const GURL& url,
    base::RepeatingClosure on_redirect_refused) {
  auto security = network::mojom::ClientSecurityState::New();
  security->ip_address_space = network::mojom::IPAddressSpace::kPublic;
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
  loader->SetOnRedirectCallback(
      base::BindRepeating(&OnRedirect, std::move(on_redirect_refused)));
  return loader;
}

}
