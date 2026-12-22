#pragma once

#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace url {
inline constexpr char kAboutScheme[] = "about";
inline constexpr char kDataScheme[] = "data";
inline constexpr char kHttpScheme[] = "http";
inline constexpr char kHttpsScheme[] = "https";

class Origin {
 public:
  explicit Origin(std::string origin) : origin_(std::move(origin)) {}
  std::string Serialize() const { return origin_; }

 private:
  std::string origin_;
};
}

class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string spec) : spec_(std::move(spec)) {}
  const std::string& spec() const { return spec_; }
  bool is_empty() const { return spec_.empty(); }
  bool SchemeIs(std::string_view scheme) const { return spec_.substr(0, spec_.find(':')) == scheme; }
  bool SchemeIsBlob() const { return SchemeIs("blob"); }
  bool SchemeIsHTTPOrHTTPS() const { return SchemeIs("http") || SchemeIs("https"); }

 private:
  std::string spec_;
};

namespace base {

struct TimeDelta {
  int seconds;
};
constexpr TimeDelta Seconds(int seconds) { return {seconds}; }
constexpr TimeDelta operator+(TimeDelta a, TimeDelta b) { return {a.seconds + b.seconds}; }

template <typename Signature>
class RepeatingCallback : public std::function<Signature> {
 public:
  using std::function<Signature>::function;
  template <typename... Args>
  void Run(Args&&... args) const {
    std::function<Signature> held = *this;
    held(std::forward<Args>(args)...);
  }
};

template <typename Signature>
class OnceCallback : public std::function<Signature> {
 public:
  using std::function<Signature>::function;
  template <typename... Args>
  void Run(Args&&... args) && {
    std::function<Signature> held = std::exchange(*this, OnceCallback());
    held(std::forward<Args>(args)...);
  }
};

template <typename T>
T* Unretained(T* pointer) { return pointer; }

template <typename Method, typename Target>
auto BindRepeating(Method method, Target* target) {
  return [=](auto&&... args) { (target->*method)(std::forward<decltype(args)>(args)...); };
}
template <typename Method, typename Target>
auto BindOnce(Method method, Target* target) { return BindRepeating(method, target); }

}

namespace net {
inline constexpr int OK = 0;
inline constexpr int LOAD_VALIDATE_CACHE = 1;
struct NetworkTrafficAnnotationTag {};
constexpr NetworkTrafficAnnotationTag DefineNetworkTrafficAnnotation(const char*, const char*) { return {}; }
struct RedirectInfo {
  GURL new_url;
};
struct HttpResponseHeaders {
  int code = 200;
  int response_code() const { return code; }
};
struct ProxyChain {
  bool direct = true;
  bool is_direct() const { return direct; }
};
}

namespace network {

namespace mojom {
enum class IPAddressSpace { kLoopback, kLocal, kPublic, kUnknown };
enum class LocalNetworkAccessRequestPolicy { kAllow, kWarn, kBlock };
enum class CredentialsMode { kOmit, kSameOrigin, kInclude, kOmitBug_775438_Workaround };
enum class RequestDestination { kEmpty, kImage };
struct URLResponseHead {
  std::shared_ptr<net::HttpResponseHeaders> headers = std::make_shared<net::HttpResponseHeaders>();
  std::string mime_type = "image/png";
  IPAddressSpace remote_endpoint = IPAddressSpace::kPublic;
  net::ProxyChain proxy_chain;
  bool was_fetched_via_service_worker = false;
};
struct ClientSecurityState {
  static std::unique_ptr<ClientSecurityState> New() { return std::make_unique<ClientSecurityState>(); }
  IPAddressSpace ip_address_space = IPAddressSpace::kUnknown;
  LocalNetworkAccessRequestPolicy local_network_access_request_policy = LocalNetworkAccessRequestPolicy::kAllow;
};
}

inline mojom::IPAddressSpace Collapsed(mojom::IPAddressSpace space) {
  return space == mojom::IPAddressSpace::kUnknown ? mojom::IPAddressSpace::kPublic : space;
}
inline bool IsLessPublicAddressSpace(mojom::IPAddressSpace a, mojom::IPAddressSpace b) {
  return Collapsed(a) < Collapsed(b);
}
inline std::optional<mojom::IPAddressSpace> GetAddressSpaceFromUrl(const GURL& url) {
  const std::string& spec = url.spec();
  const size_t start = spec.find("://") + 3;
  const std::string host = spec.substr(start, spec.find_first_of(":/", start) - start);
  if (host == "localhost") return mojom::IPAddressSpace::kLoopback;
  if (host.ends_with(".local") || host.starts_with("192.168.")) return mojom::IPAddressSpace::kLocal;
  if (host.find_first_not_of("0123456789.") == std::string::npos) return mojom::IPAddressSpace::kPublic;
  return std::nullopt;
}
inline mojom::IPAddressSpace CalculateResourceAddressSpace(const GURL&, mojom::IPAddressSpace endpoint) {
  return endpoint;
}

struct ResourceRequest {
  struct TrustedParams {
    std::unique_ptr<mojom::ClientSecurityState> client_security_state;
  };
  GURL url;
  std::string method;
  int load_flags = 0;
  mojom::CredentialsMode credentials_mode = mojom::CredentialsMode::kInclude;
  mojom::RequestDestination destination = mojom::RequestDestination::kEmpty;
  std::optional<TrustedParams> trusted_params;
};

struct SharedURLLoaderFactory {};

class SimpleURLLoader {
 public:
  using OnRedirectCallback = base::RepeatingCallback<void(
      const GURL&, const net::RedirectInfo&, const mojom::URLResponseHead&, std::vector<std::string>*)>;
  using BodyCallback = base::OnceCallback<void(std::optional<std::string>)>;

  static std::unique_ptr<SimpleURLLoader> Create(std::unique_ptr<ResourceRequest> request,
                                                 const net::NetworkTrafficAnnotationTag&) {
    auto loader = std::make_unique<SimpleURLLoader>();
    loader->request = std::move(request);
    return loader;
  }
  ~SimpleURLLoader() {
    if (running == this) running = nullptr;
  }
  void SetTimeoutDuration(base::TimeDelta timeout) { timeout_seconds = timeout.seconds; }
  void SetOnRedirectCallback(const OnRedirectCallback& callback) { on_redirect = callback; }
  void DownloadToString(SharedURLLoaderFactory*, BodyCallback callback, size_t limit) {
    on_body = std::move(callback);
    max_bytes = limit;
    running = this;
  }
  int NetError() const { return net_error; }
  const mojom::URLResponseHead* ResponseInfo() const { return &head; }

  static inline SimpleURLLoader* running = nullptr;
  std::unique_ptr<ResourceRequest> request;
  OnRedirectCallback on_redirect;
  BodyCallback on_body;
  mojom::URLResponseHead head;
  size_t max_bytes = 0;
  int timeout_seconds = 0;
  int net_error = net::OK;
};

}

namespace content {

class StoragePartition {
 public:
  std::shared_ptr<network::SharedURLLoaderFactory> GetURLLoaderFactoryForBrowserProcess() {
    return std::make_shared<network::SharedURLLoaderFactory>();
  }
};

class BrowserContext {
 public:
  StoragePartition* GetDefaultStoragePartition() { return &partition_; }

 private:
  StoragePartition partition_;
};

class RenderFrameHost;

class WeakDocumentPtr {
 public:
  WeakDocumentPtr() = default;
  WeakDocumentPtr(RenderFrameHost* frame, std::weak_ptr<int> document) : frame_(frame), document_(std::move(document)) {}
  RenderFrameHost* AsRenderFrameHostIfValid() const { return document_.expired() ? nullptr : frame_; }

 private:
  RenderFrameHost* frame_ = nullptr;
  std::weak_ptr<int> document_;
};

class WebContents;

class RenderFrameHost {
 public:
  using Space = network::mojom::IPAddressSpace;
  RenderFrameHost(std::string origin, Space space) { Commit(std::move(origin), space); }
  void Commit(std::string origin, Space space) {
    url = GURL(origin + "/page");
    committed_origin = url::Origin(std::move(origin));
    head = network::mojom::URLResponseHead();
    head->remote_endpoint = space;
    document = std::make_shared<int>();
  }
  bool IsRenderFrameLive() const { return live; }
  bool IsActive() const { return active; }
  bool IsInPrimaryMainFrame() const { return is_main && active; }
  bool IsErrorDocument() const { return error; }
  const GURL& GetLastCommittedURL() const { return url; }
  const url::Origin& GetLastCommittedOrigin() const { return committed_origin; }
  const network::mojom::URLResponseHead* GetLastResponseHead() { return head ? &*head : nullptr; }
  WeakDocumentPtr GetWeakDocumentPtr() { return {this, document}; }
  BrowserContext* GetBrowserContext() const { return context; }
  void ForEachRenderFrameHost(const std::function<void(RenderFrameHost*)>& visit) {
    visit(this);
    for (auto& child : children) child->ForEachRenderFrameHost(visit);
  }

  GURL url;
  url::Origin committed_origin{""};
  std::optional<network::mojom::URLResponseHead> head;
  std::shared_ptr<int> document;
  std::vector<std::unique_ptr<RenderFrameHost>> children;
  BrowserContext* context = nullptr;
  WebContents* contents = nullptr;
  bool is_main = false;
  bool live = true;
  bool active = true;
  bool error = false;
};

class WebContents {
 public:
  WebContents(BrowserContext* context, std::string origin, RenderFrameHost::Space space)
      : main(std::move(origin), space) {
    main.context = context;
    main.contents = this;
    main.is_main = true;
  }
  static WebContents* FromRenderFrameHost(RenderFrameHost* frame) { return frame->contents; }
  RenderFrameHost* GetPrimaryMainFrame() { return &main; }
  bool IsLoading() { return loading; }

  RenderFrameHost main;
  bool loading = false;
};

}
