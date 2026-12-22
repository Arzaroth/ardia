import XCTest

final class FilmSteps: XCTestCase {
  let app = XCUIApplication(bundleIdentifier: "com.shivamhwp.ardiarust")

  func testFilm() throws {
    let environment = ProcessInfo.processInfo.environment
    let data = try XCTUnwrap(environment["FILM_STEPS"].flatMap { Data(base64Encoded: $0) })
    let steps = try JSONDecoder().decode([[String]].self, from: data)
    let shots = environment["FILM_SHOTS"] ?? NSTemporaryDirectory()
    for step in steps {
      print("FILM-STEP \(step.joined(separator: " "))")
      if let problem = take(step[0], step[1], shots: shots) {
        print("FILM-PROBLEM \(step.joined(separator: " ")): \(problem)")
        return
      }
    }
    print("FILM-DONE")
  }

  func take(_ verb: String, _ value: String, shots: String) -> String? {
    switch verb {
    case "launch":
      app.launchArguments = value.split(separator: " ").map(String.init)
      app.launch()
    case "open": app.open(URL(string: "ardiarust://open?url=" + (value.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? value))!)
    case "stop": app.terminate()
    case "home": XCUIDevice.shared.press(.home)
    case "return": app.activate()
    case "enter": app.typeText("\n")
    case "type": app.typeText(value)
    case "swipe":
      let swipes = ["up": { self.app.swipeUp(velocity: .slow) }, "down": { self.app.swipeDown(velocity: .slow) }, "left": { self.app.swipeLeft() }, "right": { self.app.swipeRight() }]
      swipes[value]?()
    case "wait": Thread.sleep(forTimeInterval: Double(value) ?? 1)
    case "shot":
      do { try XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(filePath: "\(shots)-\(value).png")) } catch { return "\(error)" }
    case "absent": return find(value, seconds: 1, usable: false) == nil ? nil : "it is on screen"
    default:
      guard let element = find(value, seconds: 8, usable: verb == "tap") else {
        let seen = app.descendants(matching: .any).allElementsBoundByIndex.prefix(400).map(\.label).filter { !$0.isEmpty }
        return "not on screen, only \(Array(NSOrderedSet(array: seen)).prefix(30))"
      }
      if verb == "tap" { return tap(element) }
    }
    return nil
  }

  func tap(_ element: XCUIElement) -> String? {
    guard element.elementType == .switch else {
      element.tap()
      return nil
    }
    let before = element.value as? String
    element.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
    let deadline = Date(timeIntervalSinceNow: 3)
    while Date() < deadline {
      if element.value as? String != before { return nil }
      Thread.sleep(forTimeInterval: 0.2)
    }
    return "the switch stayed \(before ?? "as it was")"
  }

  static let operable: Set<XCUIElement.ElementType> = [.button, .cell, .link, .menuItem, .searchField, .segmentedControl, .switch, .tab, .textField]

  func find(_ label: String, seconds: TimeInterval, usable: Bool) -> XCUIElement? {
    let matches = app.descendants(matching: .any).matching(NSPredicate(format: usable ? "label BEGINSWITH %@ AND isEnabled == true" : "label BEGINSWITH %@", label))
    let deadline = Date(timeIntervalSinceNow: seconds)
    repeat {
      let shown = matches.allElementsBoundByIndex.prefix(20).filter(\.isHittable)
      if let element = shown.last(where: { Self.operable.contains($0.elementType) }) ?? shown.last { return element }
      Thread.sleep(forTimeInterval: 0.3)
    } while Date() < deadline
    return nil
  }
}
