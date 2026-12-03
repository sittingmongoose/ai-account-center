import SwiftUI
import AppKit
import CCSBarCore

enum TrayAppearance: String, CaseIterable, Identifiable {
  case light, dark, auto
  var id: String { rawValue }
  var title: String { ["light": "Light", "dark": "Dark", "auto": "Auto"][rawValue]! }
  var symbol: String { ["light": "sun.max", "dark": "moon", "auto": "circle.lefthalf.filled"][rawValue]! }
  var nsAppearance: NSAppearance? {
    switch self {
    case .light: return NSAppearance(named: .aqua)
    case .dark: return NSAppearance(named: .darkAqua)
    case .auto: return nil
    }
  }
}

@MainActor
final class TrayPreferences: ObservableObject {
  static let shared = TrayPreferences()
  private let defaults: UserDefaults
  private let persist: Bool

  @Published var appearance: TrayAppearance {
    didSet { if persist { defaults.set(appearance.rawValue, forKey: Keys.appearance) }; apply() }
  }
  @Published var menuBarProvider: String {
    didSet { if persist { defaults.set(menuBarProvider, forKey: Keys.menuBarSource) } }
  }
  @Published var menuBarClaudeAccountID: String? {
    didSet {
      if persist {
        if let id = menuBarClaudeAccountID, !id.isEmpty { defaults.set(id, forKey: Keys.menuBarClaudeAccount) }
        else { defaults.removeObject(forKey: Keys.menuBarClaudeAccount) }
      }
    }
  }
  @Published var menuBarMode: MenuBarMode {
    didSet { if persist { defaults.set(menuBarMode.rawValue, forKey: Keys.menuBarMode) } }
  }
  @Published var openShortcutEnabled: Bool {
    didSet { if persist { defaults.set(openShortcutEnabled, forKey: Keys.openShortcut) } }
  }

  enum Keys {
    static let appearance = "aac.tray.appearance"
    static let menuBarSource = "aac.tray.menuBarSource"
    static let menuBarClaudeAccount = "aac.tray.menuBarClaudeAccount"
    static let menuBarMode = "aac.tray.menuBarMode"
    static let openShortcut = "aac.tray.openShortcutEnabled"
  }

  init(defaults: UserDefaults = .standard, persist: Bool = true) {
    self.defaults = defaults
    self.persist = persist
    appearance = TrayAppearance(rawValue: defaults.string(forKey: Keys.appearance) ?? "") ?? .auto
    let storedProvider = defaults.string(forKey: Keys.menuBarSource) ?? ""
    menuBarProvider = storedProvider.isEmpty ? "codex" : storedProvider
    let storedClaude = defaults.string(forKey: Keys.menuBarClaudeAccount)
    menuBarClaudeAccountID = storedClaude?.isEmpty == false ? storedClaude : nil
    menuBarMode = MenuBarMode(rawValue: defaults.string(forKey: Keys.menuBarMode) ?? "") ?? .remaining
    openShortcutEnabled = defaults.object(forKey: Keys.openShortcut) as? Bool ?? true
  }

  func apply() {
    NSApplication.shared.appearance = appearance.nsAppearance
  }
}
