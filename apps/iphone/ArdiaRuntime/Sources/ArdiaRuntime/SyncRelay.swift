import ArdiaCoreKit
import Foundation

nonisolated enum SyncRelay {
  static let origin = "https://sync.ardia.dev"

  nonisolated enum Stop: String, Codable, Sendable {
    case pending
    case cleanup
  }

  @MainActor
  static func stop(
    _ pairing: SyncPairing, store: SyncPairingStore, files: ProtectedLocalStore, saved: (SyncPairing) -> Void,
    leave: () async throws -> Bool, deleteKeys: () -> Bool, forgetLocally: Bool = false
  ) async -> Bool {
    guard pairing.relayOrigin == origin else { return false }
    if forgetLocally && (pairing.relayStop != .pending || store.load() != pairing) { return false }
    var current = pairing
    do {
      if current.relayStop == nil {
        current.relayStop = .pending
        try store.save(current)
        saved(current)
      }
      if current.relayStop == .pending {
        if !forgetLocally {
          guard try await leave() else { return false }
        }
        current.relayStop = .cleanup
        try store.save(current)
        saved(current)
      }
      for file in [LocalFile.state, .journal, .snapshot, .fresh] { try files.remove(file: file) }
      return deleteKeys() && store.remove()
    } catch {
      return false
    }
  }
}

nonisolated extension SyncSecrets {
  func saveRelay(root: Data, signingSeed: Data, deviceId: String) async throws(KeychainProblem) {
    guard root.count == 32, signingSeed.count == 32 else { throw .missing }
    try await save(entropy: root, deviceId: deviceId)
    try items.write(signingSeed, to: .relayKeys(deviceId: deviceId, origin: SyncRelay.origin))
  }

  func relayStart(deviceId: String) async throws(KeychainProblem) -> (secret: Data, signingSeed: Data) {
    let item = KeychainItem.relayKeys(deviceId: deviceId, origin: SyncRelay.origin)
    let stored = try items.read(item)
    if stored.count == 64 {
      try await saveRelay(root: stored.prefix(32), signingSeed: stored.suffix(32), deviceId: deviceId)
    } else {
      guard stored.count == 32 else { throw .missing }
      _ = await migrate(deviceId: deviceId)
    }
    return (try startSecret(deviceId: deviceId), stored.suffix(32))
  }
}
