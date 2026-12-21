import CoreGraphics
import Foundation

public final class FaviconLoader {
  public typealias Fetch = @Sendable (URL) async -> Data?

  public static let shared = FaviconLoader(store: FaviconLoader.diskStore())

  public nonisolated static let largestFile = 1024 * 1024
  nonisolated static let largestSide = 4096
  nonisolated static let shownSide = 192
  nonisolated static let mostImages = 256

  public var fetch: Fetch
  private let store: URLCache?
  private var images: [String: CGImage] = [:]
  private var order: [String] = []
  private var failed = Set<String>()
  private var loading: [String: Task<CGImage?, Never>] = [:]

  init(store: URLCache? = nil, fetch: @escaping Fetch = { _ in nil }) {
    self.store = store
    self.fetch = fetch
  }

  public func cached(for pageURL: String?) -> CGImage? {
    Self.siteHost(of: pageURL).flatMap { images[$0] }
  }

  public func load(for pageURL: String?, isPrivate: Bool) async -> CGImage? {
    guard let host = Self.siteHost(of: pageURL) else { return nil }
    if let image = images[host] { return image }
    guard !isPrivate, !failed.contains(host) else { return nil }
    if let running = loading[host] { return await running.value }
    let task = Task { () -> CGImage? in
      for address in Self.addresses(for: host) {
        if let data = await stored(at: address),
          let image = await WebImage.decode(data, shownSide: Self.shownSide, largestSide: Self.largestSide)
        { return image }
      }
      return nil
    }
    loading[host] = task
    let image = await task.value
    loading[host] = nil
    if let image { keep(image, for: host) } else { failed.insert(host) }
    return image
  }

  private func keep(_ image: CGImage, for host: String) {
    if images.updateValue(image, forKey: host) == nil { order.append(host) }
    if order.count > Self.mostImages { images[order.removeFirst()] = nil }
  }

  nonisolated static func siteHost(of pageURL: String?) -> String? {
    guard let pageURL, let url = URL(string: pageURL),
      let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http",
      let host = url.host()?.lowercased(), host.contains("."),
      !host.hasSuffix(".localhost"), !host.hasSuffix(".local"), !host.hasSuffix(".internal")
    else { return nil }
    return host
  }

  nonisolated static func addresses(for host: String) -> [URL] {
    ["/apple-touch-icon.png", "/favicon.ico"].compactMap { path in
      var address = URLComponents()
      address.scheme = "https"
      address.host = host
      address.path = path
      return address.url
    }
  }

  private func stored(at address: URL) async -> Data? {
    let request = URLRequest(url: address)
    if let kept = store?.cachedResponse(for: request)?.data { return kept }
    guard let data = await fetch(address) else { return nil }
    if let answer = HTTPURLResponse(url: address, statusCode: 200, httpVersion: nil, headerFields: nil) {
      store?.storeCachedResponse(CachedURLResponse(response: answer, data: data), for: request)
    }
    return data
  }

  static func diskStore() -> URLCache {
    URLCache.shared.removeAllCachedResponses()
    let folder = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.appending(path: "SiteIcons", directoryHint: .isDirectory)
    return URLCache(memoryCapacity: 0, diskCapacity: 8 * 1024 * 1024, directory: folder)
  }
}
