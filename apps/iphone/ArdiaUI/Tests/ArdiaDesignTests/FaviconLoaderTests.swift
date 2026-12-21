import CoreGraphics
import Foundation
import ImageIO
import Synchronization
import Testing
import UniformTypeIdentifiers
@testable import ArdiaDesign

@Suite struct FaviconLoaderTests {
  nonisolated final class Web: Sendable {
    let asked = Mutex<[String]>([])
    let answers: [String: Data]

    init(_ answers: [String: Data] = [:]) { self.answers = answers }

    var fetch: FaviconLoader.Fetch {
      { address in
        self.asked.withLock { $0.append(address.absoluteString) }
        return self.answers[address.absoluteString]
      }
    }
  }

  static func picture(side: Int) throws -> Data {
    let context = try #require(CGContext(
      data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
    context.fill(CGRect(x: 0, y: 0, width: side, height: side))
    let data = NSMutableData()
    let destination = try #require(CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil))
    CGImageDestinationAddImage(destination, try #require(context.makeImage()), nil)
    #expect(CGImageDestinationFinalize(destination))
    return data as Data
  }

  @Test func onlyTheSiteItselfIsAsked() async {
    let web = Web()
    let loader = FaviconLoader(fetch: web.fetch)
    #expect(await loader.load(for: "https://news.example/story?id=4", isPrivate: false) == nil)
    #expect(web.asked.withLock { $0 } == ["https://news.example/apple-touch-icon.png", "https://news.example/favicon.ico"])
    #expect(await loader.load(for: "https://news.example/other", isPrivate: false) == nil)
    #expect(web.asked.withLock { $0.count } == 2)
  }

  @Test func incognitoNeverAsksForAnIcon() async throws {
    let web = Web(["https://news.example/favicon.ico": try Self.picture(side: 32)])
    let loader = FaviconLoader(fetch: web.fetch)
    #expect(await loader.load(for: "https://news.example/", isPrivate: true) == nil)
    #expect(web.asked.withLock { $0.isEmpty })
    #expect(await loader.load(for: "https://news.example/", isPrivate: false)?.width == 32)
    #expect(await loader.load(for: "https://news.example/", isPrivate: true)?.width == 32)
    #expect(web.asked.withLock { $0.count } == 2)
  }

  @Test(arguments: ["http://router/", "http://localhost/", "https://printer.local/", "https://api.internal/", "ardia://a.example/", "data:text/html,a.example", ""])
  func otherAddressesAreNotAsked(address: String) async {
    let web = Web()
    #expect(await FaviconLoader(fetch: web.fetch).load(for: address, isPrivate: false) == nil)
    #expect(web.asked.withLock { $0.isEmpty })
  }

  static func decode(_ data: Data) async -> CGImage? {
    await WebImage.decode(data, shownSide: FaviconLoader.shownSide, largestSide: FaviconLoader.largestSide)
  }

  @Test func nothingIsAskedUntilTheAppGivesItACheckedFetch() async {
    #expect(await FaviconLoader().load(for: "https://news.example/", isPrivate: false) == nil)
  }

  @Test func aStoredIconIsNotAskedForAgain() async throws {
    let store = URLCache(memoryCapacity: 1024 * 1024, diskCapacity: 0)
    let address = "https://news.example/apple-touch-icon.png"
    let web = Web([address: try Self.picture(side: 32)])
    #expect(await FaviconLoader(store: store, fetch: web.fetch).load(for: "https://news.example/", isPrivate: false) != nil)
    #expect(await FaviconLoader(store: store, fetch: web.fetch).load(for: "https://news.example/", isPrivate: false) != nil)
    #expect(web.asked.withLock { $0 } == [address])
  }

  @Test func hugeImagesAreRefusedAndLargeOnesShrink() async throws {
    #expect(await Self.decode(try Self.picture(side: 4097)) == nil)
    #expect(await Self.decode(Data("not an image".utf8)) == nil)
    #expect(await Self.decode(try Self.picture(side: 512))?.width == FaviconLoader.shownSide)
  }

  static let sessionOwners: Set<String> = [
    "ChatGPTAccount.swift", "CustomFilterLists.swift", "ResearchPageFetcher.swift", "SearchSystem.swift", "VoiceDownload.swift",
  ]

  @Test func onlyKnownFilesOpenTheirOwnConnections() throws {
    let iphone = URL(filePath: #filePath)
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    var owners = Set<String>()
    for folder in ["App", "Extensions", "ArdiaRuntime/Sources", "ArdiaUI/Sources"] {
      let files = try #require(FileManager.default.enumerator(at: iphone.appending(path: folder), includingPropertiesForKeys: nil))
      for case let file as URL in files where file.pathExtension == "swift" {
        let text = try String(contentsOf: file, encoding: .utf8)
        #expect(!text.contains("URLSession.shared") && !text.contains("AsyncImage("), "\(file.lastPathComponent): load web images with PageImageFetcher")
        if text.contains("URLSession(configuration:") { owners.insert(file.lastPathComponent) }
      }
    }
    #expect(owners == Self.sessionOwners, "An address a page chose must load through PageImageFetcher")
  }
}
