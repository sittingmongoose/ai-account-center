import SwiftUI
import AppKit
import CCSBarCore

@main
enum CCSBarMain {
  @MainActor static func main() {
    let command: TrayLaunch
    switch TrayCommandLine.parse(Array(CommandLine.arguments.dropFirst())) {
    case .success(let launch): command = launch
    case .failure(let error):
      fputs("\(error)\n", stderr)
      exit(1)
    }
    switch command {
    case .gui: break
    case .reviewR2: ReviewR2Check.run()
    case .checkSignIn: SignInCheck.run()
    case .checkMenuBarPrefs: PreviewRenderer.checkMenuBarPrefs()
    case .checkNativeTooltips(let input): PreviewRenderer.checkNativeTooltips(input: input)
    case .checkHoverOcclusion(let input): HoverOcclusionCheck.run(input: input)
    case .checkMeterGeometry(let input): PreviewRenderer.checkMeterGeometry(input: input)
    case .checkNativePacks(let input, let output): PreviewRenderer.checkNativePacks(input: input, output: output)
    case .renderPreview(let input, let output, let options):
      PreviewRenderer.render(input: input, output: output, options: options)
    case .selfTest(let input): PanelSelfTest.run(input: input)
    case .toggleTest(let input): PanelToggleTest.run(input: input)
    case .e2e(let arguments): TrayE2E.run(arguments: arguments)
    case .clickAt(let x, let y):
      PanelToggleTest.clickOnce(at: CGPoint(x: x, y: y))
      exit(0)
    }

    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(.accessory)
    withExtendedLifetime(delegate) { app.run() }
  }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
  var controller: PanelController?

  func applicationDidFinishLaunching(_ notification: Notification) {
    let prefs = TrayPreferences.shared
    prefs.apply()
    let controller = PanelController(model: AccountsViewModel(), prefs: prefs)
    self.controller = controller
    if !launchedByLoginAgent { DispatchQueue.main.async { controller.open() } }
  }

  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
    controller?.open()
    return false
  }

  private var launchedByLoginAgent: Bool {
    ProcessInfo.processInfo.environment["XPC_SERVICE_NAME"] == "party.sittingmongoose.ccs.accounts-bar"
  }
}
