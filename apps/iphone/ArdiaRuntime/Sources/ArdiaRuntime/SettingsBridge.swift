import ArdiaCoreKit
import ArdiaSettings
import ArdiaShell
import Foundation

nonisolated enum SettingsBridge {
  static func coreKeys(_ settings: MobileSettings) -> [SettingsKey: SettingKey] {
    var keys: [SettingsKey: SettingKey] = [:]
    for entry in settings.all() {
      if let key = SettingsKey(rawValue: entry.name) { keys[key] = entry.key }
    }
    return keys
  }

  static func carryReaderPreferences(_ settings: MobileSettings, defaults: UserDefaults) {
    for entry in settings.all() {
      let name: String
      let value: SettingValue
      switch entry.key {
      case .readerSizeStep:
        name = "reader.step"
        guard let step = defaults.object(forKey: name) as? Int else { continue }
        value = .number(Double(step))
      case .readerSerif:
        name = "reader.serif"
        guard let serif = defaults.object(forKey: name) as? Bool else { continue }
        value = .bool(serif)
      case .readerTheme:
        name = "reader.theme"
        guard let theme = defaults.string(forKey: name) else { continue }
        value = .text(theme)
      default: continue
      }
      let marker = name + ".carried"
      if defaults.bool(forKey: marker) && entry.isExplicit {
        defaults.removeObject(forKey: name)
        defaults.removeObject(forKey: marker)
      } else if (try? settings.set(key: entry.key, value: value)) != nil {
        defaults.set(true, forKey: marker)
      }
    }
  }

  static func appValue(_ value: SettingValue, for key: SettingsKey) -> SettingsValue {
    switch (key, value) {
    case (.mediaSkipSeconds, .text(let raw)): Double(raw).map(SettingsValue.number) ?? .unset
    case (.telemetrySharing, .text(let raw)): .bool(raw == "on")
    case (_, .bool(let flag)): .bool(flag)
    case (_, .number(let number)): number.isFinite ? .number(number) : .unset
    case (_, .text(let text)): .text(text)
    case (_, .unset): .unset
    }
  }

  static func coreValue(_ value: SettingsValue, for key: SettingsKey) -> SettingValue? {
    switch (key, value) {
    case (.mediaSkipSeconds, .number(let seconds)):
      guard seconds.isFinite, [10, 15, 30].contains(Int(seconds)) else { return nil }
      return .text(String(Int(seconds)))
    case (.telemetrySharing, .bool(let on)): return .text(on ? "on" : "off")
    case (_, .bool(let flag)): return .bool(flag)
    case (_, .number(let number)): return number.isFinite ? .number(number) : nil
    case (_, .text(let text)): return .text(text)
    case (_, .unset): return .unset
    }
  }

  static func hosts(_ value: SettingValue) -> [String] {
    guard case .text(let raw) = value, raw.utf8.count <= 256 * 1024, let data = raw.data(using: .utf8),
      let hosts = try? JSONDecoder().decode([String].self, from: data)
    else { return [] }
    return hosts
  }

  static func hostsValue(_ hosts: [String]) -> SettingValue {
    guard let data = try? JSONEncoder().encode(hosts), let text = String(data: data, encoding: .utf8) else { return .text("[]") }
    return .text(text)
  }

  static func ids(_ value: SettingValue) -> [String]? {
    guard case .text(let raw) = value, let data = raw.data(using: .utf8), let ids = try? JSONDecoder().decode([String].self, from: data) else {
      return nil
    }
    return ids
  }

  static func nightShade(_ value: SettingValue) -> SiteNightShade {
    guard case .text(let raw) = value else { return .disabled }
    return SiteNightShade(rawValue: raw) ?? .disabled
  }
}
