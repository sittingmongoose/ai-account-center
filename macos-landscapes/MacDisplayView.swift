import AppKit
import QuartzCore
import Metal
import IOKit.graphics

@MainActor
struct MacPanel {
    let displayID: CGDirectDisplayID
    let screen: NSScreen
    let panelPixels: CGSize
    var emulation: CGSize?
    var nativePixels: CGSize { emulation ?? panelPixels }
    let backingPixels: CGSize
    let millimeters: CGSize
    let maximumFramesPerSecond: Int
    var hdr: Bool { MacViewport.useHDR(potential: potential, reference: reference) }

    static func builtIn() -> MacPanel? {
        for screen in NSScreen.screens {
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { continue }
            let id = CGDirectDisplayID(number.uint32Value)
            guard CGDisplayIsBuiltin(id) != 0 else { continue }
            let backing = CGSize(width: screen.frame.width * screen.backingScaleFactor, height: screen.frame.height * screen.backingScaleFactor)
            let physical = CGDisplayScreenSize(id)
            guard physical.width > 0, physical.height > 0 else { continue }
            let fps = MacViewport.refresh(maximum: screen.maximumFramesPerSecond, mode: CGDisplayCopyDisplayMode(id)?.refreshRate ?? 0)
            return MacPanel(displayID: id, screen: screen, panelPixels: nativeSize(id) ?? backing, backingPixels: backing,
                            millimeters: physical, maximumFramesPerSecond: fps)
        }
        return nil
    }

    private static func nativeSize(_ id: CGDirectDisplayID) -> CGSize? {
        let options = [kCGDisplayShowDuplicateLowResolutionModes: kCFBooleanTrue] as CFDictionary
        guard let modes = CGDisplayCopyAllDisplayModes(id, options) as? [CGDisplayMode] else { return nil }
        let nativeFlag = UInt32(kDisplayModeNativeFlag)
        let native = modes.filter { $0.ioFlags & nativeFlag != 0 }.max { $0.pixelWidth * $0.pixelHeight < $1.pixelWidth * $1.pixelHeight }
        return native.map { CGSize(width: $0.pixelWidth, height: $0.pixelHeight) }
    }

    func emulating(_ pixels: CGSize?) -> MacPanel {
        var panel = self
        panel.emulation = pixels
        return panel
    }

    static func size(_ text: String?) -> CGSize? {
        let parts = (text ?? "").split(separator: "x", omittingEmptySubsequences: false).map { Double($0) ?? 0 }
        return parts.count == 2 && parts.allSatisfy({ (1...8192).contains($0) && $0.rounded() == $0 }) ? CGSize(width: parts[0], height: parts[1]) : nil
    }

    var headroom: Double { Double(screen.maximumExtendedDynamicRangeColorComponentValue) }
    var potential: Double { Double(screen.maximumPotentialExtendedDynamicRangeColorComponentValue) }
    var reference: Double { Double(screen.maximumReferenceExtendedDynamicRangeColorComponentValue) }
}

@MainActor
final class MacDisplayView: NSView, @preconcurrency CAMetalDisplayLinkDelegate {
    private let device = MTLCreateSystemDefaultDevice()
    var nativeRate = false
    private var scheduledFPS = 0
    var panel: MacPanel {
        didSet {
            needsLayout = true
            updateScreen()
            refresh()
        }
    }
    var pace: MacPace?
    var onFrame: ((Double) -> Void)?
    var pointer: ((NSEvent, CGPoint) -> Void)?

    private func forward(_ event: NSEvent) { pointer?(event, convert(event.locationInWindow, from: nil)) }
    override func mouseDown(with event: NSEvent) { forward(event) }
    override func mouseDragged(with event: NSEvent) { forward(event) }
    override func mouseUp(with event: NSEvent) { forward(event) }
    override func rightMouseDown(with event: NSEvent) { forward(event) }
    override func scrollWheel(with event: NSEvent) { forward(event) }

    private var engine: DisplayEngine?
    private var surface: CAMetalLayer?
    private var link: CAMetalDisplayLink?
    private var active = false
    private var paused = true
    private var pending = false
    private var ready = false
    private var drawing = false
    private var activation: Task<Void, Never>?
    private var latest = 0
    private var ticket = 0
    private var scene: String?
    private var preparing: Task<Void, Never>?
    private var serial = 0
    private var updates = LandscapeUpdates()
    private var plan: DisplayPlan?
    private var version = 0
    private var presentation = PresentationEpoch()
    private var sample = DisplayMetrics()
    private var soundClock = LandscapeAudioClock()
    private var moving = false
    private var size: CGSize = .zero
    private var wasVisible = false
    private var dark = true
    var emit: (([String: Any]) -> Void)?
    var supported: Bool { device?.supportsFamily(.metal4) == true }
    var presentationInfo: (Float, Double)?
    var shownFrame: CGRect { surface?.frame ?? bounds }

    init(panel: MacPanel) {
        self.panel = panel
        super.init(frame: panel.screen.frame)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
    }

    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { suspend() }
        else { needsLayout = true }
    }

    override func layout() {
        super.layout()
        guard let surface, window != nil, bounds.width > 0, bounds.height > 0 else { return }
        let pixels = panel.nativePixels
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        surface.frame = MacViewport.pane(in: bounds, emulating: panel.emulation)
        surface.contentsScale = window?.backingScaleFactor ?? panel.screen.backingScaleFactor
        if size != pixels {
            invalidatePresentation()
            size = pixels
            updates.reset = true
            updates.recenter = true
            updates.poses = DisplayPoses()
        }
        if surface.drawableSize != pixels { surface.drawableSize = pixels }
        CATransaction.commit()
        refresh()
    }

    func setActive(_ value: Bool) {
        active = value
        if value {
            needsLayout = true
            refresh()
        } else { suspend() }
    }

    @discardableResult
    func pose(_ delta: SIMD3<Float>?, capture: TimeInterval, arrival: TimeInterval) -> Bool {
        guard engine != nil, active, !paused else { return false }
        updates.poses.append(delta, capture: capture, arrival: arrival)
        refresh()
        return true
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
            guard let engine, active, !paused, command.serial > serial else {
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

    func stopSubmitting() {
        active = false
        link?.isPaused = true
    }

    func measuredLatency(_ value: Float) {
        link?.preferredFrameLatency = value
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
        layer.isOpaque = true
        layer.maximumDrawableCount = 3
        layer.framebufferOnly = true
        self.layer?.addSublayer(layer)
        surface = layer
        needsLayout = true
        let link = CAMetalDisplayLink(metalLayer: layer)
        link.delegate = self
        link.isPaused = true
        link.preferredFrameLatency = 1
        link.add(to: .main, forMode: .common)
        self.link = link
        Task(priority: .userInitiated) { [weak self] in
            do {
                let capabilities = try await engine.start(metrics: self?.pace?.metrics)
                guard let self, engine === self.engine else { return }
                self.ready = true
                self.send(["capabilities": capabilities])
                self.refresh()
            } catch { self?.fail(engine) }
        }
    }

    private func planBackdrop(in surface: CAMetalLayer) -> SIMD3<Float>? {
        let color = dark ? CGColor(srgbRed: 0.017, green: 0.031, blue: 0.052, alpha: 1) : NSColor.windowBackgroundColor.cgColor
        guard let space = surface.colorspace,
              let converted = color.converted(to: space, intent: .defaultIntent, options: nil),
              let parts = converted.components, parts.count == 4 else { return nil }
        return SIMD3(Float(parts[0]), Float(parts[1]), Float(parts[2]))
    }

    private func updateScreen() {
        guard let plan, active, !paused else { return }
        dark = plan.dark
        surface?.wantsExtendedDynamicRangeContent = plan.hdr
        scheduledFPS = MacViewport.cadence(peak: panel.maximumFramesPerSecond, fast: plan.fast, nativeRate: nativeRate)
        let fps = Float(scheduledFPS)
        link?.preferredFrameRateRange = CAFrameRateRange(minimum: min(60, fps), maximum: fps, preferred: fps)
    }

    private func stop() {
        suspend()
        link?.invalidate()
        link = nil
        engine = nil
        surface?.removeFromSuperlayer()
        surface = nil
        scene = nil
        plan = nil
        updates = LandscapeUpdates()
        size = .zero
        ticket = 0
        serial = 0
        version = 0
        ready = false
        drawing = false
        activation = nil
        pending = false
        paused = true
        moving = false
        wasVisible = false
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
        link?.isPaused = true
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
        guard ready, active, !paused, window != nil, let engine, !drawing, activation == nil else { return }
        if let scene {
            self.scene = nil
            activation = Task(priority: .userInitiated) { [weak self] in
                do {
                    try await engine.set(scene)
                    guard let self, engine === self.engine else { return }
                    self.activation = nil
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
        let requested = CACurrentMediaTime()
        guard self.link === link, active, !paused else { return }
        onFrame?(requested)
        let tick = pace?.update(version: version, hz: scheduledFPS, latency: link.preferredFrameLatency,
                                requested: requested, afterInput: CACurrentMediaTime(), deadline: update.targetTimestamp,
                                target: update.targetPresentationTimestamp, activating: self.activation != nil)
        guard !drawing else { pace?.refuse(tick, .drawing); return }
        guard scene == nil else { pace?.refuse(tick, .scene); return }
        guard ready, let engine, let plan, plan.version == version else { pace?.refuse(tick, .plan); return }
        guard let surface, let backdrop = planBackdrop(in: surface) else { pace?.refuse(tick, .surface); return }
        guard update.drawable.layer === surface, update.drawable.texture.width == Int(size.width),
              update.drawable.texture.height == Int(size.height) else { pace?.refuse(tick, .drawable); return }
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
        let headroom = plan.hdr ? panel.headroom : 1
        presentationInfo = (link.preferredFrameLatency, (update.targetPresentationTimestamp - CACurrentMediaTime()) * 1000)
        let frame = PresentedFrame(surface: PresentationSurface(drawable: update.drawable),
                                   target: update.targetPresentationTimestamp, requested: requested, dispatched: CACurrentMediaTime(),
                                   deadline: update.targetTimestamp, budgetUsesDeadline: true, plan: plan, updates: updates,
                                   headroom: headroom, maximumFPS: scheduledFPS,
                                   thermal: ProcessInfo.processInfo.thermalState, backdrop: backdrop) { [weak self] stamp, time, progress, sound in
            guard let self, self.active, !self.paused, self.presentation.token == revision,
                  let playing = self.soundClock.presented(plan, current: self.plan, at: stamp,
                                                         clock: time, progress: progress, levels: sound.levels, kind: sound.kind) else { return }
            var fields: [String: Any] = ["audioClock": time, "playing": playing, "version": plan.version,
                                         "epoch": plan.epoch ?? 0, "replay": plan.replay]
            fields["soundPresented"] = stamp
            fields["soundKind"] = sound.kind
            fields["soundTime"] = sound.time
            fields["soundPan"] = sound.pan
            fields["soundLevels"] = sound.levels
            self.send(fields)
        }
        updates = LandscapeUpdates()
        pace?.dispatch(tick, at: frame.dispatched)
        let activation = self.activation
        Task(priority: .userInitiated) { [weak self] in
            do {
                if let activation {
                    await activation.value
                    guard self?.engine === engine else { return }
                }
                let report = try await engine.draw(frame)
                guard let self, engine === self.engine else { return }
                self.drawing = false
                #if MAC_TAKE_LAB
                self.pace?.recordRaster(report.takeRaster, at: tick)
                #endif
                self.pace?.receive(tick, .init(frame: report.result?.frame, ratio: report.quality,
                                               dispatchMs: report.dispatch, cpuMs: report.cpu, committed: report.result?.committed,
                                               submittedSlackMs: report.presentSlack, returned: CACurrentMediaTime(),
                                               inFlight: report.before.inFlight, gpuThrough: report.before.gpuSamples,
                                               deliveryThrough: report.before.presentationSamples,
                                               poseAgeMs: report.poseAge, eyeMs: report.eyeTime,
                                               phases: report.result.map { _ in
                                                   .init(sceneMs: report.testPhases.x, prepMs: report.testPhases.y,
                                                         uploadMs: report.testPhases.z, encodeMs: report.testPhases.w)
                                               }), report.metrics)
                if self.active, !self.paused, self.presentation.token == revision {
                    self.report(report, plan: plan)
                    if report.pendingWork, self.active { try await engine.drawSpare(after: frame.target) }
                } else if let point = frame.updates.point {
                    self.miss(point)
                }
                self.pace?.reported(tick, at: CACurrentMediaTime())
                if self.pending { self.refresh() }
            } catch { self?.fail(engine) }
        }
    }

    private func report(_ report: LandscapeReport, plan: DisplayPlan) {
        if let id = report.pointID, let point = report.contact { send(["point": point, "id": id]) }
        guard report.result != nil else { return }
        let running = presentation.needsFrame(changing: report.changing, live: plan.live,
                                               tracking: plan.tracking, pending: pending, refining: report.result?.refining ?? false)
        let started = !wasVisible
        let changed = started || report.changing != moving
        moving = report.changing
        if started { wasVisible = true }
        if var fields = sample.collect(report, force: changed || !running) {
            #if MAC_TAKE_LAB
            fields["takeFrame"] = report.result?.frame
            #endif
            fields["changing"] = report.changing
            fields["version"] = version
            fields["epoch"] = plan.epoch ?? 0
            fields["replay"] = plan.replay
            send(fields)
        }
        if !running {
            link?.isPaused = true
            sample = DisplayMetrics()
        }
    }
}
