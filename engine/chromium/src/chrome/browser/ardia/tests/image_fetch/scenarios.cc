#include <cstring>
#include <iostream>
#include <map>

#include "chrome/browser/ardia/ac_image_fetch.h"
#include "fake_chromium.h"

using network::SimpleURLLoader;
using network::mojom::IPAddressSpace;

namespace {

constexpr auto kPublic = IPAddressSpace::kPublic;
constexpr auto kLocal = IPAddressSpace::kLocal;
constexpr auto kLoopback = IPAddressSpace::kLoopback;

struct Server {
  IPAddressSpace space;
  std::string redirect;
  int status = 200;
  int requests = 0;
};

using Web = std::map<std::string, Server>;

const Web kCover = {{"http://nas/cover.png", {kLocal, ""}}};
const Web kCoverBehindTwoRedirects = {{"http://nas/cover.png", {kLocal, "http://nas/moved.png"}},
                                      {"http://nas/moved.png", {kLocal, "http://nas/final.png"}},
                                      {"http://nas/final.png", {kLocal, ""}}};

int Requests(const Web& web) {
  int requests = 0;
  for (const auto& [address, server] : web) requests += server.requests;
  return requests;
}

bool Connects(const network::ResourceRequest& request, IPAddressSpace server) {
  if (!request.trusted_params || !request.trusted_params->client_security_state) return true;
  const auto& client = *request.trusted_params->client_security_state;
  const auto counted = [](IPAddressSpace space) { return space == kLoopback ? kLocal : network::Collapsed(space); };
  return client.local_network_access_request_policy != network::mojom::LocalNetworkAccessRequestPolicy::kBlock ||
         !(counted(server) < counted(client.ip_address_space));
}

struct Host {
  ardia::ImageLoad load;
};

struct Outcome {
  int answers = 0;
  bool image = false;
};

using Event = std::function<void(int requests)>;

Outcome Fetch(content::BrowserContext& context, Web& web, const std::string& address,
              std::optional<ardia::ImagePage> page, const Event& after_request = [](int) {}) {
  Outcome outcome;
  auto* host = new Host();
  host->load.Start(&context, GURL(address), 64, std::move(page),
                   [&, host](std::optional<std::string> body, std::string mime_type) {
                     ++outcome.answers;
                     outcome.image = body == "image" && mime_type == "image/png";
                     delete host;
                   });
  GURL at(address);
  while (SimpleURLLoader* loader = SimpleURLLoader::running) {
    Server& server = web.at(at.spec());
    if (!Connects(*loader->request, server.space)) {
      loader->net_error = -1;
      auto body = std::move(loader->on_body);
      std::move(body).Run(std::nullopt);
      break;
    }
    ++server.requests;
    after_request(Requests(web));
    if (server.redirect.empty()) {
      loader->head.headers->code = server.status;
      auto body = std::move(loader->on_body);
      std::move(body).Run("image");
      break;
    }
    const net::RedirectInfo redirect{GURL(server.redirect)};
    const auto callback = loader->on_redirect;
    if (callback) callback.Run(at, redirect, network::mojom::URLResponseHead(), nullptr);
    at = redirect.new_url;
  }
  SimpleURLLoader::running = nullptr;
  return outcome;
}

int failures = 0;

void Expect(const std::string& name, bool passed) {
  std::cout << (passed ? "ok " : "FAILED ") << name << "\n";
  failures += !passed;
}

void ExpectAnswer(const std::string& name, const Outcome& outcome, bool image, const Web& web, int requests) {
  Expect(name, outcome.answers == 1 && outcome.image == image && Requests(web) == requests);
}

using Change = std::function<void(content::WebContents&)>;

struct Tab {
  content::BrowserContext profile;
  content::BrowserContext other_profile;
  content::WebContents contents;
  explicit Tab(const std::string& origin = "http://nas", IPAddressSpace space = kLocal) : contents(&profile, origin, space) {}
  ardia::ImagePage Page(std::string origin = "http://nas") { return ardia::ImagePage(&contents, std::move(origin)); }
  content::RenderFrameHost& Frame(const std::string& origin, IPAddressSpace space) {
    auto& children = contents.main.children;
    children.push_back(std::make_unique<content::RenderFrameHost>(origin, space));
    return *children.back();
  }
};

void LocalArtwork(const std::string& name, bool loads, const Change& change) {
  Tab tab;
  change(tab.contents);
  Web web = kCover;
  const std::string origin = tab.contents.main.GetLastCommittedOrigin().Serialize();
  const Outcome outcome = Fetch(tab.profile, web, "http://nas/cover.png", tab.Page(origin));
  ExpectAnswer(name, outcome, loads, web, loads);
  Web open = {{"https://cdn/cover.png", {kPublic, ""}}};
  ExpectAnswer(name + ": public artwork still loads", Fetch(tab.profile, open, "https://cdn/cover.png", tab.Page(origin)), true, open, 1);
}

void Blocked(const std::string& name, Web web, const std::string& start, const std::string& never,
             std::optional<ardia::ImagePage> page = std::nullopt) {
  content::BrowserContext context;
  Tab tab("https://public", kPublic);
  const Outcome icon = Fetch(context, web, start, std::nullopt);
  const Outcome artwork = Fetch(tab.profile, web, start, tab.Page("https://public"));
  Expect(name, icon.answers == 1 && artwork.answers == 1 && !icon.image && !artwork.image && web.at(never).requests == 0);
}

void PublicOnly() {
  for (const auto space : {kLocal, kLoopback}) {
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
  const auto loads = [](const std::string& name, Web web, const std::string& start) {
    content::BrowserContext context;
    const int hops = static_cast<int>(web.size());
    ExpectAnswer(name, Fetch(context, web, start, std::nullopt), true, web, hops);
  };
  loads("a public icon", {{"https://site/a.png", {kPublic, ""}}}, "https://site/a.png");
  loads("a public icon over http", {{"http://site/a.png", {kPublic, ""}}}, "http://site/a.png");
  loads("a public icon that moves to https and then to another site",
        {{"http://site/a.png", {kPublic, "https://site/a.png"}},
         {"https://site/a.png", {kPublic, "https://cdn/a.png"}},
         {"https://cdn/a.png", {kPublic, ""}}},
        "http://site/a.png");
  content::BrowserContext context;
  Web missing = {{"https://site/a.png", {kPublic, "", 404}}};
  ExpectAnswer("an error answer is not an image", Fetch(context, missing, "https://site/a.png", std::nullopt), false, missing, 1);

  std::optional<network::mojom::CredentialsMode> credentials;
  bool careful = false;
  Tab tab;
  Web cover = kCover;
  Fetch(tab.profile, cover, "http://nas/cover.png", tab.Page(), [&](int) {
    const SimpleURLLoader& loader = *SimpleURLLoader::running;
    credentials = loader.request->credentials_mode;
    careful = loader.request->method == "GET" && loader.request->load_flags == net::LOAD_VALIDATE_CACHE &&
              loader.request->destination == network::mojom::RequestDestination::kImage &&
              loader.timeout_seconds == 30 && loader.max_bytes == 64;
  });
  Expect("no cookies and no client certificate, for a local page too",
         credentials == network::mojom::CredentialsMode::kOmitBug_775438_Workaround);
  Expect("an image that is checked again, capped and gives up", careful);
}

void PageNetwork() {
  LocalArtwork("a local page's own artwork", true, [](auto&) {});
  LocalArtwork("a local page with a local frame", true, [](auto& tab) {
    tab.main.children.push_back(std::make_unique<content::RenderFrameHost>("http://player", kLocal));
  });
  LocalArtwork("a local page with a blank frame of its own", true, [](auto& tab) {
    tab.main.children.push_back(std::make_unique<content::RenderFrameHost>("http://nas", kLocal));
    tab.main.children.back()->url = GURL("about:blank");
    tab.main.children.back()->head.reset();
  });
  LocalArtwork("a local page with a public frame", false, [](auto& tab) {
    tab.main.children.push_back(std::make_unique<content::RenderFrameHost>("http://player", kLocal));
    tab.main.children.back()->children.push_back(std::make_unique<content::RenderFrameHost>("https://ads", kPublic));
  });
  LocalArtwork("a local page with a frame of an extension", false, [](auto& tab) {
    tab.main.children.push_back(std::make_unique<content::RenderFrameHost>("chrome-extension://id", kLocal));
  });
  LocalArtwork("a page from a public address", false, [](auto& tab) { tab.main.Commit("http://nas", kPublic); });
  LocalArtwork("a page from an unknown address", false,
               [](auto& tab) { tab.main.Commit("http://nas", IPAddressSpace::kUnknown); });
  LocalArtwork("a page that came through a proxy", false, [](auto& tab) { tab.main.head->proxy_chain.direct = false; });
  for (const auto& [origin, loads] : std::map<std::string, bool>{{"http://localhost:8096", true},
                                                                 {"https://nas.local", true},
                                                                 {"https://192.168.1.20", true},
                                                                 {"https://203.0.113.7", false},
                                                                 {"https://nas", false},
                                                                 {"https://nas.local.example", false}}) {
    for (const auto inherited : {kLoopback, kLocal, kPublic, IPAddressSpace::kUnknown}) {
      LocalArtwork("a page from a service worker at " + origin, loads, [&](auto& tab) {
        tab.main.Commit(origin, inherited);
        tab.main.head->was_fetched_via_service_worker = true;
        tab.main.head->proxy_chain.direct = false;
      });
    }
  }
  LocalArtwork("a page without a response", false, [](auto& tab) { tab.main.head.reset(); });
  LocalArtwork("an error page", false, [](auto& tab) { tab.main.error = true; });
  LocalArtwork("a page that is still loading", false, [](auto& tab) { tab.loading = true; });

  Tab tab;
  Web cover = kCover;
  ExpectAnswer("artwork without a reporting origin", Fetch(tab.profile, cover, "http://nas/cover.png", tab.Page("")), false, cover, 0);
  Tab file("file://", kLocal);
  Web open = {{"https://cdn/cover.png", {kPublic, ""}}};
  ExpectAnswer("a file's public artwork, without a reporting origin",
               Fetch(file.profile, open, "https://cdn/cover.png", file.Page("")), true, open, 1);
  for (const auto& [page, artwork] : {std::pair(kLocal, kLoopback), std::pair(kLoopback, kLocal)}) {
    Tab here("http://here", page);
    Web direct = {{"http://there/a.png", {artwork, ""}}};
    ExpectAnswer("the local network and this computer are one group, as Chromium allows the page",
                 Fetch(here.profile, direct, "http://there/a.png", here.Page("http://here")), true, direct, 1);
    Web moved = {{"http://here/a.png", {page, "http://there/a.png"}}, {"http://there/a.png", {artwork, ""}}};
    ExpectAnswer("the local network and this computer are one group after a redirect",
                 Fetch(here.profile, moved, "http://here/a.png", here.Page("http://here")), true, moved, 2);
    Blocked("a public page reaches neither the local network nor this computer",
            {{"http://there/a.png", {artwork, ""}}}, "http://there/a.png", "http://there/a.png");
    Blocked("a public page reaches neither of them after a redirect",
            {{"http://site/a.png", {kPublic, "http://there/a.png"}}, {"http://there/a.png", {artwork, ""}}},
            "http://site/a.png", "http://there/a.png");
  }
  Web downgrade = {{"https://nas/a.png", {kLocal, "http://nas/a.png"}}, {"http://nas/a.png", {kLocal, ""}}};
  ExpectAnswer("a local page's artwork never drops to http",
               Fetch(tab.profile, downgrade, "https://nas/a.png", tab.Page()), false, downgrade, 1);
}

void NoRequest(const std::string& name, Tab& tab, content::BrowserContext& context, const ardia::ImagePage& page) {
  for (const auto space : {kLocal, kPublic}) {
    Web web = {{"http://nas/cover.png", {space, ""}}};
    ExpectAnswer(name, Fetch(context, web, "http://nas/cover.png", page), false, web, 0);
  }
}

void Navigated() {
  for (const auto& [name, change] : std::map<std::string, Change>{
           {"to a public page", [](auto& tab) { tab.main.Commit("https://public", kPublic); }},
           {"to another local page", [](auto& tab) { tab.main.Commit("http://other", kLocal); }},
           {"on while the old page is kept for going back", [](auto& tab) { tab.main.active = false; }},
           {"to the same site again", [](auto& tab) { tab.main.Commit("http://nas", kLocal); }}}) {
    Tab tab;
    Web cover = kCover;
    ExpectAnswer("a late answer is dropped after moving " + name,
                 Fetch(tab.profile, cover, "http://nas/cover.png", tab.Page(), [&](int) { change(tab.contents); }),
                 false, cover, 1);
    Tab moving;
    Web hops = kCoverBehindTwoRedirects;
    ExpectAnswer("no redirect is followed after moving " + name,
                 Fetch(moving.profile, hops, "http://nas/cover.png", moving.Page(), [&](int) { change(moving.contents); }),
                 false, hops, 1);
    Tab before;
    const ardia::ImagePage page = before.Page();
    change(before.contents);
    NoRequest("no request after moving " + name, before, before.profile, page);
  }
  Tab tab("https://public", kPublic);
  tab.contents.main.Commit("http://nas", kLocal);
  NoRequest("a public page's report never uses the local page after it", tab, tab.profile, tab.Page("https://public"));
  Tab blank;
  content::RenderFrameHost& left = blank.Frame("https://public", kPublic);
  left.url = GURL("about:blank");
  left.head.reset();
  NoRequest("a blank frame can't speak for a public frame that left", blank, blank.profile, blank.Page("https://public"));
}

void Closed() {
  Tab tab;
  NoRequest("a closed tab", tab, tab.profile, ardia::ImagePage(nullptr, "http://nas"));
  tab.contents.main.live = false;
  NoRequest("a crashed or discarded tab", tab, tab.profile, tab.Page());
  tab.contents.main.live = true;
  tab.contents.main.active = false;
  NoRequest("a page kept for going back", tab, tab.profile, tab.Page());
}

void OtherProfile() {
  Tab tab;
  NoRequest("a tab in another profile", tab, tab.other_profile, tab.Page());
}

}

int main(int argc, char** argv) {
  const std::map<std::string, std::function<void()>> groups = {{"public", PublicOnly},
                                                               {"page", PageNetwork},
                                                               {"navigated", Navigated},
                                                               {"closed", Closed},
                                                               {"profile", OtherProfile}};
  groups.at(argc > 1 ? argv[1] : "public")();
  return failures;
}
