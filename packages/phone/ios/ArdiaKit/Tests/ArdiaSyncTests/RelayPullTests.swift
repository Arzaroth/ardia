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
    let next = try await relay.pull(scopeTag: "interleaved", skipIDs: ["op1", "op3"])
    #expect(next.present == ["op1", "op2", "op3"])
    #expect(next.items.map(\.data) == [Data([2])])
  }

  @Test func deferredLogIsFetchedAgainWhenItLeavesTheKnownSet() async throws {
    let relay = try client()
    let first = try await relay.pull(scopeTag: "history")
    let known = Set(first.present)
    let waiting = try await relay.pull(scopeTag: "history", skipIDs: known)
    #expect(waiting.items.isEmpty)
    let start = DispatchTime(uptimeNanoseconds: 1_000_000_000)
    let deadline = SyncHost.RelayDeadline(now: start)
    let retry = try await relay.pull(scopeTag: "history", skipIDs: known.subtracting(["op2"])) {
      deadline.advance(now: deadline.limit - 14)
    }
    #expect(retry.present == first.present)
    #expect(retry.items.map(\.fileID) == ["op2"])
    #expect(retry.items.map(\.data) == [Data([2])])
    #expect(deadline.limit == start + 32)
  }

  @Test func missingMirroredBlobForcesAFreshListingOnRetry() async throws {
    let relay = try client()
    let first = try await relay.pull(scopeTag: "history")
    let skip = Set(first.present).subtracting(["op1"])
    await #expect(throws: RelaySyncError.unavailable) {
      try await relay.pull(scopeTag: "history", skipIDs: skip)
    }
    let retry = try await relay.pull(scopeTag: "history", skipIDs: skip)
    #expect(retry.items.map(\.fileID) == ["op1"])
    #expect(retry.items.map(\.data) == [Data([1])])
  }

  @Test func compactedLogIsNotFetchedAgain() async throws {
    let relay = try client()
    let first = try await relay.pull(scopeTag: "compacted")
    let retry = try await relay.pull(scopeTag: "compacted", skipIDs: Set(first.present).subtracting(["op2"]))
    #expect(retry.present == ["op3", "op4"])
    #expect(retry.items.isEmpty)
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
    let status = request.url?.path.hasSuffix("/blobs/op1") == true ? 404 : 200
    guard let url = request.url, let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil) else {
      client?.urlProtocol(self, didFailWithError: URLError(.badURL))
      return
    }
    let body: Data
    if status == 404 {
      body = Data(#"{"error":"not_found"}"#.utf8)
    } else if request.httpMethod == "POST" {
      body = Data(#"{"server_seq":3}"#.utf8)
    } else if url.path.contains("/stuck/") {
      body = Data(#"{"has_more":true,"ops":[]}"#.utf8)
    } else if url.query?.split(separator: "&").contains("since=4") == true {
      let floor = url.path.contains("/compacted/") ? 2 : 0
      body = Data(#"{"floor_seq":\#(floor),"head_seq":4,"ops":[]}"#.utf8)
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
