import Foundation
import Testing
@testable import ArdiaSync

struct RelayPullTests {
  private func client() throws -> RelaySyncClient {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.protocolClasses = [PageProtocol.self]
    return try RelaySyncClient(
      baseURL: "https://pages.stub",
      chainTag: "chain",
      deviceID: "phone",
      session: URLSession(configuration: configuration)
    )
  }

  @Test func fourPagesAndABlobEachRenewThePullTimeout() async throws {
    let start = DispatchTime(uptimeNanoseconds: 1_000_000_000)
    let deadline = SyncHost.RelayDeadline(now: start)
    let result = try await client().pull(scopeTag: "history", skipIDs: []) {
      let next = deadline.limit - 14
      deadline.advance(now: next)
    }
    #expect(deadline.limit == start + 50)
    #expect(result.present == ["op1", "op2", "op3", "op4"])
    #expect(result.items.map(\.data) == [Data([1]), Data([2]), Data([3]), Data([4])])
  }

  @Test func pushDoesNotSkipInterveningRemoteUpload() async throws {
    let relay = try client()
    let first = try await relay.pull(scopeTag: "interleaved")
    #expect(first.present == ["op1"])
    let uploaded = try await relay.push(scopeTag: "interleaved", fileID: "op3", sealed: Data([3]))
    #expect(uploaded == 3)
    let next = try await relay.pull(scopeTag: "interleaved", skipIDs: ["op3"])
    #expect(next.present == ["op1", "op2", "op3"])
    #expect(next.items.map(\.data) == [Data([2])])
  }

  @Test func repeatedPageWithNoCursorProgressFails() async throws {
    let relay = try client()
    await #expect(throws: RelaySyncError.invalidResponse) {
      try await relay.pull(scopeTag: "stuck")
    }
  }
}

private final class PageProtocol: URLProtocol {
  override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "pages.stub" }
  override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

  override func startLoading() {
    guard let url = request.url, let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil) else {
      client?.urlProtocol(self, didFailWithError: URLError(.badURL))
      return
    }
    let body: Data
    if request.httpMethod == "POST" {
      body = Data(#"{"server_seq":3}"#.utf8)
    } else if url.path.contains("/stuck/") {
      body = Data(#"{"has_more":true,"ops":[]}"#.utf8)
    } else if url.path.hasSuffix("/blobs/op2") {
      body = Data([2])
    } else {
      let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
      let since = query?.first { $0.name == "since" }?.value.flatMap { Int($0) } ?? 0
      let seq = since + 1
      let inline = seq == 2 ? "" : #","inline_b64":"\#(Data([UInt8(seq)]).base64EncodedString())""#
      let more = url.path.contains("/interleaved/") ? seq == 2 : seq < 4
      body = Data(#"{"has_more":\#(more),"ops":[{"server_seq":\#(seq),"file_id":"op\#(seq)"\#(inline)}]}"#.utf8)
    }
    client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
    client?.urlProtocol(self, didLoad: body)
    client?.urlProtocolDidFinishLoading(self)
  }

  override func stopLoading() {}
}
