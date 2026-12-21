import Foundation

nonisolated enum SyncRelay {
  static let origin = "https://sync.ardia.dev"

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
