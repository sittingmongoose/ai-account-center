import SwiftUI
import AppKit
import Carbon.HIToolbox
import CCSBarCore

@MainActor
enum PanelToggleTest {
  static func run(input: String) -> Never {
    do {
      let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: Data(contentsOf: URL(fileURLWithPath: input)))
      let app = NSApplication.shared
      app.setActivationPolicy(.accessory)
      let suite = "party.sittingmongoose.aac.toggletest"
      let defaults = UserDefaults(suiteName: suite) ?? .standard
      let prefs = TrayPreferences(defaults: defaults, persist: false)
      let controller = PanelController(model: AccountsViewModel(preview: dashboard), prefs: prefs)
      var steps: [[String: Any]] = []
      func pump(_ seconds: Double) {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
          RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.05))
          while let event = app.nextEvent(matching: .any, until: Date(), inMode: .default, dequeue: true) {
            app.sendEvent(event)
          }
        }
      }
      func record(_ name: String, _ passed: Bool, _ detail: [String: Any] = [:]) {
        var entry = detail
        entry["step"] = name
        entry["passed"] = passed
        steps.append(entry)
      }
      func buttonFrame() -> NSRect {
        guard let button = controller.statusItem.button, let window = button.window else { return .zero }
        return window.convertToScreen(button.convert(button.bounds, to: nil))
      }
      func buttonCenterCG() -> CGPoint? {
        let frame = buttonFrame()
        guard !frame.isNull, frame.width > 0 else { return nil }
        return Self.appKitToCG(NSPoint(x: frame.midX, y: frame.midY))
      }
      func clickIconUntil(open expectOpen: Bool) -> Bool {
        for _ in 0..<2 {
          guard let point = buttonCenterCG() else { return false }
          Self.click(at: point)
          pump(1.0)
          if (controller.panel?.isVisible == true) == expectOpen { return true }
        }
        return false
      }
      func clickOutsideUntilClosed() -> Bool {
        for _ in 0..<2 {
          if controller.panel?.isVisible == true,
            let point = Self.desktopPointCG(avoiding: controller.panel?.frame) {
            Self.click(at: point)
            pump(1.0)
          }
          if controller.panel?.isVisible == false { return true }
        }
        return false
      }
      pump(0.5)
      record("status item is in the menu bar", buttonFrame().width > 0,
        ["buttonFrame": NSStringFromRect(buttonFrame())])

      record("clicking the menu-bar icon opens the panel",
        clickIconUntil(open: true) && controller.isOpen,
        ["isOpen": controller.isOpen])

      record("clicking it again closes the panel", clickIconUntil(open: false),
        ["isOpen": controller.isOpen])

      record("clicking it a third time opens the panel again",
        clickIconUntil(open: true) && controller.isOpen,
        ["isOpen": controller.isOpen])

      let panelFrame = controller.panel?.frame
      record("clicking outside the panel closes it", clickOutsideUntilClosed(),
        ["panelFrame": panelFrame.map { NSStringFromRect($0) } ?? ""])

      controller.open()
      pump(0.8)
      if let target = controller.panel { PanelSelfTest.escape(to: target, viaApp: true) }
      pump(0.8)
      record("Escape closes the panel", controller.panel?.isVisible == false)

      PanelSelfTest.sendHotKeyPressed()
      pump(0.8)
      let openedByKey = controller.panel?.isVisible == true
      PanelSelfTest.sendHotKeyPressed()
      pump(0.8)
      record("the Option-Command-A hot-key event toggles the panel open and closed",
        openedByKey && controller.panel?.isVisible == false)
      controller.hotKey?.unregister()
      NSStatusBar.system.removeStatusItem(controller.statusItem)

      let passed = steps.allSatisfy { $0["passed"] as? Bool == true }
      let result: [String: Any] = ["passed": passed, "steps": steps, "isolatedPreviewModel": true,
        "networkOrAccountActions": false, "syntheticMouseClicks": true,
        "desktopCaptureOrExternalAutomation": false]
      print(String(decoding: try JSONSerialization.data(withJSONObject: result, options: [.sortedKeys, .prettyPrinted]), as: UTF8.self))
      exit(passed ? 0 : 1)
    } catch {
      fputs("Panel toggle test failed to start.\n", stderr)
      exit(1)
    }
  }

  private static func appKitToCG(_ point: NSPoint) -> CGPoint {
    CGPoint(x: point.x, y: CGDisplayBounds(CGMainDisplayID()).height - point.y)
  }

  private static func desktopPointCG(avoiding panelFrame: NSRect?) -> CGPoint? {
    guard let visible = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame else { return nil }
    let candidates = [
      NSPoint(x: visible.minX + 60, y: visible.minY + 60),
      NSPoint(x: visible.maxX - 60, y: visible.minY + 60),
      NSPoint(x: visible.minX + 60, y: visible.maxY - 60),
      NSPoint(x: visible.maxX - 60, y: visible.maxY - 60),
    ]
    for candidate in candidates {
      if let frame = panelFrame, frame.contains(candidate) { continue }
      return appKitToCG(candidate)
    }
    return nil
  }

  static func click(at point: CGPoint) {
    let task = Process()
    task.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
    task.arguments = ["--click-at", "\(Int(point.x.rounded()))", "\(Int(point.y.rounded()))"]
    try? task.run()
    task.waitUntilExit()
  }

  static func clickOnce(at point: CGPoint) {
    guard let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown,
        mouseCursorPosition: point, mouseButton: .left),
      let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp,
        mouseCursorPosition: point, mouseButton: .left)
    else { return }
    down.setIntegerValueField(.mouseEventClickState, value: 1)
    up.setIntegerValueField(.mouseEventClickState, value: 1)
    down.post(tap: .cghidEventTap)
    up.post(tap: .cghidEventTap)
  }

}
