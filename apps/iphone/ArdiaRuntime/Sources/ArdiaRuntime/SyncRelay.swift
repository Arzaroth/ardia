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

  struct Keys {
    let root: Data
    let signingSeed: Data

    init(root: Data, signingSeed: Data) throws(KeychainProblem) {
      guard root.count == 32, signingSeed.count == 32 else { throw .missing }
      self.root = root
      self.signingSeed = signingSeed
    }

    init(stored: Data) throws(KeychainProblem) {
      try self.init(root: stored.prefix(32), signingSeed: stored.dropFirst(32))
    }

    var stored: Data { root + signingSeed }
  }
}
