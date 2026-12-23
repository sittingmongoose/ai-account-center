import AppKit
import WebKit

final class LandscapeWindow: NSWindow {
    weak var controller: DemoController?

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    private var mixerFocused: Bool {
        guard controller?.soundOpen == true, let mixer = controller?.soundKit, let view = firstResponder as? NSView else { return false }
        return view.isDescendant(of: mixer)
    }

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown, let controller,
           event.modifierFlags.isDisjoint(with: [.command, .option, .control]),
           let action = MacAction.key(event.charactersIgnoringModifiers ?? "", repeating: event.isARepeat, mixerFocused: mixerFocused),
           action == .quit || !controller.benchmark {
            controller.act(action)
            return
        }
        super.sendEvent(event)
    }

    override func performClose(_ sender: Any?) { NSApp.terminate(sender) }

    override func validateMenuItem(_ item: NSMenuItem) -> Bool {
        item.action == #selector(performClose(_:)) || super.validateMenuItem(item)
    }
}

final class MacRootView: NSView {
    override var isFlipped: Bool { true }
}

@MainActor
final class MacLandscapeApp: NSObject, NSApplicationDelegate, NSWindowDelegate, MacMenuOwner {
    static let name = "AAC Landscapes"
    private var window: LandscapeWindow?
    private var controller: DemoController?
    private var menu: MacMenu?
    private var waitingForPanel = false
    private lazy var audience = MacAudience { [weak self] in self?.updateFocus() }

    var menuState: MacMenuState? { controller?.menuState }
    func act(_ action: MacAction) { controller?.act(action) }

    private func panel() -> MacPanel? {
        let environment = ProcessInfo.processInfo.environment
        let pixels = MacLaunch.usesPanel(environment) ? nil : MacPanel.size(environment["AAC_MAC_PIXELS"])
        return MacPanel.builtIn()?.emulating(pixels)
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        let menu = MacMenu(name: Self.name, owner: self)
        self.menu = menu
        NSApp.mainMenu = menu.bar
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let panel = panel() else {
            Self.fail("Open the MacBook display to view \(Self.name).")
            return
        }
        let view = MacDisplayView(panel: panel)
        let window = LandscapeWindow(contentRect: panel.screen.frame, styleMask: [.borderless],
                                     backing: .buffered, defer: false, screen: panel.screen)
        let root = MacRootView(frame: CGRect(origin: .zero, size: panel.screen.frame.size))
        root.wantsLayer = true
        view.frame = root.bounds
        view.autoresizingMask = [.width, .height]
        root.addSubview(view)
        window.contentView = root
        window.title = Self.name
        window.backgroundColor = .black
        window.isOpaque = true
        window.isReleasedWhenClosed = false
        window.hasShadow = false
        window.setFrame(panel.screen.frame, display: true)
        self.window = window
        let output = ProcessInfo.processInfo.environment["AAC_MAC_OUT"].map { URL(fileURLWithPath: $0) }
            ?? Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("runs").appendingPathComponent(String(Int(Date().timeIntervalSince1970)))
        let controller = DemoController(surface: view, output: output)
        self.controller = controller
        window.controller = controller
        window.delegate = self
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
        NSApp.presentationOptions = [.hideDock, .autoHideMenuBar]
        if controller.benchmark { NSCursor.setHiddenUntilMouseMoves(true) }
        controller.launch()
        updateFocus()
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) { updateScreen() }
    func windowDidChangeBackingProperties(_ notification: Notification) { updateScreen() }
    func windowDidChangeScreen(_ notification: Notification) { updateScreen() }
    func applicationDidUnhide(_ notification: Notification) { updateScreen() }

    private func updateScreen() {
        guard let controller, let window else { return }
        guard let panel = panel() else {
            waitingForPanel = true
            controller.suspend()
            if window.isVisible { window.orderOut(nil) }
            return
        }
        if window.frame != panel.screen.frame { window.setFrame(panel.screen.frame, display: true) }
        controller.surface.panel = panel
        controller.surface.layoutSubtreeIfNeeded()
        controller.layoutStudio()
        if waitingForPanel, !NSApp.isHidden {
            waitingForPanel = false
            window.makeKeyAndOrderFront(nil)
        }
        updateFocus()
        controller.plan()
    }

    private func updateFocus() {
        guard let controller, let window else { return }
        if audience.canWatch && !waitingForPanel && NSApp.isActive && window.isVisible && window.isKeyWindow {
            controller.resume()
        } else {
            controller.suspend()
        }
    }

    func windowDidResignKey(_ notification: Notification) { controller?.suspend() }
    func windowDidBecomeKey(_ notification: Notification) { updateFocus() }
    func applicationDidResignActive(_ notification: Notification) { controller?.suspend() }
    func applicationDidBecomeActive(_ notification: Notification) { updateFocus() }
    func applicationWillTerminate(_ notification: Notification) {
        controller?.shutdown()
        #if MAC_TAKE_LAB
        exit(2)
        #endif
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    static func fail(_ message: String) {
        FileHandle.standardError.write(Data((message + "\n").utf8))
        #if MAC_TAKE_LAB
        exit(2)
        #else
        let alert = NSAlert()
        alert.messageText = name
        alert.informativeText = message
        alert.addButton(withTitle: "Quit")
        alert.runModal()
        NSApp.terminate(nil)
        #endif
    }
}

@main
enum MacLandscapeMain {
    @MainActor static func main() {
        if let path = ProcessInfo.processInfo.environment["AAC_MAC_SETTINGS"],
           let data = FileManager.default.contents(atPath: path),
           let settings = try? JSONSerialization.jsonObject(with: data) as? [String: String] {
            for (key, value) in settings where key.hasPrefix("AAC_MAC_") || key.hasPrefix("LANDSCAPE_") {
                setenv(key, value, 1)
            }
        }
        #if MAC_TAKE_LAB
        guard MacTakeRun.configure(ProcessInfo.processInfo.environment) else {
            FileHandle.standardError.write(Data("Invalid local take benchmark settings.\n".utf8))
            exit(2)
        }
        #else
        if ProcessInfo.processInfo.environment["AAC_MAC_TAKE"] != nil {
            FileHandle.standardError.write(Data("Local take requires the take lab build.\n".utf8))
            exit(2)
        }
        #endif
        let app = NSApplication.shared
        let delegate = MacLandscapeApp()
        app.delegate = delegate
        app.setActivationPolicy(.regular)
        withExtendedLifetime(delegate) { app.run() }
        #if MAC_TAKE_LAB
        exit(2)
        #endif
    }
}
