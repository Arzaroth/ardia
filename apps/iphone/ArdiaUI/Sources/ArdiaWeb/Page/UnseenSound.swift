import Foundation

nonisolated struct UnseenSound: Equatable {
  private var question: UUID?
  private var pagePlays: Bool?
  private var elementPlays: Bool?
  private(set) var mayPlay = false

  mutating func ask() -> UUID? {
    guard question == nil else { return nil }
    let id = UUID()
    self = UnseenSound()
    question = id
    mayPlay = true
    return id
  }

  mutating func answer(_ id: UUID, pagePlays: Bool) -> Bool {
    guard question == id else { return false }
    self.pagePlays = pagePlays
    return settle()
  }

  mutating func answer(_ id: UUID, elementPlays: Bool) -> Bool {
    guard question == id else { return false }
    self.elementPlays = elementPlays
    return settle()
  }

  mutating func forget() {
    self = UnseenSound()
  }

  private mutating func settle() -> Bool {
    guard let pagePlays, let elementPlays else { return false }
    self = UnseenSound()
    mayPlay = pagePlays && !elementPlays
    return true
  }
}
