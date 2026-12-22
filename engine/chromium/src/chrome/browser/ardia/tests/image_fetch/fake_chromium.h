#pragma once

#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace url {
inline constexpr char kHttpScheme[] = "http";
inline constexpr char kHttpsScheme[] = "https";
}

class GURL {
 public:
  GURL() = default;
  explicit GURL(std::string spec) : spec_(std::move(spec)) {}
  const std::string& spec() const { return spec_; }
  bool SchemeIs(std::string_view scheme) const {
    return spec_.substr(0, spec_.find(':')) == scheme;
  }

 private:
  std::string spec_;
};

namespace base {

struct TimeDelta {
  int seconds;
};
constexpr TimeDelta Seconds(int seconds) { return {seconds}; }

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
using RepeatingClosure = RepeatingCallback<void()>;

template <typename Function, typename Bound>
auto BindRepeating(Function function, Bound bound) {
  return [=](auto&&... args) { function(bound, args...); };
}

}

namespace net {
inline constexpr int LOAD_VALIDATE_CACHE = 1;
struct NetworkTrafficAnnotationTag {};
constexpr NetworkTrafficAnnotationTag DefineNetworkTrafficAnnotation(const char*, const char*) { return {}; }
struct RedirectInfo {
  GURL new_url;
};
}

namespace network {

namespace mojom {
enum class IPAddressSpace { kUnknown, kLoopback, kLocal, kPublic };
enum class LocalNetworkAccessRequestPolicy { kAllow, kWarn, kBlock };
enum class CredentialsMode { kOmit, kSameOrigin, kInclude, kOmitBug_775438_Workaround };
enum class RequestDestination { kEmpty, kImage };
struct URLResponseHead {};
struct ClientSecurityState {
  static std::unique_ptr<ClientSecurityState> New() { return std::make_unique<ClientSecurityState>(); }
  IPAddressSpace ip_address_space = IPAddressSpace::kUnknown;
  LocalNetworkAccessRequestPolicy local_network_access_request_policy = LocalNetworkAccessRequestPolicy::kAllow;
};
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

class SimpleURLLoader {
 public:
  using OnRedirectCallback = base::RepeatingCallback<void(
      const GURL&, const net::RedirectInfo&, const mojom::URLResponseHead&, std::vector<std::string>*)>;
  static std::unique_ptr<SimpleURLLoader> Create(std::unique_ptr<ResourceRequest> request,
                                                 const net::NetworkTrafficAnnotationTag&) {
    auto loader = std::make_unique<SimpleURLLoader>();
    loader->request = std::move(request);
    return loader;
  }
  void SetTimeoutDuration(base::TimeDelta timeout) { timeout_seconds = timeout.seconds; }
  void SetOnRedirectCallback(const OnRedirectCallback& callback) { on_redirect = callback; }

  std::unique_ptr<ResourceRequest> request;
  OnRedirectCallback on_redirect;
  int timeout_seconds = 0;
};

}
