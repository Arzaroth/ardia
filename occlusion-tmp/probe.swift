import AppKit
import CoreGraphics

setvbuf(stdout, nil, _IOLBF, 0)
let start = ProcessInfo.processInfo.systemUptime
func now() -> Double { ProcessInfo.processInfo.systemUptime - start }
func log(_ line: String) { print(String(format: "%8.3f %@", now(), line)) }

let app = NSApplication.shared
app.setActivationPolicy(.regular)

func makeWindow(_ rect: NSRect, _ color: NSColor) -> NSWindow {
    let window = NSWindow(contentRect: rect, styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.backgroundColor = color
    window.collectionBehavior = [.fullScreenPrimary]
    return window
}

let main = makeWindow(NSRect(x: 100, y: 100, width: 600, height: 400), .systemRed)
let cover = makeWindow(NSRect(x: 40, y: 40, width: 760, height: 560), .systemBlue)

func saysVisible() -> Bool { main.occlusionState.contains(.visible) }
func display() -> CGDirectDisplayID? { main.screen?.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID }
func asleep() -> Bool { display().map { CGDisplayIsAsleep($0) != 0 } ?? true }
func onTop() -> Bool {
    guard main.isVisible, !main.isMiniaturized, !asleep() else { return false }
    let f = main.frame
    for (x, y) in [(0.5, 0.5), (0.1, 0.1), (0.5, 0.1), (0.9, 0.1), (0.1, 0.5), (0.9, 0.5), (0.1, 0.9), (0.5, 0.9), (0.9, 0.9)] {
        if NSWindow.windowNumber(at: NSPoint(x: f.minX + f.width * x, y: f.minY + f.height * y), belowWindowWithWindowNumber: 0) == main.windowNumber { return true }
    }
    return false
}

var wrongSince: Double?
var step = "start"
var longest: [String: Double] = [:]
var missed: [String: Int] = [:]
var last = ""
func sample() {
    let state = "says=\(saysVisible() ? "visible" : "hidden") top=\(onTop()) key=\(main.isKeyWindow) active=\(app.isActive) space=\(main.isOnActiveSpace) screen=\(main.screen != nil) displayAsleep=\(asleep())"
    if state != last { log("[\(step)] \(state)"); last = state }
    if !saysVisible() && onTop() {
        if wrongSince == nil { wrongSince = now() }
        longest[step] = max(longest[step] ?? 0, now() - wrongSince!)
    } else { wrongSince = nil }
    if saysVisible() && !onTop() { missed[step, default: 0] += 1 }
}

let local = NotificationCenter.default
for name in [NSWindow.didChangeOcclusionStateNotification, NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification, NSWindow.didChangeScreenNotification, NSWindow.didEnterFullScreenNotification, NSWindow.didExitFullScreenNotification, NSWindow.didMiniaturizeNotification, NSWindow.didDeminiaturizeNotification] {
    local.addObserver(forName: name, object: main, queue: nil) { _ in log("[\(step)] posted \(name.rawValue) says=\(saysVisible() ? "visible" : "hidden")") }
}
for name in [NSWorkspace.screensDidSleepNotification, NSWorkspace.screensDidWakeNotification, NSWorkspace.activeSpaceDidChangeNotification, NSWorkspace.didWakeNotification, NSWorkspace.sessionDidBecomeActiveNotification, NSWorkspace.sessionDidResignActiveNotification] {
    NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: nil) { _ in log("[\(step)] posted \(name.rawValue) says=\(saysVisible() ? "visible" : "hidden") top=\(onTop())") }
}

func run(_ command: String) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/sh")
    process.arguments = ["-c", command]
    try? process.run()
}
func wait(_ seconds: Double) {
    let end = now() + seconds
    while now() < end {
        while let event = app.nextEvent(matching: .any, until: Date(timeIntervalSinceNow: 0.02), inMode: .default, dequeue: true) { app.sendEvent(event) }
        sample()
    }
}
func stage(_ name: String, _ seconds: Double, _ body: () -> Void) {
    step = name
    wrongSince = nil
    body()
    wait(seconds)
    log("[\(name)] ends says=\(saysVisible() ? "visible" : "hidden") top=\(onTop())")
}

typealias Lookup = @convention(c) (AnyClass, Selector, NSPoint, Int) -> Int
let lookupSelector = NSSelectorFromString("windowNumberAtPoint:belowWindowWithWindowNumber:")
let lookup = unsafeBitCast(method_getImplementation(class_getClassMethod(NSWindow.self, lookupSelector)!), to: Lookup.self)
func timed(_ label: String, _ point: NSPoint, _ rounds: Int) {
    var times: [Double] = []
    var answers = Set<Int>()
    for _ in 0..<rounds {
        let from = ProcessInfo.processInfo.systemUptime
        answers.insert(lookup(NSWindow.self, lookupSelector, point, 0))
        times.append((ProcessInfo.processInfo.systemUptime - from) * 1000)
    }
    times.sort()
    print(String(format: "LOOKUP %@: median %.3f ms, p99 %.3f ms, longest %.3f ms, answers %@", label, times[rounds / 2], times[rounds * 99 / 100], times[rounds - 1], "\(answers.sorted())"))
}
func measure(_ label: String) {
    let point = NSPoint(x: main.frame.midX, y: main.frame.midY)
    print("own window \(main.windowNumber)")
    timed("main thread, \(label)", point, 1000)
    let done = DispatchSemaphore(value: 0)
    DispatchQueue.global().async { timed("worker thread, \(label)", point, 1000); done.signal() }
    done.wait()
}

app.finishLaunching()
if CommandLine.arguments.contains("--thread-check") {
    main.orderFront(nil)
    wait(1)
    measure("checked")
    exit(0)
}
stage("show", 2) { main.makeKeyAndOrderFront(nil); app.activate(ignoringOtherApps: true) }
measure("quiet")
let busy = (0..<ProcessInfo.processInfo.activeProcessorCount * 2).map { _ in Thread { while !Thread.current.isCancelled { _ = sin(Double.random(in: 0...1)) } } }
busy.forEach { $0.start() }
wait(0.5)
measure("CPU overloaded")
busy.forEach { $0.cancel() }
for round in 1...3 {
    stage("cover \(round)", 1.2) { cover.makeKeyAndOrderFront(nil) }
    stage("uncover \(round)", 1.2) { cover.orderOut(nil); main.makeKeyAndOrderFront(nil) }
    stage("cover then raise \(round)", 1.2) { cover.makeKeyAndOrderFront(nil); main.makeKeyAndOrderFront(nil) }
    cover.orderOut(nil)
    stage("minimise \(round)", 1.5) { main.miniaturize(nil) }
    stage("restore \(round)", 1.5) { main.deminiaturize(nil) }
    stage("restore while minimising \(round)", 2) { main.miniaturize(nil); wait(0.15); main.deminiaturize(nil) }
    stage("hide app \(round)", 1) { app.hide(nil) }
    stage("unhide app \(round)", 1.2) { app.unhide(nil); app.activate(ignoringOtherApps: true) }
    stage("full screen \(round)", 2.5) { main.toggleFullScreen(nil) }
    stage("leave full screen \(round)", 2.5) { main.toggleFullScreen(nil) }
}
for round in 1...4 {
    stage("display sleeps \(round)", 3) { run("pmset displaysleepnow") }
    stage("display wakes \(round)", 4) { run("caffeinate -u -t 2") }
}
stage("display sleeps under full screen", 3) { main.toggleFullScreen(nil); wait(1.5); run("pmset displaysleepnow") }
stage("display wakes under full screen", 4) { run("caffeinate -u -t 2") }
stage("full screen exit after wake", 2.5) { main.toggleFullScreen(nil) }
stage("covered when the display sleeps", 3) { cover.makeKeyAndOrderFront(nil); wait(0.5); run("pmset displaysleepnow") }
stage("uncovered while it is asleep", 1) { cover.orderOut(nil); main.makeKeyAndOrderFront(nil) }
stage("display wakes uncovered", 4) { run("caffeinate -u -t 2") }

print("\nLONGEST TIME ON TOP BUT CALLED HIDDEN")
for (name, seconds) in longest.sorted(by: { $0.value > $1.value }) { print(String(format: "%7.3f s  %@", seconds, name)) }
print("samples called visible while not on top: \(missed)")
