import Testing
@testable import ArdiaWeb

@Suite struct UnseenSoundTests {
  @Test(arguments: [(true, false, true), (true, true, false), (false, false, false), (false, true, false)])
  func `only sound that no element of the page explains keeps a tab in use`(pagePlays: Bool, elementPlays: Bool, mayPlay: Bool) throws {
    var sound = UnseenSound()
    let asked = sound.ask()
    let question = try #require(asked)
    #expect(sound.mayPlay)
    let settledByOne = sound.answer(question, elementPlays: elementPlays)
    #expect(!settledByOne && sound.mayPlay)
    let settledByBoth = sound.answer(question, pagePlays: pagePlays)
    #expect(settledByBoth && sound.mayPlay == mayPlay)
  }

  @Test func `one question is open at a time, and forgetting it ignores its answers`() throws {
    var sound = UnseenSound()
    let asked = sound.ask()
    let old = try #require(asked)
    let repeated = sound.ask()
    #expect(repeated == nil)
    sound.forget()
    #expect(!sound.mayPlay)
    let askedAgain = sound.ask()
    let new = try #require(askedAgain)
    let late = [sound.answer(old, pagePlays: false), sound.answer(old, elementPlays: false)]
    #expect(late == [false, false] && sound.mayPlay)
    let current = [sound.answer(new, pagePlays: true), sound.answer(new, elementPlays: false)]
    #expect(current == [false, true] && sound.mayPlay)
  }

  @Test func `a page that never answers keeps its last answer once the wait is over`() throws {
    for played in [true, false] {
      var sound = UnseenSound()
      let asked = sound.ask()
      let first = try #require(asked)
      _ = sound.answer(first, pagePlays: played)
      _ = sound.answer(first, elementPlays: false)
      let askedAgain = sound.ask()
      let hung = try #require(askedAgain)
      #expect(sound.mayPlay)
      let stopped = sound.stopWaiting(for: hung)
      #expect(stopped && sound.mayPlay == played)
      let next = sound.ask()
      #expect(next != nil)
    }
  }

  @Test func `an answer that comes after the wait still counts`() throws {
    var sound = UnseenSound()
    let asked = sound.ask()
    let question = try #require(asked)
    _ = sound.stopWaiting(for: question)
    #expect(!sound.mayPlay)
    _ = sound.answer(question, pagePlays: true)
    let settled = sound.answer(question, elementPlays: false)
    #expect(settled && sound.mayPlay)
    let stoppedLate = sound.stopWaiting(for: question)
    #expect(!stoppedLate && sound.mayPlay)
  }
}
