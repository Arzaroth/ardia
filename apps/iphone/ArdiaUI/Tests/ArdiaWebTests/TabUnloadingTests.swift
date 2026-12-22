import Testing
@testable import ArdiaWeb

@Suite struct TabUnloadingTests {
  @Test func `memory pressure can still unload a tab when every background tab may play sound`() {
    var tabs: [TabUnloading.Loaded] = [("old", .maySound), ("new", .maySound), ("open", .inUse)]
    #expect(TabUnloading.underMemoryPressure(oldestFirst: tabs) == ["old"])
    tabs.removeFirst()
    #expect(TabUnloading.underMemoryPressure(oldestFirst: tabs) == ["new"])
    tabs.removeFirst()
    #expect(TabUnloading.underMemoryPressure(oldestFirst: tabs).isEmpty)
  }

  @Test func `memory pressure unloads idle tabs before any that may play sound`() {
    let tabs: [TabUnloading.Loaded] = [("sound", .maySound), ("a", .idle), ("call", .inUse), ("b", .idle), ("open", .inUse)]
    #expect(TabUnloading.underMemoryPressure(oldestFirst: tabs) == ["a", "b"])
  }

  @Test func `the loaded limit holds when every background tab may play sound`() {
    let tabs: [TabUnloading.Loaded] = (1...8).map { ("\($0)", .maySound) } + [("open", .inUse)]
    #expect(TabUnloading.overLimit(6, oldestFirst: tabs) == ["1", "2", "3"])
  }

  @Test func `the loaded limit takes idle tabs first and never one in use`() {
    let tabs: [TabUnloading.Loaded] = [("sound", .maySound), ("song", .inUse), ("a", .idle), ("b", .idle), ("open", .inUse)]
    #expect(TabUnloading.overLimit(5, oldestFirst: tabs).isEmpty)
    #expect(TabUnloading.overLimit(4, oldestFirst: tabs) == ["a"])
    #expect(TabUnloading.overLimit(2, oldestFirst: tabs) == ["a", "b", "sound"])
    #expect(TabUnloading.overLimit(1, oldestFirst: tabs) == ["a", "b", "sound"])
  }
}
