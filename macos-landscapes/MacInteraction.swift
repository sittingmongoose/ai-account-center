import AppKit
import AVFoundation
import WebKit

extension DemoController {
    func mountControls() {
        guard usesPanel, let root = surface.superview else { return }
        let controls = MacControls()
        self.controls = controls
        controls.install(self, in: root)
        surface.pointer = { [weak self] event, location in self?.handle(event, at: location) }
    }

    func status(_ message: String) {
        guard let controls, controls.status != message else { return }
        controls.status = message
    }

    func idleHint() {
        status("Drag to turn   ·   Click a reading   ·   S sound   ·   H controls   ·   Esc quit")
    }

    func act(_ action: MacAction) {
        if action == .quit { NSApp.terminate(nil); return }
        #if MAC_TAKE_LAB
        fail("Interactive control interrupted the take")
        #else
        guard active, let controls else { return }
        if action == .controls {
            if soundOpen { soundKit?.evaluateJavaScript("document.getElementById('close').click()") }
            controls.show(controls.hidden)
            if controls.hidden { surface.window?.makeFirstResponder(nil) }
            layoutStudio()
            plan()
            return
        }
        guard setup, version > 0 else { return }
        switch action {
        case .scene(let id): select(id)
        case .step(let direction): select(MacScene.step(from: index, by: direction))
        case .rotate(let offset):
            turn += offset
            control()
        case .detail:
            resetHands()
            inspect.toggle()
            controls.detail = inspect
            control()
            audio(["focus": inspect, "cue": "tap"])
        case .tour:
            controls.touring.toggle()
            scheduleTour()
        case .replay:
            restartScene()
            scheduleTour()
        case .camera:
            if camera.pending != nil || tracking {
                camera.cancel()
                controls.requesting = false
                if tracking { stopTracker() }
                idleHint()
            } else {
                requestCamera()
            }
        case .center:
            resetHands()
            turn = 0
            control()
            if tracking {
                tracker.recenter(gestures: allowHands)
                deliveredPoseValid = false
                lastFace = CACurrentMediaTime()
                status("Centering…")
            } else { idleHint() }
            surface.recenter()
        case .hands:
            guard tracking else { status("Enable Follow first to use hand gestures."); return }
            handsOn.toggle()
            controls.hands = handsOn
            resetHands()
            tracker.configureHands(allowHands)
        case .sound:
            guard soundReady else { status("The sound mixer is still loading."); return }
            soundKit?.evaluateJavaScript("document.getElementById('sound').click()")
        case .controls, .quit: break
        }
        #endif
    }

    func scheduleTour() {
        tourTimer?.invalidate()
        tourTimer = nil
        guard controls?.touring == true, active, presentCount > 0 else { return }
        tourTimer = Timer.scheduledTimer(withTimeInterval: tourDuration, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.active, self.controls?.touring == true else { return }
                self.act(.step(1))
            }
        }
    }

    private func handle(_ event: NSEvent, at location: CGPoint) {
        guard active, version > 0 else { return }
        let pane = surface.shownFrame
        switch event.type {
        case .rightMouseDown: act(.controls)
        case .leftMouseDown:
            point += 1
            let time = Date().timeIntervalSince1970 - max(0, ProcessInfo.processInfo.systemUptime - event.timestamp)
            let press = MacPress(origin: location, time: time, id: point)
            guard let payload = press.payload(in: pane) else { return }
            drag = press
            send("press", payload)
        case .leftMouseDragged, .leftMouseUp:
            if let rotation = drag?.turn(to: location, width: pane.width) { act(.rotate(rotation)) }
            if event.type == .leftMouseUp {
                if let press = drag, press.id == point, let payload = press.payload(in: pane) { send("point", payload) }
                drag = nil
            }
        case .scrollWheel:
            let x = event.scrollingDeltaX, y = event.scrollingDeltaY
            let step = abs(x) > abs(y) ? x : y
            act(.rotate(step * (event.hasPreciseScrollingDeltas ? 0.003 : 0.06)))
        default: break
        }
    }

    #if !MAC_TAKE_LAB
    func requestCamera() {
        let token = camera.request()
        controls?.requesting = true
        status("Allow camera access to follow your head and hands.")
        Task { [weak self] in
            let permission = AVCaptureDevice.authorizationStatus(for: .video)
            let granted = permission == .notDetermined ? await AVCaptureDevice.requestAccess(for: .video) : permission == .authorized
            guard let self, camera.answer(token, allowed: granted) else { return }
            controls?.requesting = false
            if !granted {
                status("Camera access is off. Allow Landscapes in System Settings › Privacy & Security › Camera.")
            } else {
                tracker = MacFaceTracker(collectDiagnostics: config["AAC_MAC_OUT"] != nil)
                activateCamera()
            }
        }
    }

    #endif

    private func activateCamera() {
        guard controls != nil, camera.shouldStart(active: active, tracking: tracking) else { return }
        toggleTracking()
    }

    func suspend() {
        guard !benchmark, active else { return }
        active = false
        drag = nil
        scheduleTour()
        if tracking { stopTracker() }
        muteStudio()
        send("pause")
        surface.setActive(false)
    }

    func resume() {
        guard !benchmark, !active else { return }
        active = true
        presentCount = 0
        surface.setActive(true)
        syncMusic()
        plan()
        activateCamera()
    }

    func shutdown() {
        active = false
        camera.cancel()
        operations?.cancel()
        tourTimer?.invalidate()
        benchmarkDeadline?.invalidate()
        if tracking { stopTracker() }
        studioAudio.reset()
        surface.shutdown()
    }
}

extension DemoController: MacMenuOwner {
    var menuState: MacMenuState? {
        guard active, let controls else { return nil }
        return MacMenuState(scene: index, detail: inspect, touring: controls.touring, requesting: controls.requesting,
                            tracking: tracking, hands: controls.hands, controls: !controls.hidden)
    }
}

final class MacStudioView: WKWebView {
    override func hitTest(_ point: NSPoint) -> NSView? {
        alphaValue == 0 ? nil : super.hitTest(point)
    }
}
