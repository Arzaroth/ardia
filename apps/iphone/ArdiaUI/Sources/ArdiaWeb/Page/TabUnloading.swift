nonisolated enum TabUse: Equatable {
  case idle
  case maySound
  case inUse
}

nonisolated enum TabUnloading {
  typealias Loaded = (id: String, use: TabUse)

  static func underMemoryPressure(oldestFirst tabs: [Loaded]) -> [String] {
    let idle = tabs.filter { $0.use == .idle }
    let unloading = idle.isEmpty ? tabs.filter { $0.use == .maySound }.prefix(1) : idle[...]
    return unloading.map(\.id)
  }

  static func overLimit(_ limit: Int, oldestFirst tabs: [Loaded]) -> [String] {
    let candidates = tabs.filter { $0.use == .idle } + tabs.filter { $0.use == .maySound }
    return candidates.prefix(max(tabs.count - limit, 0)).map(\.id)
  }
}
