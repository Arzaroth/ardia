import Foundation

nonisolated struct UnseenSound: Equatable {
  static let answerLimit = Duration.seconds(1)

  private var question: UUID?
  private var pagePlays: Bool?
  private var elementPlays: Bool?
  private var isWaiting = false
  private var lastAnswer = false

  var mayPlay: Bool { isWaiting || lastAnswer }

  mutating func ask() -> UUID? {
    guard !isWaiting else { return nil }
    let id = UUID()
    question = id
    pagePlays = nil
    elementPlays = nil
    isWaiting = true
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

  mutating func stopWaiting(for id: UUID) -> Bool {
    guard question == id, isWaiting else { return false }
    isWaiting = false
    return true
  }

  mutating func forget() {
    self = UnseenSound()
  }

  private mutating func settle() -> Bool {
    guard let pagePlays, let elementPlays else { return false }
    self = UnseenSound()
    lastAnswer = pagePlays && !elementPlays
    return true
  }
}
