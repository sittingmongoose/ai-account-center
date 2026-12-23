import UIKit
import WebKit

extension UIScreen {
    var displayHeadroom: DisplayHeadroom {
        DisplayHeadroom(current: currentEDRHeadroom, potential: potentialEDRHeadroom)
    }
}

@MainActor
final class HologramDisplay {
    private let command: DisplayCommand
    private weak var scene: UIWindowScene?
    private weak var screen: UIScreen?
    private var refresh: Task<Void, Never>?
    private let frame: WKFrameInfo
    private let origin: DashboardOrigin
    private var link: CADisplayLink?
    private var pending: UUID?
    private var cadence = DisplayCadence()

    init(command: DisplayCommand, frame: WKFrameInfo, origin: DashboardOrigin) {
        self.command = command
        self.frame = frame
        self.origin = origin
    }

    func resume() {
        guard link == nil, refresh == nil, pending == nil else { return }
        checkPage()
    }

    func updateScreen() {
        let presenting = frame.webView?.window?.windowScene
        guard presenting !== scene || presenting?.screen !== screen else { return }
        pause()
        if presenting != nil { resume() }
    }

    func pause() {
        refresh?.cancel()
        refresh = nil
        scene = nil
        screen = nil
        link?.invalidate()
        link = nil
        pending = nil
        cadence = DisplayCadence()
    }

    private func start(in scene: UIWindowScene) {
        let target = Target(self)
        let selector = #selector(Target.tick(_:))
        link = scene.displayLink(target: target, selector: selector)
        let maximum = Float(min(120, scene.screen.maximumFramesPerSecond))
        link?.preferredFrameRateRange = CAFrameRateRange(minimum: min(60, maximum), maximum: maximum, preferred: maximum)
        link?.add(to: .main, forMode: .common)
    }

    private func checkPage(hz: Double? = nil) {
        guard let browser = frame.webView, origin.matches(browser.url),
              let presenting = browser.window?.windowScene else { return pause() }
        if scene != nil, scene !== presenting || screen !== presenting.screen { return updateScreen() }
        scene = presenting
        screen = presenting.screen
        let id = UUID()
        pending = id
        var detail = presenting.screen.displayHeadroom.detail
        detail["generation"] = command.generation
        detail["hz"] = hz
        browser.callAsyncJavaScript("""
            if (window !== window.top || location.origin !== address || document.hidden ||
                window.aacHologramDisplay !== detail.generation) return false;
            if (window.aacNativeHinge) {
                window.aacNativeHinge.currentEDRHeadroom = detail.currentEDRHeadroom;
                window.aacNativeHinge.potentialEDRHeadroom = detail.potentialEDRHeadroom;
            }
            window.dispatchEvent(new CustomEvent('aac-native-display', {detail}));
            return true;
            """, arguments: ["address": origin.address, "detail": detail],
            in: frame, in: .page) { [weak self] result in
                guard let self, self.pending == id else { return }
                self.pending = nil
                guard case .success(let value) = result, value as? Bool == true,
                      let scene = self.frame.webView?.window?.windowScene else { return self.pause() }
                guard scene === self.scene, scene.screen === self.screen else { return self.updateScreen() }
                if self.command.fast, self.link == nil { self.start(in: scene) }
                if self.link == nil {
                    self.refresh = Task { [weak self] in
                        try? await Task.sleep(for: .seconds(1), tolerance: .milliseconds(100))
                        guard !Task.isCancelled else { return }
                        self?.checkPage()
                    }
                }
            }
    }

    @MainActor
    private final class Target: NSObject {
        weak var display: HologramDisplay?

        init(_ display: HologramDisplay) {
            self.display = display
        }

        @objc func tick(_ link: CADisplayLink) {
            guard let display, display.link === link else { return link.invalidate() }
            guard display.pending == nil, let hz = display.cadence.tick(at: CACurrentMediaTime()) else { return }
            display.checkPage(hz: hz)
        }
    }
}
