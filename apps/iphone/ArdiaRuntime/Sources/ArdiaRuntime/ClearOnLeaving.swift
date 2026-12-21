import ArdiaCoreKit
import ArdiaShell
import ArdiaWeb
import Foundation

final class ClearOnLeaving {
  private enum Place { case unknown, inFront, away }

  private let runtime: CoreRuntime
  private weak var model: AppModel?
  private let web: WebSession
  private let background: any BackgroundWork
  private let forgetsStoredBrowsing: () async -> Bool
  private var place = Place.unknown

  init(
    runtime: CoreRuntime, model: AppModel, web: WebSession, background: any BackgroundWork,
    forgetsStoredBrowsing: @escaping () async -> Bool
  ) {
    self.runtime = runtime
    self.model = model
    self.web = web
    self.background = background
    self.forgetsStoredBrowsing = forgetsStoredBrowsing
  }

  func coreOpened() {
    if place == .inFront { becameActive() }
  }

  func becameActive() {
    place = .inFront
    try? runtime.client?.clearOnExit.becameActive()
  }

  func left() {
    place = .away
    guard let clearing = runtime.client?.clearOnExit, let attempt = clearing.beginLeaving() else { return }
    let waitsForVideo = web.mayFloatVideo
    if !waitsForVideo { closeTabs() }
    background.run(named: "ardia.clear-on-exit") { [self] in
      if waitsForVideo {
        try? await Task.sleep(for: MediaDeparture.floatGrace)
        guard !web.isFloatingVideo, clearing.isCurrent(attempt: attempt) else { return }
        closeTabs()
      }
      let sessionGone = await runtime.forgetSession()
      let restGone = await forgetsStoredBrowsing()
      _ = try? clearing.finish(attempt: attempt, everythingGone: sessionGone && restGone)
    }
  }

  private func closeTabs() {
    _ = try? runtime.applyMobile(.forgetAll)
    web.closeAllPages()
    model?.forgetSession()
  }
}
