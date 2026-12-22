#include <iostream>

#include "chrome/browser/ardia/ac_image_fetch.h"
#include "fake_chromium.h"

using network::mojom::IPAddressSpace;

namespace {

struct Server {
  IPAddressSpace space;
  std::string redirect;
  int requests = 0;
};

using Web = std::map<std::string, Server>;

bool Connects(const network::ResourceRequest& request, IPAddressSpace server) {
  if (!request.trusted_params || !request.trusted_params->client_security_state) {
    return true;
  }
  const auto& client = *request.trusted_params->client_security_state;
  return client.local_network_access_request_policy != network::mojom::LocalNetworkAccessRequestPolicy::kBlock ||
         server >= client.ip_address_space;
}

bool Loads(Web& web, const std::string& address) {
  std::unique_ptr<network::SimpleURLLoader> loader;
  loader = ardia::CreatePublicImageLoader(GURL(address), base::RepeatingClosure([&] { loader.reset(); }));
  GURL at(address);
  while (true) {
    Server& server = web.at(at.spec());
    if (!Connects(*loader->request, server.space)) {
      return false;
    }
    ++server.requests;
    if (server.redirect.empty()) {
      return true;
    }
    const net::RedirectInfo redirect{GURL(server.redirect)};
    if (const auto callback = loader->on_redirect) {
      callback.Run(at, redirect, network::mojom::URLResponseHead(), nullptr);
    }
    if (!loader) {
      return false;
    }
    at = redirect.new_url;
  }
}

int failures = 0;

void Expect(const char* name, bool passed) {
  std::cout << (passed ? "ok " : "FAILED ") << name << "\n";
  failures += !passed;
}

void Blocked(const char* name, Web web, const std::string& start, const std::string& never) {
  const bool loaded = Loads(web, start);
  Expect(name, !loaded && web.at(never).requests == 0);
}

void Loaded(const char* name, Web web, const std::string& start) {
  Expect(name, Loads(web, start));
}

}

int main() {
  constexpr auto kPublic = IPAddressSpace::kPublic;
  for (const auto space : {IPAddressSpace::kLocal, IPAddressSpace::kLoopback}) {
    Blocked("a private address asked directly", {{"http://nas/a.png", {space, ""}}}, "http://nas/a.png", "http://nas/a.png");
    Blocked("a private address behind a redirect",
            {{"https://site/a.png", {kPublic, "https://nas/a.png"}}, {"https://nas/a.png", {space, ""}}},
            "https://site/a.png", "https://nas/a.png");
  }
  Blocked("https to http on the first hop",
          {{"https://site/a.png", {kPublic, "http://site/a.png"}}, {"http://site/a.png", {kPublic, ""}}},
          "https://site/a.png", "http://site/a.png");
  Blocked("https to http on a later hop",
          {{"http://site/a.png", {kPublic, "https://site/a.png"}},
           {"https://site/a.png", {kPublic, "http://cdn/a.png"}},
           {"http://cdn/a.png", {kPublic, ""}}},
          "http://site/a.png", "http://cdn/a.png");
  Blocked("a redirect to another scheme",
          {{"http://site/a.png", {kPublic, "ftp://site/a.png"}}, {"ftp://site/a.png", {kPublic, ""}}},
          "http://site/a.png", "ftp://site/a.png");
  Loaded("a public icon", {{"https://site/a.png", {kPublic, ""}}}, "https://site/a.png");
  Loaded("a public icon over http", {{"http://site/a.png", {kPublic, ""}}}, "http://site/a.png");
  Loaded("a public icon that moves to https and then to another site",
         {{"http://site/a.png", {kPublic, "https://site/a.png"}},
          {"https://site/a.png", {kPublic, "https://cdn/a.png"}},
          {"https://cdn/a.png", {kPublic, ""}}},
         "http://site/a.png");

  const auto loader = ardia::CreatePublicImageLoader(GURL("https://site/a.png"), base::RepeatingClosure([] {}));
  const network::ResourceRequest& request = *loader->request;
  Expect("no cookies and no client certificate",
         request.credentials_mode == network::mojom::CredentialsMode::kOmitBug_775438_Workaround);
  Expect("an image that is checked again and gives up",
         request.method == "GET" && request.load_flags == net::LOAD_VALIDATE_CACHE &&
             request.destination == network::mojom::RequestDestination::kImage && loader->timeout_seconds == 30);
  if (failures == 0) {
    std::cout << "image fetch scenarios passed\n";
  }
  return failures;
}
