#if os(iOS)
import ArdiaDesign
import SwiftUI

struct SyncPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @Environment(\.haptics) private var haptics
  @State private var confirmingStop = false
  @State private var confirmingForget = false
  @State private var stopFailed = false
  @State private var name: String?
  @State private var nameTask: Task<Void, Never>?

  private var sync: SyncSummary { services.sync }
  private var off: Bool { !sync.isEnabled && sync.attention == .none }

  var body: some View {
    Form {
      SettingsHeroView(title: SettingsPage.sync.title, subtitle: SettingsCopy.syncHero(sync), systemImage: "macbook.and.iphone", tint: SettingsTint.blue) {
        if sync.isEnabled && sync.attention != .reset {
          Button {
            Task { await syncNow() }
          } label: {
            Label(services.isBusy.contains(.syncing) ? String(localized: "Syncing…") : String(localized: "Sync Now"), systemImage: "arrow.triangle.2.circlepath")
              .textRole(.label)
          }
          .buttonStyle(.ardia(.secondary))
          .loading(services.isBusy.contains(.syncing))
          .disabled(services.isBusy.contains(.stopping))
          .padding(.top, Spacing.tight)
        }
      }
      if sync.passwordsLeftOnPhone {
        Section {
          SettingsActionRow(title: String(localized: "Remove Passwords"), systemImage: "trash.fill", role: .destructive) { actions.run(.removePasswordsFromPhone) }
        } header: {
          Text("Passwords Are Still on This iPhone")
        } footer: {
          Text("Ardia couldn’t remove your Mac’s passwords from this iPhone. Try again.")
            .textRole(.tiny)
        }
      }
      if off || (!sync.isEnabled && sync.attention == .reset) {
        RelayConnectSection(services: services)
        Section {
          SettingsPageLink(page: .syncConnect, title: String(localized: "Use an iCloud Drive Folder"), systemImage: "folder.fill")
        }
        .disabled(services.connect.isConnecting)
        if off { whatYouGet }
      }
      switch sync.attention {
      case .folder:
        Section {
          SettingsActionRow(title: String(localized: "Choose Folder…"), systemImage: "folder.fill") { actions.run(.chooseFolder) }
        } footer: {
          Text("Choose the Ardia Sync folder again.")
            .textRole(.tiny)
        }
      case .phrase:
        Section {
          SettingsPageLink(page: .syncConnect, title: SettingsCopy.enterRecoveryPhrase)
        }
      case .reset:
        if sync.isRelay {
          Section {
            Text("Stop syncing, then enter a new pairing code from your computer.")
          }
        } else if sync.isEnabled {
          Section {
            SettingsPageLink(page: .syncConnect, title: String(localized: "Connect Again"))
          } footer: {
            Text("Your tabs stay on this iPhone.")
              .textRole(.tiny)
          }
        }
      case .none, .stalled:
        EmptyView()
      }
      if sync.isEnabled && (sync.isRelay || sync.attention != .reset) { connected }
    }
    .settingsChrome(SettingsPage.sync.title, hero: true)
    .refreshable { if sync.isEnabled { await syncNow() } }
    .alert("Couldn’t Stop Syncing", isPresented: $stopFailed) {
      Button("OK", role: .cancel) {}
    } message: {
      Text("Try again in a moment.")
    }
    .onDisappear { saveName() }
  }

  private var whatYouGet: some View {
    Section {
      feature("macbook", String(localized: "Your Computer’s Tabs"))
      feature("pin.fill", String(localized: "Pinned Tabs and Spaces"))
      feature("paperplane.fill", String(localized: "Send Tabs Both Ways"))
      feature("clock.arrow.circlepath", String(localized: "History and Bookmarks"))
    } header: {
      Text("What You Get")
    } footer: {
      Text("Only your devices can read your end-to-end encrypted data.")
        .textRole(.tiny)
    }
  }

  private func feature(_ systemImage: String, _ title: String) -> some View {
    TileLabel(title: title, systemImage: systemImage, tint: SettingsTint.blue)
  }

  @ViewBuilder
  private var connected: some View {
    if !sync.devices.isEmpty {
      Section(String(localized: "Devices")) {
        ForEach(sync.devices) { device in
          TileLabel(title: device.name, systemImage: device.systemImage, tint: SettingsTint.neutral, detail: device.lastChange)
            .lineLimit(1)
            .accessibilityElement(children: .combine)
        }
      }
    }
    Section {
      LabeledContent("Name") {
        TextField(String(localized: "Name"), text: Binding(get: { name ?? sync.deviceName }, set: { typed in
          name = typed
          nameTask?.cancel()
          nameTask = Task {
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            saveName()
          }
        }))
        .multilineTextAlignment(.trailing)
        .textInputAutocapitalization(.words)
        .submitLabel(.done)
        .onSubmit(saveName)
      }
      if sync.isRelay {
        LabeledContent("Sync Service", value: String(localized: "Ardia Sync"))
      } else {
        Button { actions.run(.chooseFolder) } label: {
          LabeledContent {
            Text(sync.folderName ?? String(localized: "Ardia Sync"))
              .foregroundStyle(SemanticColor.supporting.scheme.style)
          } label: {
            TileLabel(title: String(localized: "Folder"), systemImage: "folder.fill", tint: SettingsTint.blue)
              .foregroundStyle(SemanticColor.text.scheme.style)
          }
          .contentShape(.rect)
        }
        .buttonStyle(.ardiaRow)
      }
    } header: {
      Text("This iPhone")
    } footer: {
      Text("Your other devices will see this name.")
        .textRole(.tiny)
    }
    Section {
      SettingsActionRow(title: String(localized: "Stop Syncing…"), systemImage: "stop.circle.fill", isBusy: services.isBusy.contains(.stopping), role: .destructive) { confirmingStop = true }
        .confirmationDialog(String(localized: "Stop Syncing This Device?"), isPresented: $confirmingStop, titleVisibility: .visible) {
          Button(String(localized: "Stop Syncing"), role: .destructive) {
            Task { stopFailed = !(await actions.runAndWait(.stopSyncing)) }
          }
        } message: {
          if sync.isRelay {
            Text("To sync again, get a new pairing code from your computer.")
          } else {
            Text("To sync again, you’ll need your Mac’s code or your recovery phrase.")
          }
        }
      if sync.canForgetRelay {
        SettingsActionRow(title: String(localized: "Forget Pairing on This iPhone…"), systemImage: "trash.fill", role: .destructive) { confirmingForget = true }
          .confirmationDialog(String(localized: "Forget Pairing on This iPhone?"), isPresented: $confirmingForget, titleVisibility: .visible) {
            Button("Forget Pairing", role: .destructive) {
              Task { stopFailed = !(await actions.runAndWait(.forgetRelayPairing)) }
            }
          } message: {
            Text("Your tabs stay here, but unsent changes will be lost. Remove this iPhone from Sync on your computer. To keep retrying instead, cancel.")
          }
      }
    } footer: {
      Text("This iPhone stops syncing. Its tabs stay here.")
        .textRole(.tiny)
    }
  }

  private func syncNow() async {
    let ok = await actions.runAndWait(.syncNow)
    _ = haptics?.play(ok ? .success : .error)
  }

  private func saveName() {
    nameTask?.cancel()
    guard let typed = name?.trimmingCharacters(in: .whitespacesAndNewlines), !typed.isEmpty, typed != sync.deviceName else { return }
    name = nil
    actions.run(.setDeviceName(typed))
  }
}

private struct RelayConnectSection: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @Environment(\.haptics) private var haptics
  @State private var code = ""
  @State private var failed = false
  @State private var joining: Task<Void, Never>?

  private var connecting: Bool { joining != nil || services.connect.isConnecting }

  var body: some View {
    let footer = SettingsCopy.pairingFooter(code: code, isConnecting: connecting, failed: failed)
    Section {
      PairingCodeField(code: $code, isWarning: footer.isWarning, submit: connect)
        .disabled(connecting)
        .listRowSeparator(.hidden)
      if connecting {
        HStack(spacing: Spacing.small) {
          LoadingIndicator(.spinner)
          Text("Waiting for approval…")
            .textRole(.body)
            .frame(maxWidth: .infinity, alignment: .leading)
          if let joining {
            Button("Cancel", role: .cancel) { joining.cancel() }
              .buttonStyle(.ardia(.borderless))
          }
        }
      } else {
        Button("Connect", action: connect)
          .buttonStyle(.ardia(.primary, fullWidth: true))
          .disabled(SyncPairingCode(code) == nil)
      }
    } header: {
      Text("Pairing Code")
    } footer: {
      Text(footer.text)
        .foregroundStyle((footer.isWarning ? SemanticColor.destructive : .supporting).scheme.style)
    }
    .onChange(of: code) { _, _ in
      failed = false
      connect()
    }
    .onDisappear {
      if !services.sync.isEnabled { joining?.cancel() }
    }
  }

  private func connect() {
    guard !connecting, let pairing = SyncPairingCode(code) else { return }
    failed = false
    joining = Task {
      let connected = await actions.runAndWait(.joinRelay(pairing))
      joining = nil
      guard !Task.isCancelled else {
        code = ""
        return
      }
      failed = !connected
      _ = haptics?.play(connected ? .success : .error)
    }
  }
}

private struct PairingCodeField: View {
  @Binding var code: String
  let isWarning: Bool
  let submit: () -> Void
  @FocusState private var focused: Bool
  @ScaledMetric(relativeTo: .title2) private var height: CGFloat = 52

  var body: some View {
    let letters = Array(code)
    HStack(spacing: Spacing.tight) {
      ForEach(0..<SyncPairingCode.length, id: \.self) { index in
        Text(index < letters.count ? String(letters[index]) : " ")
          .textRole(.heading)
          .fontDesign(.monospaced)
          .minimumScaleFactor(0.5)
          .lineLimit(1)
          .frame(maxWidth: .infinity, minHeight: height)
          .background(SemanticColor.field.scheme.style, in: .rect(cornerRadius: CornerTier.control.radius, style: .continuous))
          .overlay {
            if let outline = outline(at: index, filled: letters.count) {
              RoundedRectangle(cornerRadius: CornerTier.control.radius, style: .continuous)
                .strokeBorder(outline.scheme.style, lineWidth: 2)
            }
          }
      }
    }
    .accessibilityHidden(true)
    .overlay {
      TextField("", text: Binding(get: { code }, set: { code = SyncPairingCode.typed($0) }))
        .accessibilityLabel(Text("Pairing Code"))
        .textFieldStyle(.plain)
        .foregroundStyle(.clear)
        .tint(.clear)
        .textContentType(.oneTimeCode)
        .keyboardType(.asciiCapable)
        .textInputAutocapitalization(.characters)
        .autocorrectionDisabled()
        .focused($focused)
        .submitLabel(.go)
        .onSubmit(submit)
        .frame(maxHeight: .infinity)
        .contentShape(.rect)
    }
    .privacySensitive()
    .padding(.vertical, Spacing.hairline)
  }

  private func outline(at index: Int, filled: Int) -> SemanticColor? {
    if isWarning { return .destructive }
    return focused && index == filled ? .accent : nil
  }
}

struct SyncConnectPage: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let services: any SettingsServices
  @Binding var path: [SettingsPage]
  @Environment(\.settingsActions) private var actions
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @State private var scanning = SettingsDemo.argument("ArdiaSettingsScanner") != nil
  @State private var width: CGFloat = 0

  private var progress: ConnectProgress { services.connect }

  var body: some View {
    Form {
      SettingsHeroView(title: SettingsPage.syncConnect.title, subtitle: nil, systemImage: "macbook.and.iphone", tint: SettingsTint.blue) { EmptyView() }
      Section {
        SetupStep(number: 1, title: String(localized: "Show the Code on Your Mac"), detail: SettingsCopy.macHint, progress: progress.phraseAdded ? .done : .current) {
          if progress.phraseAdded {
            let layout = dynamicTypeSize.isAccessibilitySize
              ? AnyLayout(VStackLayout(alignment: .leading, spacing: Spacing.tight))
              : AnyLayout(HStackLayout(spacing: Spacing.tight))
            layout {
              Label(String(localized: "Recovery Phrase Added"), systemImage: "checkmark.circle.fill")
                .foregroundStyle(SemanticColor.success.scheme.style)
                .textRole(.supporting)
                .fontWeight(.medium)
                .frame(maxWidth: .infinity, alignment: .leading)
              Button(String(localized: "Change")) { path.append(.syncWords) }
                .buttonStyle(.ardia(.borderless))
                .fixedSize()
            }
          } else {
            let stacked = width - 102 < 380 * Typography.fontScale(for: dynamicTypeSize)
            let layout = stacked ? AnyLayout(VStackLayout(spacing: Spacing.tight)) : AnyLayout(HStackLayout(spacing: Spacing.tight))
            layout {
              Button { scanning = true } label: {
                Label("Scan Code", systemImage: "qrcode.viewfinder")
                  .lineLimit(nil)
              }
              .buttonStyle(.ardia(.primary, fullWidth: true))
              Button { path.append(.syncWords) } label: {
                Label(SettingsCopy.enterRecoveryPhrase, systemImage: "character.cursor.ibeam")
                  .lineLimit(nil)
              }
              .buttonStyle(.ardia(.secondary, fullWidth: true))
            }
          }
        }
        SetupStep(number: 2, title: String(localized: "Choose the Ardia Sync Folder"), detail: progress.folderProblem ?? String(localized: "Choose the folder your Mac made in iCloud Drive."), progress: progress.phraseAdded ? .current : .upcoming) {
          if progress.phraseAdded {
            Button { actions.run(.chooseFolder) } label: {
              Text(progress.isConnecting ? String(localized: "Connecting…") : String(localized: "Choose Folder…"))
                .lineLimit(nil)
            }
            .buttonStyle(.ardia(.primary, fullWidth: true))
            .loading(progress.isConnecting)
          }
        }
      } footer: {
        Text("Your recovery phrase stays in this iPhone’s Keychain.")
          .textRole(.tiny)
      }
    }
    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    .animation(reduceMotion ? nil : Motion.layout.animation, value: progress.phraseAdded)
    .settingsChrome(SettingsPage.syncConnect.title, hero: true)
    .interactiveDismissDisabled(progress.isConnecting)
    .navigationBarBackButtonHidden(progress.isConnecting)
    .fullScreenCover(isPresented: $scanning) {
      ScannerCover(state: services.scanner, enterPhrase: {
        scanning = false
        path.append(.syncWords)
      }, onCode: { code in
        Task {
          if await actions.runAndWait(.scannedCode(code)) { scanning = false }
        }
      })
    }
  }
}

struct PhrasePage: View {
  let services: any SettingsServices
  @Binding var path: [SettingsPage]
  @Environment(\.settingsActions) private var actions
  @State private var text = ""

  var body: some View {
    let status = services.checkPhrase(text)
    let footer = SettingsCopy.phraseFooter(status)
    Form {
      Section {
        TextField(String(localized: "Enter your 24-word recovery phrase"), text: $text, axis: .vertical)
          .lineLimit(5...10)
          .font(.system(.body, design: .monospaced))
          .keyboardType(.asciiCapable)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .privacySensitive()
      } header: {
        HStack {
          Text("Recovery Phrase")
          Spacer()
          Text(SettingsCopy.phraseCounter(status))
            .monospacedDigit()
            .foregroundStyle((status.wordCount > status.expectedWords ? SemanticColor.destructive : .supporting).scheme.style)
        }
      } footer: {
        Text(footer.text)
          .textRole(.tiny)
          .foregroundStyle((footer.isWarning ? SemanticColor.destructive : status.isValid ? .success : .supporting).scheme.style)
          .contentTransition(.opacity)
      }
      if text.isEmpty {
        Section {
          PasteButton(payloadType: String.self) { strings in
            if let first = strings.first { text = String(first.prefix(1024)) }
          }
        }
      }
    }
    .sensoryFeedback(.success, trigger: status.isValid) { _, valid in valid }
    .settingsChrome(SettingsPage.syncWords.title)
    .toolbar {
      ToolbarItem(placement: .confirmationAction) {
        Button(String(localized: "Use Phrase")) {
          actions.run(.usePhrase(text))
          text = ""
          if !path.isEmpty { path.removeLast() }
          if path.last != .syncConnect { path.append(.syncConnect) }
        }
        .disabled(!status.isValid)
      }
    }
  }
}

struct ScannerCover: View {
  let reported: ScannerState
  let enterPhrase: () -> Void
  let onCode: (String) -> Void
  @Environment(\.dismiss) private var dismiss

  init(state: ScannerState, enterPhrase: @escaping () -> Void, onCode: @escaping (String) -> Void = { _ in }) {
    reported = state
    self.enterPhrase = enterPhrase
    self.onCode = onCode
  }

  private var state: ScannerState { PhraseScanner.state(reported: reported) }

  var body: some View {
    ZStack {
      Color.black.ignoresSafeArea()
      if state == .scanning || state == .rejected, PhraseScanner.isAvailable {
        PhraseScanner(onCode: onCode).ignoresSafeArea()
      }
      switch state {
      case .scanning, .rejected:
        VStack(spacing: Spacing.page) {
          VStack(spacing: Spacing.tight) {
            Text("Scan the Code on Your Mac").textRole(.title).foregroundStyle(.white)
            Text(SettingsCopy.macHint).textRole(.tiny).foregroundStyle(.white.opacity(0.75)).multilineTextAlignment(.center)
          }
          .padding(.horizontal, Spacing.large)
          Spacer()
          FinderCorners().frame(width: 250, height: 250)
          if state == .rejected {
            Text("Not an Ardia sync code.")
              .textRole(.supporting)
              .fontWeight(.medium)
              .foregroundStyle(SemanticPalette.onAccent.style)
              .padding(.horizontal, Spacing.page)
              .padding(.vertical, Spacing.tight)
              .background(SemanticColor.destructive.color, in: .capsule)
          }
          Spacer()
          VStack(spacing: Spacing.small) {
            Button(SettingsCopy.enterRecoveryPhrase, action: enterPhrase)
              .buttonStyle(.glass)
              .controlSize(.large)
            Button(String(localized: "Cancel")) { dismiss() }
              .foregroundStyle(.white)
              .frame(minHeight: HitTarget.minimum)
          }
        }
        .padding(.vertical, Spacing.large)
      case .denied:
        message(String(localized: "Allow Camera Access"), detail: String(localized: "Ardia needs the camera to scan the code on your Mac."), systemImage: "gearshape", action: String(localized: "Open Settings")) {
          if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
        }
      case .unavailable:
        message(String(localized: "Can’t Scan on This iPhone"), detail: String(localized: "Enter the recovery phrase from your Mac instead."), systemImage: "camera", action: SettingsCopy.enterRecoveryPhrase, run: enterPhrase)
      }
    }
    .overlay(alignment: .topLeading) {
      if state == .denied || state == .unavailable {
        Button(String(localized: "Cancel")) { dismiss() }
          .buttonStyle(.glass)
          .padding(Spacing.page)
      }
    }
    .preferredColorScheme(.dark)
  }

  private func message(_ title: String, detail: String, systemImage: String, action: String, run: @escaping () -> Void) -> some View {
    VStack(spacing: Spacing.page) {
      Image(systemName: systemImage)
        .resizable()
        .scaledToFit()
        .frame(width: 48, height: 48)
        .foregroundStyle(.white.opacity(0.8))
        .accessibilityHidden(true)
      Text(title).textRole(.title).foregroundStyle(.white)
      Text(detail).textRole(.tiny).foregroundStyle(.white.opacity(0.75)).multilineTextAlignment(.center)
      Button(action, action: run).buttonStyle(.glass).controlSize(.large)
    }
    .padding(Spacing.large)
  }
}

nonisolated struct FinderCorners: Shape {
  func path(in rect: CGRect) -> Path {
    let arm = rect.width * 0.18
    var path = Path()
    for (corner, dx, dy) in [(CGPoint(x: rect.minX, y: rect.minY), 1.0, 1.0), (CGPoint(x: rect.maxX, y: rect.minY), -1.0, 1.0), (CGPoint(x: rect.minX, y: rect.maxY), 1.0, -1.0), (CGPoint(x: rect.maxX, y: rect.maxY), -1.0, -1.0)] {
      path.move(to: CGPoint(x: corner.x, y: corner.y + dy * arm))
      path.addLine(to: corner)
      path.addLine(to: CGPoint(x: corner.x + dx * arm, y: corner.y))
    }
    return path.strokedPath(StrokeStyle(lineWidth: 3, lineCap: .round, lineJoin: .round))
  }
}
#endif
