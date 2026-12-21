import ArdiaCoreKit
import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("Unfinished sync stops")
struct SyncStoppingTests {
  let scratch: Scratch
  let sync: URL

  init() throws {
    scratch = try Scratch()
    sync = scratch.paths.sync
  }

  func pairing(_ id: String, ghosts: [String] = []) -> SyncPairing {
    SyncPairing(deviceId: id, deviceName: "iPhone", folderBookmark: Data([1, 2, 3]), folderName: "Ardia Sync", folderIdentity: "abc", ghosts: ghosts)
  }

  @Test func relayRestartRejectsAChangedOriginAndLeavesPendingFoldersAlone() async throws {
    defer { scratch.remove() }
    let folder = pairing("folder")
    try SyncStopping.record(folder, directory: sync)
    let store = SyncPairingStore(directory: sync)
    let relay = SyncPairing(deviceId: String(repeating: "a", count: 128), deviceName: "iPhone", relayOrigin: "https://other.example")
    try store.save(relay)
    let runtime = CoreRuntime(rulesCacheFile: scratch.rulesCache)
    let coordinator = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    await coordinator.start()
    #expect(coordinator.pairing == relay)
    #expect(coordinator.health == .needsReset)
    #expect(coordinator.session == nil)
    #expect(SyncStopping.load(directory: sync)?.pending == folder)
    #expect(LiveSettings.status(.offline, pending: 0, isRelay: true) != LiveSettings.status(.offline, pending: 0))
  }

  @Test func relayOpeningFailureKeepsThePairingForSyncNow() async throws {
    defer { scratch.remove() }
    let store = SyncPairingStore(directory: sync)
    var relay = SyncPairing(deviceId: "phone", deviceName: "iPhone", relayOrigin: SyncRelay.origin)
    try store.save(relay)
    let runtime = CoreRuntime(rulesCacheFile: scratch.rulesCache)
    await runtime.close()
    let coordinator = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    await coordinator.start()
    #expect(coordinator.health == .offline)
    #expect(coordinator.session == nil)
    #expect(store.load() == relay)
    let failed = LiveSettings.status(.offline, pending: 0, isRelay: true, hasSession: false)
    #expect(failed != LiveSettings.status(.offline, pending: 0, isRelay: true))
    relay.deviceName = "Renamed iPhone"
    try store.save(relay)
    #expect(await coordinator.cycleNow() == false)
    #expect(coordinator.pairing == relay)
    #expect(coordinator.health == .offline)
  }

  @Test func offlineRelayStopKeepsHistoryAndRetriesOnRestart() async throws {
    defer { scratch.remove() }
    let store = SyncPairingStore(directory: sync)
    let relay = SyncPairing(deviceId: String(repeating: "a", count: 128), deviceName: "iPhone", relayOrigin: SyncRelay.origin)
    try store.save(relay)
    let folder = pairing("folder")
    try SyncStopping.record(folder, directory: sync)
    let local = ProtectedLocalStore(directory: sync.appending(path: "Relay"))
    let history = Data("pending history".utf8)
    try local.write(file: .state, bytes: history)
    try local.write(file: .journal, bytes: history)
    let inbox = scratch.paths.legacyPhoneInbox
    try FileManager.default.createDirectory(at: inbox.deletingLastPathComponent(), withIntermediateDirectories: true)
    let incomplete = Data("[".utf8)
    try incomplete.write(to: inbox)
    let runtime = CoreRuntime(rulesCacheFile: scratch.rulesCache)
    await runtime.close()
    let first = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    await first.start()
    #expect(await first.stop() == false)
    #expect(!first.isHeldByLegacyInbox)
    let stopped = try #require(store.load())
    #expect(stopped.deviceId == relay.deviceId)
    #expect(stopped.relayStop == .pending)
    let restarted = SyncCoordinator(runtime: runtime, paths: scratch.paths, deviceName: "iPhone")
    await restarted.start()
    restarted.setDeviceName("Ignored")
    #expect(restarted.pairing == stopped)
    #expect(restarted.health == .offline)
    #expect(restarted.session == nil)
    #expect(!restarted.isHeldByLegacyInbox)
    #expect(try Data(contentsOf: inbox) == incomplete)
    #expect(store.load() == stopped)
    #expect(try local.read(file: .state) == history)
    #expect(try local.read(file: .journal) == history)
    #expect(SyncStopping.load(directory: sync)?.pending == folder)
  }

  @Test func explicitLocalResetOnlyForgetsThePendingRelayPairing() async throws {
    defer { scratch.remove() }
    let store = SyncPairingStore(directory: sync)
    var relay = SyncPairing(deviceId: "phone", deviceName: "iPhone", relayOrigin: SyncRelay.origin)
    let files = ProtectedLocalStore(directory: sync.appending(path: "Relay"))
    let damaged = Data("unreadable".utf8)
    try files.write(file: .state, bytes: damaged)
    try store.save(relay)
    let folder = pairing("folder")
    try SyncStopping.record(folder, directory: sync)
    func reset(_ current: SyncPairing) async -> Bool {
      await SyncRelay.stop(
        current, store: store, files: files, saved: { saved in #expect(saved.relayStop == .cleanup) },
        leave: { Issue.record("Local reset cannot open damaged credentials"); return false },
        deleteKeys: { store.load()?.relayStop == .cleanup }, forgetLocally: true)
    }
    #expect(await reset(relay) == false)
    let pending = await SyncRelay.stop(
      relay, store: store, files: files, saved: { _ in }, leave: { throw KeychainProblem.missing },
      deleteKeys: { Issue.record("Automatic stop cannot discard changes"); return false })
    #expect(!pending)
    relay = try #require(store.load())
    #expect(relay.relayStop == .pending)
    var stale = relay
    stale.deviceId = "previous"
    #expect(await reset(stale) == false)
    #expect(try files.read(file: .state) == damaged)
    #expect(await reset(relay))
    #expect(store.load() == nil)
    #expect(try files.read(file: .state) == nil)
    #expect(SyncStopping.load(directory: sync)?.pending == folder)
  }

  @Test func relayCleanupRequiresConfirmedLeaveAndResumesWithoutKeys() async throws {
    defer { scratch.remove() }
    let store = SyncPairingStore(directory: sync)
    let relay = SyncPairing(deviceId: "phone", deviceName: "iPhone", relayOrigin: SyncRelay.origin)
    try store.save(relay)
    let files = ProtectedLocalStore(directory: sync.appending(path: "Relay"))
    let history = Data("pending history".utf8)
    try files.write(file: .journal, bytes: history)
    var leaves = 0
    var deletions = 0
    for attempt in 1...4 {
      let restarted = SyncPairingStore(directory: sync)
      let current = try #require(restarted.load())
      let finished = await SyncRelay.stop(
        current, store: restarted, files: files, saved: { saved in #expect(store.load() == saved) },
        leave: {
          #expect(store.load()?.relayStop == .pending)
          leaves += 1
          if attempt == 2 { throw KeychainProblem.unavailable }
          return attempt >= 3
        },
        deleteKeys: {
          #expect(store.load()?.relayStop == .cleanup)
          deletions += 1
          return attempt == 4
        })
      let journal = try files.read(file: .journal)
      #expect(journal == (attempt < 3 ? history : nil))
      #expect(finished == (attempt == 4))
      #expect(leaves == min(attempt, 3))
      #expect(deletions == max(0, attempt - 2))
    }
    #expect(store.load() == nil)
  }

  @Test("A second stop keeps the first device as a ghost")
  func secondStopKeepsFirstAsGhost() throws {
    defer { scratch.remove() }
    try SyncStopping.record(pairing("first", ghosts: ["old"]), directory: sync)
    try SyncStopping.record(pairing("second", ghosts: ["older"]), directory: sync)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending?.deviceId == "second")
    #expect(stopping.ghosts == ["first", "old", "older"])
    #expect(stopping.deviceIds == ["second", "first", "old", "older"])
  }

  @Test("Ghosts added later keep the pending stop")
  func ghostsKeepPending() throws {
    defer { scratch.remove() }
    try SyncStopping.ghost([], directory: sync)
    #expect(SyncStopping.load(directory: sync) == nil)
    try SyncStopping.record(pairing("pending"), directory: sync)
    try SyncStopping.ghost(["pending", "elsewhere", "elsewhere", "../bad"], directory: sync)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending?.deviceId == "pending")
    #expect(stopping.ghosts == ["elsewhere"])
  }

  @Test("A landed stop forgets the device but keeps the ghosts for the next pairing")
  func landedKeepsGhosts() throws {
    defer { scratch.remove() }
    try SyncStopping.record(pairing("pending", ghosts: ["ghost"]), directory: sync)
    try SyncStopping.landed("someone-else", directory: sync)
    #expect(SyncStopping.load(directory: sync)?.pending?.deviceId == "pending")
    try SyncStopping.landed("pending", directory: sync)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending == nil)
    #expect(stopping.ghosts == ["ghost"])
  }

  @Test("A landed stop with no ghosts leaves no file behind")
  func landedAloneClears() throws {
    defer { scratch.remove() }
    try SyncStopping.record(pairing("pending"), directory: sync)
    try SyncStopping.landed("pending", directory: sync)
    #expect(!FileManager.default.fileExists(atPath: sync.appending(path: SyncStopping.file).path(percentEncoded: false)))
  }

  @Test("Ghost lists stay unique, valid and short")
  func ghostsAreBounded() {
    let ids = (0..<40).map { "id\($0)" } + ["id39", "", "a/b", String(repeating: "x", count: 65)]
    let kept = SyncStopping.unique(ids, excluding: "id0")
    #expect(kept.count == SyncStopping.mostGhosts)
    #expect(kept.last == "id39")
    #expect(!kept.contains("id0"))
  }

  @Test("A damaged or foreign stopping file is ignored")
  func damagedFileIsIgnored() throws {
    defer { scratch.remove() }
    try FileManager.default.createDirectory(at: sync, withIntermediateDirectories: true)
    let file = sync.appending(path: SyncStopping.file)
    try Data("{\"version\":2,\"ghosts\":[]}".utf8).write(to: file)
    #expect(SyncStopping.load(directory: sync) == nil)
    try Data("{\"version\":1,\"ghosts\":[\"ok\",\"../no\"],\"pending\":{\"version\":1,\"deviceId\":\"../x\",\"deviceName\":\"i\",\"folderBookmark\":\"AAAA\",\"folderName\":\"f\",\"folderIdentity\":\"\",\"chainSeen\":false,\"ghosts\":[]}}".utf8).write(to: file)
    let stopping = try #require(SyncStopping.load(directory: sync))
    #expect(stopping.pending == nil)
    #expect(stopping.ghosts == ["ok"])
  }
}
