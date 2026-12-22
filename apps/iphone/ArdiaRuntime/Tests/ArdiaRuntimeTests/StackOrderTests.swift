@testable import ArdiaCoreKit
import ArdiaDeck
import ArdiaDesign
import ArdiaShell
import Testing
@testable import ArdiaRuntime

@Suite("The tab you used last is on top in Stack")
struct StackOrderTests {
  @Test("Picking a tab leaves the open stack alone and puts it on top the next time, while Grid keeps its order")
  func pickedTabComesUpOnTop() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let app = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: app)
    let ids = try (1...3).map { at in
      try #require(
        try runtime.apply(.open(url: "https://\(at).example/", isPrivate: false, fromAnotherApp: false), nowMs: Int64(at)).selectedId)
    }
    app.refreshTabs()
    let deck = DeckModel(source: source, app: app)
    deck.enter(focusing: ids[2])
    let mine = { deck.tabs.map(\.id).filter(ids.contains) }
    #expect(mine() == ids)
    #expect(app.swipesByUse)

    #expect(deck.open(try #require(deck.tabs.first { $0.id == ids[0] })))
    deck.refresh()
    #expect(app.tabs.selectedId == ids[0])
    #expect(mine() == ids)

    deck.enter(focusing: ids[0])
    #expect(mine() == [ids[1], ids[2], ids[0]])
    #expect(deck.focusedTab?.id == ids[0])

    deck.layout = .grid
    #expect(mine() == ids)
    #expect(!app.swipesByUse)
    await runtime.close()
  }

  @Test("Closing the current tab makes the card under it current, not its neighbour in tab order")
  func closingTheTopCard() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let app = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: app)
    let ids = try (1...3).map { at in
      try #require(
        try runtime.apply(.open(url: "https://\(at).example/", isPrivate: false, fromAnotherApp: false), nowMs: Int64(at)).selectedId)
    }
    _ = try runtime.apply(.select(id: ids[0]), nowMs: 4)
    app.refreshTabs()
    let deck = DeckModel(source: source, app: app)
    deck.enter(focusing: ids[0])
    let mine = { deck.tabs.map(\.id).filter(ids.contains) }
    #expect(mine() == [ids[1], ids[2], ids[0]])

    deck.close(ids[0])
    #expect(mine() == [ids[1], ids[2]])
    #expect(app.tabs.selectedId == ids[2])
    deck.enter(focusing: ids[2])
    #expect(mine() == [ids[1], ids[2]])
    await runtime.close()
  }

  @Test("Grouping tabs and then closing the newest one leaves the other cards where they are")
  func closingAGroupsNewestTab() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let (runtime, _) = await scratch.openRuntime()
    let app = AppModel(core: runtime)
    let source = LiveDeckSource(runtime: runtime, model: app)
    let ids = try (1...3).map { at in
      try #require(
        try runtime.apply(.open(url: "https://\(at).example/", isPrivate: false, fromAnotherApp: false), nowMs: Int64(at)).selectedId)
    }
    app.refreshTabs()
    let deck = DeckModel(source: source, app: app)
    deck.enter(focusing: ids[2])
    let mine = { deck.tabs.map(\.id).filter(ids.contains) }
    #expect(mine() == ids)
    #expect(source.perform(.createGroup(name: "G", tabIDs: [ids[0], ids[2]])))
    deck.refresh()
    #expect(mine() == [ids[1], ids[0], ids[2]])

    deck.close(ids[2])
    #expect(mine() == [ids[1], ids[0]])
    #expect(app.tabs.selectedId == ids[0])
    await runtime.close()
  }
}
