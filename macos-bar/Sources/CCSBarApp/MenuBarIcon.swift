import SwiftUI
import AppKit
import CCSBarCore

enum MenuBarIcon {
  @MainActor static let template: NSImage = {
    let image = TrayAssets.image("MenuBarTemplate")?.copy() as? NSImage
      ?? NSImage(systemSymbolName: "gauge.with.dots.needle.50percent", accessibilityDescription: "AI Account Center")
      ?? NSImage()
    image.size = NSSize(width: 16, height: 16)
    image.isTemplate = true
    return image
  }()
}

struct MenuBarSnapshot {
  var dashboard: AccountDashboard?
  var refreshFailed = false
  var signInActive = false
  var signInRepair = false
  var signInHelp = ""
}

@MainActor
final class MenuBarState: ObservableObject {
  @Published var snapshot = MenuBarSnapshot()

  func reading(_ prefs: TrayPreferences) -> MenuBarReading? {
    guard !snapshot.signInActive || snapshot.signInRepair else { return nil }
    return MenuBarReading.make(dashboard: snapshot.dashboard, provider: prefs.menuBarProvider, mode: prefs.menuBarMode,
      claudeAccountID: prefs.menuBarClaudeAccountID)
  }

  func toolTip(_ prefs: TrayPreferences) -> String {
    if signedOut { return "AI Account Center · \(snapshot.signInHelp)" }
    var text = reading(prefs).map { "AI Account Center · \($0.detail)" } ?? "AI Account Center"
    if snapshot.refreshFailed, let dashboard = snapshot.dashboard {
      let sample = AccountFormatting.date(dashboard.updatedAt).map { $0.formatted(date: .omitted, time: .shortened) } ?? "time unavailable"
      text += " · last sample \(sample)"
    }
    return text
  }

  var signedOut: Bool { snapshot.signInActive && !snapshot.signInRepair }
}

struct StatusItemLabel: View {
  @ObservedObject var menuBar: MenuBarState
  @ObservedObject var prefs: TrayPreferences

  var body: some View {
    let reading = menuBar.reading(prefs)
    HStack(spacing: 4) {
      Image(nsImage: MenuBarIcon.template).renderingMode(.template)
      if let reading {
        Text(reading.text)
          .font(Font(NSFont.menuBarFont(ofSize: 0)).weight(.medium))
          .monospacedDigit()
          .contentTransition(.numericText(value: reading.value))
          .fixedSize()
      }
    }
    .foregroundStyle(.primary)
    .padding(.horizontal, 4)
    .frame(height: NSStatusBar.system.thickness)
    .animation(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? nil : .trayValue(duration: 0.5), value: reading?.value)
    .fixedSize()
  }
}

final class PassthroughHostingView<Content: View>: NSHostingView<Content> {
  override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
