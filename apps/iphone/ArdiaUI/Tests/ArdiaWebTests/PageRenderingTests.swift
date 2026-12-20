#if canImport(UIKit) && canImport(WebKit)
import Foundation
import Observation
import Synchronization
import Testing
import WebKit
@testable import ArdiaWeb

@Suite struct PageRenderingTests {
  @Test func webViewCreationInvalidatesAnEmptyPageSlotBeforeNavigation() {
    let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "test", isPrivate: true, url: nil, title: "", session: session)
    let changed = Mutex(false)
    let initial = withObservationTracking {
      tab.webView
    } onChange: {
      changed.withLock { $0 = true }
    }
    #expect(initial == nil)
    tab.makeLive()
    let observed = changed.withLock { $0 }
    #expect(observed)
    #expect(tab.webView != nil)
    #expect(!tab.state.hasPainted)
    tab.discard()
    #expect(!tab.state.isLoaded)
  }

  @Test func freshHTTPSStaysNeutralUntilEachWebViewCommits() throws {
    let session = WebSession(snapshots: TabSnapshotStore(directory: nil), downloads: DownloadCenter(directory: nil), sessions: SessionStateStore(directory: nil))
    let tab = WebTab(id: "test", isPrivate: true, url: nil, title: "", session: session)
    defer { tab.discard() }
    let url = try #require(URL(string: "https://a.test"))
    tab.makeLive()
    let view = try #require(tab.webView)
    tab.webView(view, didStartProvisionalNavigation: nil)
    tab.updateSecurity(url: url, hasOnlySecureContent: false)
    #expect(tab.state.security == .none)
    let httpURL = try #require(URL(string: "http://a.test"))
    tab.updateSecurity(url: httpURL, hasOnlySecureContent: false)
    #expect(tab.state.security == .notSecure)
    tab.webView(view, didCommit: nil)
    #expect(tab.state.security == .none)
    tab.updateSecurity(url: url, hasOnlySecureContent: false)
    #expect(tab.state.security == .notSecure)

    tab.unload()
    tab.makeLive()
    let replacement = try #require(tab.webView)
    tab.webView(replacement, didStartProvisionalNavigation: nil)
    tab.updateSecurity(url: url, hasOnlySecureContent: false)
    #expect(tab.state.security == .none)
  }

  @Test(arguments: [false, true])
  func browsingPreservesAutomaticLinksAndJavaScript(isPrivate: Bool) throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
    defer { try? FileManager.default.removeItem(at: directory) }
    let session = WebSession(
      snapshots: TabSnapshotStore(directory: directory), downloads: DownloadCenter(directory: directory), sessions: SessionStateStore(directory: directory))
    let configuration = session.configuration(isPrivate: isPrivate)
    #expect(configuration.dataDetectorTypes == [.phoneNumber, .address, .calendarEvent, .trackingNumber, .flightNumber])
    #expect(configuration.defaultWebpagePreferences.allowsContentJavaScript)
    #expect(configuration.websiteDataStore.isPersistent != isPrivate)
    #if DEBUG
    session.skipDataDetection = true
    #expect(session.configuration(isPrivate: isPrivate).dataDetectorTypes.isEmpty)
    #endif
  }
}
#endif
