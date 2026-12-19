import UIKit
import WebKit
import QuartzCore
import Metal

@MainActor
final class DashboardSurface: UIView {
    let browser: WKWebView
    let display = DisplayView()

    init(browser: WKWebView) {
        self.browser = browser
        super.init(frame: .zero)
        browser.isOpaque = false
        browser.backgroundColor = .clear
        browser.scrollView.backgroundColor = .clear
        display.isUserInteractionEnabled = false
        addSubview(display)
        addSubview(browser)
    }

    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        display.frame = bounds
        browser.frame = bounds
    }
}

#if canImport(MetalFX)
@MainActor
final class DisplayView: UIView, @preconcurrency CAMetalDisplayLinkDelegate {
    private let device = MTLCreateSystemDefaultDevice()
    private var engine: DisplayEngine?
    private var surface: CAMetalLayer?
    private var link: CAMetalDisplayLink?
    private var active = false
    private var paused = true
    private var pending = false
    private var ready = false
    private var drawing = false
    private var latest = 0
    private var ticket = 0
    private var scene: String?
    private var preparing: Task<Void, Never>?
    private var serial = 0
    private var updates = LandscapeUpdates()
    private var plan: DisplayPlan?
    var poseStatusOnly: Bool { engine != nil && active && !paused && plan?.tracking == true && plan?.poseStatusOnly == true }
    private var version = 0
    private var presentation = PresentationEpoch()
    private var idle: Task<Void, Never>?
    private var lastHeadroom: Double?
    private var sample = DisplayMetrics()
    private var soundClock = LandscapeAudioClock()
    private var moving = false
    private var size: CGSize = .zero
    private var wasVisible = false
    var emit: (([String: Any]) -> Void)?
    var supported: Bool { device?.supportsFamily(.metal4) == true }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { suspend() }
        else { setNeedsLayout() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let surface, let screen = window?.windowScene?.screen, bounds.width > 0, bounds.height > 0 else { return }
        let scale = screen.nativeScale
        let pixels = CGSize(width: (bounds.width * scale).rounded(), height: (bounds.height * scale).rounded())
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        surface.frame = bounds
        surface.contentsScale = scale
        if size != pixels {
            invalidatePresentation()
            size = pixels
            surface.drawableSize = pixels
            updates.reset = true
            updates.recenter = true
            updates.poses = DisplayPoses()
        }
        CATransaction.commit()
        refresh()
    }

    func setActive(_ value: Bool) {
        active = value
        if value {
            setNeedsLayout()
            refresh()
        } else { suspend() }
    }

    func pose(_ delta: SIMD3<Float>?, capture: TimeInterval, arrival: TimeInterval) {
        guard engine != nil, active, !paused else { return }
        updates.poses.append(delta, capture: capture, arrival: arrival)
        refresh()
    }

    func recenter() {
        guard engine != nil else { return }
        updates.poses = DisplayPoses()
        updates.recenter = true
        refresh()
    }

    func receive(_ command: LandscapeMessage) {
        if command.action == .open {
            guard supported, command.id > latest else { return }
            stop()
            ticket = command.id
            latest = ticket
            open()
            return
        }
        guard command.id == ticket, engine != nil else { return }
        switch command.action {
        case .open: return
        case .stop: stop(); return
        case .pause:
            paused = true
            suspend()
            return
        case .plan:
            guard let next = command.plan, next.version == version else { return }
            if plan?.layout != next.layout || plan?.replay != next.replay || plan?.epoch != next.epoch {
                invalidatePresentation()
            }
            if plan?.layout != next.layout { updates.layout = next.layout }
            paused = false
            if next.ambience != true { soundClock = LandscapeAudioClock() }
            if plan?.resolution != command.plan?.resolution || plan?.hinge != command.plan?.hinge ||
                plan?.gap != command.plan?.gap || plan?.replay != command.plan?.replay {
                updates.reset = true
            }
            plan = next
            updateScreen()
        case .prepare:
            guard let engine, active, !paused, presentation.visible, command.serial > serial else {
                send(["prepared": command.serial])
                return
            }
            serial = command.serial
            preparing?.cancel()
            preparing = Task(priority: .utility) { [weak self] in
                await engine.prepare(command.data, serial: command.serial)
                guard !Task.isCancelled, let self, engine === self.engine, self.serial == command.serial else { return }
                self.send(["prepared": command.serial])
            }
            return
        case .set:
            preparing?.cancel()
            preparing = nil
            invalidatePresentation()
            scene = command.data
            updates.restart = false
            version += 1
        case .control: updates.control = command.data
        case .press, .point:
            guard let point = command.point else { return }
            guard presentation.visible, active, !paused else {
                if command.action == .point { miss(point) }
                return
            }
            let age = point.pressedAt.map { max(0, Date().timeIntervalSince1970 - $0) } ?? 0
            let stamp = CACurrentMediaTime() - age
            if command.action == .press, let time = point.pressedAt {
                updates.press = (time, stamp)
            } else {
                if let pending = updates.point { miss(pending) }
                updates.point = point
                updates.pointTime = stamp
            }
        case .restart:
            invalidatePresentation()
            updates.restart = true
        }
        refresh()
    }

    func shutdown() {
        stop()
        latest = 0
    }

    private func send(_ fields: [String: Any]) {
        guard ticket > 0 else { return }
        var detail = fields
        detail["generation"] = ticket
        emit?(detail)
    }

    private func open() {
        let engine = DisplayEngine()
        self.engine = engine
        let layer = CAMetalLayer()
        layer.device = device
        layer.pixelFormat = .rgba16Float
        layer.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)
        layer.isOpaque = false
        layer.maximumDrawableCount = 3
        layer.framebufferOnly = true
        self.layer.addSublayer(layer)
        surface = layer
        setNeedsLayout()
        let link = CAMetalDisplayLink(metalLayer: layer)
        link.delegate = self
        link.isPaused = true
        link.preferredFrameLatency = 1
        link.add(to: .main, forMode: .common)
        self.link = link
        Task(priority: .userInitiated) { [weak self] in
            do {
                let capabilities = try await engine.start()
                guard let self, engine === self.engine else { return }
                self.ready = true
                self.send(["capabilities": capabilities])
                self.refresh()
            } catch { self?.fail(engine) }
        }
    }

    private func updateScreen() {
        guard let plan else { return }
        backgroundColor = plan.dark ? UIColor(red: 0.017, green: 0.031, blue: 0.052, alpha: 1) : .systemBackground
        surface?.wantsExtendedDynamicRangeContent = plan.hdr
        let peak = Float(min(120, window?.windowScene?.screen.maximumFramesPerSecond ?? 120))
        let fps = plan.fast ? peak : min(30, peak)
        link?.preferredFrameRateRange = CAFrameRateRange(minimum: min(60, fps), maximum: fps, preferred: fps)
    }

    private func stop() {
        suspend()
        link?.invalidate()
        link = nil
        engine = nil
        surface?.removeFromSuperlayer()
        surface = nil
        backgroundColor = .clear
        scene = nil
        plan = nil
        updates = LandscapeUpdates()
        size = .zero
        ticket = 0
        serial = 0
        version = 0
        ready = false
        drawing = false
        pending = false
        paused = true
        moving = false
        wasVisible = false
        lastHeadroom = nil
    }

    private func miss(_ point: LandscapePoint) {
        send(["point": "null", "id": point.id])
    }

    private func invalidatePresentation() {
        presentation.invalidate()
        if let pending = updates.point { miss(pending) }
        updates.point = nil
        updates.press = nil
    }

    private func suspend() {
        preparing?.cancel()
        preparing = nil
        if let engine, serial > 0 {
            Task { [serial] in await engine.discard(serial) }
        }
        invalidatePresentation()
        wasVisible = false
        idle?.cancel()
        idle = nil
        link?.isPaused = true
        isHidden = true
        updates.reset = true
        updates.recenter = true
        updates.poses = DisplayPoses()
        sample = DisplayMetrics()
        soundClock = LandscapeAudioClock()
        surface?.wantsExtendedDynamicRangeContent = false
    }

    private func fail(_ renderer: DisplayEngine) {
        guard engine === renderer else { return }
        send(["error": true])
        stop()
    }

    private func refresh() {
        pending = true
        guard ready, active, !paused, window != nil, let engine, !drawing else { return }
        idle?.cancel()
        idle = nil
        if let scene {
            self.scene = nil
            drawing = true
            Task(priority: .userInitiated) { [weak self] in
                do {
                    try await engine.set(scene)
                    guard let self, engine === self.engine else { return }
                    self.drawing = false
                    self.refresh()
                } catch { self?.fail(engine) }
            }
        } else if plan?.version == version, size.width > 0, size.height > 0 {
            if link?.isPaused == true {
                updateScreen()
                link?.isPaused = false
            }
        }
    }

    func metalDisplayLink(_ link: CAMetalDisplayLink, needsUpdate update: CAMetalDisplayLink.Update) {
        guard self.link === link, active, !paused, !drawing, ready, let engine, let plan, plan.version == version,
              let screen = window?.windowScene?.screen, let surface,
              update.drawable.layer === surface, update.drawable.texture.width == Int(size.width),
              update.drawable.texture.height == Int(size.height) else { return }
        drawing = true
        pending = false
        let revision = presentation.token
        if !presentation.visible {
            update.drawable.addPresentedHandler { [weak self] frame in
                let stamp = frame.presentedTime
                Task { @MainActor in
                    guard let self, self.active, !self.paused,
                          self.presentation.presented(revision, at: stamp) else { return }
                    self.send(["presented": true, "version": plan.version,
                               "epoch": plan.epoch ?? 0, "replay": plan.replay])
                }
            }
        }
        let headroom = plan.hdr ? screen.displayHeadroom.current : 1
        lastHeadroom = headroom
        let frame = PresentedFrame(surface: PresentationSurface(drawable: update.drawable),
                                   target: update.targetPresentationTimestamp, plan: plan, updates: updates,
                                   headroom: headroom, maximumFPS: screen.maximumFramesPerSecond,
                                   thermal: ProcessInfo.processInfo.thermalState) { [weak self] stamp, time, progress, sound in
            guard let self, self.active, !self.paused, self.presentation.token == revision,
                  let playing = self.soundClock.presented(plan, current: self.plan, at: stamp,
                                                         clock: time, progress: progress, levels: sound.levels, kind: sound.kind) else { return }
            var fields: [String: Any] = ["audioClock": time, "playing": playing, "version": plan.version,
                                         "epoch": plan.epoch ?? 0, "replay": plan.replay]
            fields["soundKind"] = sound.kind
            fields["soundTime"] = sound.time
            fields["soundPan"] = sound.pan
            fields["soundLevels"] = sound.levels
            self.send(fields)
        }
        updates = LandscapeUpdates()
        Task(priority: .userInitiated) { [weak self] in
            do {
                let report = try await engine.draw(frame)
                guard let self, engine === self.engine else { return }
                self.drawing = false
                if self.active, !self.paused, self.presentation.token == revision {
                    self.report(report, plan: plan)
                } else if let point = frame.updates.point {
                    self.miss(point)
                }
                if self.pending { self.refresh() }
            } catch { self?.fail(engine) }
        }
    }

    private func report(_ report: LandscapeReport, plan: DisplayPlan) {
        if let id = report.pointID, let point = report.contact { send(["point": point, "id": id]) }
        guard let result = report.result else { return }
        isHidden = false
        let running = presentation.needsFrame(changing: report.changing, live: plan.live,
                                               tracking: plan.tracking, pending: pending, refining: result.refining)
        let started = !wasVisible
        let changed = started || report.changing != moving
        moving = report.changing
        if started { wasVisible = true }
        if var fields = sample.collect(report, force: changed || !running) {
            fields["changing"] = report.changing
            fields["version"] = version
            fields["epoch"] = plan.epoch ?? 0
            fields["replay"] = plan.replay
            send(fields)
        }
        if !running {
            link?.isPaused = true
            sample = DisplayMetrics()
            if plan.hdr { checkIdleHeadroom() }
        }
    }

    private func checkIdleHeadroom() {
        idle?.cancel()
        idle = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(1)) } catch { return }
            guard let self, !Task.isCancelled, self.active, !self.paused,
                  let screen = self.window?.windowScene?.screen else { return }
            if self.lastHeadroom != screen.displayHeadroom.current { self.refresh() }
            else { self.checkIdleHeadroom() }
        }
    }
}

#else
@MainActor
final class DisplayView: UIView {
    let supported = false
    let poseStatusOnly = false
    var emit: (([String: Any]) -> Void)?
    func receive(_ message: LandscapeMessage) {}
    func shutdown() {}
    func setActive(_ value: Bool) {}
    func recenter() {}
    func pose(_ delta: SIMD3<Float>?, capture: TimeInterval, arrival: TimeInterval) {}
}
#endif
