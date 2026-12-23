import AppKit
import AVFoundation
import IOKit.pwr_mgt
import simd
import WebKit

@MainActor
final class DemoController {
    typealias Message = [String: Any]
    static weak var instance: DemoController?

    let config = ProcessInfo.processInfo.environment
    private lazy var lookKeys = LandscapeLooks.keys(config)
    private lazy var looks = LandscapeLooks(lookKeys)
    let surface: MacDisplayView
    let benchmark: Bool
    let usesPanel: Bool
    var tracker: MacFaceTracker
    #if MAC_TAKE_LAB
    let take = MacTakeRun()
    #endif
    var captureCadence = CaptureCadence()
    let output: URL
    let sequence = MacScene.order
    var controls: MacControls?
    var tourDuration = 0.0
    var tourTimer: Timer?
    var camera = CameraIntent()
    var drag: MacPress?
    static let presentationTimeout: TimeInterval = 20
    var benchmarkDeadline: Timer?
    private var finishCode: Int32?
    var benchmarkIndex = 0
    var benchmarkStart = 0.0
    var legStart: Double?
    var refreshed = false
    var resolution: DisplayPlan.Resolution {
        didSet { if resolution != oldValue { plan() } }
    }
    var scenes = [String: Message]()
    var updates = [[String: Message]]()
    var logFile: FileHandle?
    var turn = 0.0
    var inspect = false
    var tracking = false
    var setup = false
    var version = 0
    var replay = 0
    var prepared = 0
    var pending: Message?
    var index = 0
    var displayMode = "auto"
    let detected = Double(ProcessInfo.processInfo.environment["AAC_MAC_HINGE"] ?? "") ?? 180.0
    let emulated: MacEmulatedGlass?
    var layout = ""
    var presentCount = 0
    var fpsCount = 0
    var activation = 0
    var began = 0.0
    var handDelays = [Double]()
    var active = true
    var operations: Task<Void, Never>?
    var suite = [String]()
    private var closeUps = [Bool]()
    var runLength = 10.0
    var simulated = false
    var studyArm = ""
    var handsOn = true
    var handTurn = 0.0
    var handLift = 0.0
    var handSpread = 0.0
    var handChannel = 0
    lazy var studioAudio = StudioAudio(self)
    var soundKit: WKWebView?
    var soundReady = false
    var soundOpen = false {
        didSet {
            guard oldValue != soundOpen else { return }
            layoutStudio()
            if controls != nil { plan() }
        }
    }
    var didStartMix = false
    var soundOn = false
    var soundWorld = false
    var soundEpoch = 0
    var soundFrames = 0
    var point = 0
    var refreshAt = 0.0
    var cameraFrames = 0
    var poseCount = 0
    var poseAges = [Double]()
    var cameraSteps = [Float]()
    var previousSample: SIMD3<Float>?
    var previousTime = 0.0
    var recognitionCount = 0
    var shapes = [String: Int]()
    var gestureCount = 0
    var handDeliveries = [String: Int]()
    var guardTransitions = 0
    var framingCounts = [String: Int]()
    var lastFace = 0.0
    var consecutiveFaces = 0
    var recentPalm = 0.0
    var deliveredPoseValid = false
    var seatOrigin: SIMD3<Float>?
    var cameraMode = ""
    var loggedGeometry = false
    let reversed = false
    let manualEye = 0.0
    var cameraSeat: ((TimeInterval) -> SIMD3<Float>)?
    var referenceClock: ReferenceLeanClock?
    var idleAssertion: IOPMAssertionID = 0
    private var timeline: MacTimeline?

    var studio: Bool { usesPanel || config["LANDSCAPE_LIST"] == nil || config["LANDSCAPE_LAB"] == "1" }
    let travelSetting = "gentle"
    let depthMoves = ["Normal", "Flip", "Smooth", "Anchor", "Pulse"]
    let distances = [0.5, 1.0, 2.0, 3.0, 6.0, 12.0, 20.0]
    let frequencies = [0.5, 0.6, 1.0, 1.5]
    let shapeChoice = 0
    let motion = 0
    let travel = 0
    let tempo = 0
    var guide: Bool { config["LANDSCAPE_GUIDE"] == "1" }
    var aligning: Bool { benchmark && !studio && guide && activation == 1 }
    var drawing: String { sequence[index] }
    var stage: String {
        guard !usesPanel else { return "flat" }
        return displayMode == "auto" ? ((90...150).contains(detected) ? "duo" : "flat") : displayMode
    }
    var reduceMotion: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
    var canCompare: Bool { studio && !aligning && stage == "duo" && !reduceMotion }
    var allowHands: Bool { handsOn && (!studio || (!aligning && !soundOpen)) }
    var effectiveAngle: Double {
        let raw = detected >= 158 ? 105 : max(90, min(150, detected))
        let trim = Double(config["LANDSCAPE_TRIM"] ?? "") ?? 0
        return max(90, min(150, (measuredMount ? DuoGlass.opticalOpening(raw) : raw) + trim))
    }
    var measuredMount: Bool {
        (90...150).contains(detected) && emulated?.glass.cameraOnTop == true
    }
    var cameraPlacement: CameraMount {
        let onTop = emulated?.glass.cameraOnTop ?? true
        return CameraMount(["mode": stage, "auto": true, "angle": effectiveAngle, "camera": onTop ? "top" : "floor", "viewingEye": "both", "sightBias": 0, "mirror": reversed])
    }
    var surfaceBounds: CGRect { emulated?.screen ?? surface.bounds }

    init(surface: MacDisplayView, output: URL) {
        benchmark = MacLaunch.benchmark(config)
        usesPanel = MacLaunch.usesPanel(config)
        resolution = MacLaunch.resolution(config)
        tracker = MacFaceTracker(collectDiagnostics: benchmark || config["AAC_MAC_OUT"] != nil)
        emulated = usesPanel ? nil : MacEmulatedGlass(config)
        self.surface = surface
        self.output = output
    }

    func launch() {
        DemoController.instance = self
        guard let url = Bundle.main.url(forResource: "tour", withExtension: "json"),
              let bytes = try? Data(contentsOf: url),
              let demo = try? JSONSerialization.jsonObject(with: bytes) as? Message,
              let samples = demo["samples"] as? [String: Message],
              sequence.allSatisfy({ samples[$0] != nil }),
              let changes = demo["updates"] as? [[String: Message]], !changes.isEmpty,
              let seconds = demo["seconds"] as? Double, seconds > 0 else {
            fail("Landscape samples unavailable.")
            return
        }
        scenes = samples
        updates = changes
        tourDuration = seconds
        if benchmark || config["AAC_MAC_OUT"] != nil {
            do {
                try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
                let metrics = output.appendingPathComponent("metrics.jsonl")
                try Data().write(to: metrics)
                logFile = try FileHandle(forWritingTo: metrics)
                timeline = MacTimeline(panel: surface.panel, file: output.appendingPathComponent("timeline.jsonl"))
                timeline?.start()
            } catch { fail("Cannot write Mac metrics."); return }
        }
        displayMode = config["LANDSCAPE_LAYOUT"] ?? "auto"
        suite = (config["LANDSCAPE_LIST"] ?? "").split(separator: ",").map(String.init)
        guard let views = MacLaunch.closeUps(config, visits: suite.count) else {
            fail("Select an overview or close-up for each scene in the tour.")
            return
        }
        closeUps = views
        runLength = max(3, Double(config["LANDSCAPE_SECONDS"] ?? "10") ?? 10)
        if !suite.isEmpty, config["LANDSCAPE_PACE"] == "1" {
            guard let pace = MacPace(visits: suite.count, seconds: runLength, readiness: Self.presentationTimeout,
                                     peak: surface.panel.maximumFramesPerSecond) else {
                fail("Invalid Mac timing capture duration.")
                return
            }
            surface.pace = pace
        }
        mountControls()
        log(["macLaunch": MacTimeline.describe(surface.panel), "environment": config.filter { $0.key.hasPrefix("LANDSCAPE_") }])
        surface.emit = { [weak self] event in self?.received(event) }
        mountAudio()
        if let raw = config["LANDSCAPE_CAPACITY"] {
            guard let length = Int(raw) else { fail("Invalid capacity sample count"); return }
            capacity(length)
            return
        }
        guard surface.supported else { fail("Metal 4 unavailable"); return }
        surface.setActive(active)
        send("open")
    }

    func capacity(_ length: Int) {
        setup = true
        let names = suite.compactMap { name -> (String, String)? in
            guard let subject = scenes[name] else { return nil }
            return (name, json(subject))
        }
        guard names.count == suite.count, !names.isEmpty else { fail("Invalid landscape list"); return }
        let hz = Int(config["LANDSCAPE_HZ"] ?? "") ?? 150
        let pixels = surface.panel.nativePixels
        let panel = usesPanel ? CapacityTrial.Panel(width: Int(pixels.width), height: Int(pixels.height), layout: makeLayout()) : nil
        let scale = Double(config["LANDSCAPE_FIXED"] ?? "") ?? (usesPanel ? 1 : 0.6)
        let depth = Int(config["LANDSCAPE_QUEUE"] ?? "") ?? 3
        let limit = Float(config["LANDSCAPE_LIMIT"] ?? "") ?? (usesPanel ? Float(max(1, surface.panel.headroom)) : 2.5222)
        log(["capacityStart": length, "hz": hz, "ratio": scale, "depth": depth, "limit": limit])
        operations = Task { [weak self] in
            do {
                let result = try await Task.detached(priority: .userInitiated) {
                    try CapacityTrial.run(names, samples: length, hz: hz, ratio: scale, limit: limit, depth: depth, panel: panel)
                }.value
                guard let self else { exit(2) }
                try result.write(to: self.output.appendingPathComponent("capacity.jsonl"), options: .atomic)
                self.log(["complete": "capacity"])
                self.finish(0)
            } catch {
                self?.log(["error": "capacity \(error)"])
                self?.finish(2)
            }
        }
    }

    func json(_ object: Message) -> String {
        String(decoding: try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]), as: UTF8.self)
    }

    func finish(_ code: Int32) {
        guard let pace = surface.pace else { finishCapture(code); return }
        guard finishCode == nil else {
            if code != 0 { finishCode = code }
            return
        }
        finishCode = code
        benchmarkDeadline?.invalidate()
        surface.stopSubmitting()
        pace.drain { [self] in finishCapture(finishCode ?? 2) }
    }

    private func finishCapture(_ code: Int32) {
        try? logFile?.synchronize()
        timeline?.stop()
        if tracking { stopTracker() }
        if idleAssertion != 0 { IOPMAssertionRelease(idleAssertion) }
        if let pace = surface.pace {
            do {
                guard try pace.write(to: output.appendingPathComponent("pace.jsonl")) else {
                    FileHandle.standardError.write(Data("Incomplete Mac timing capture.\n".utf8))
                    exit(2)
                }
            } catch {
                FileHandle.standardError.write(Data("Cannot write Mac timing capture.\n".utf8))
                exit(2)
            }
        }
        #if MAC_TAKE_LAB
        if code == 0 {
            guard let measurement = take.measurement, let logFile, let policy = take.policy,
                  let pace = surface.pace, let origin = measurement["sourceStart"] as? Double,
                  let duration = measurement["duration"] as? Double,
                  pace.measuredTake(policy, origin: origin, duration: duration) else { exit(2) }
            log(["complete": suite[0], "take": measurement, "samples": take.load.samples])
            do { try logFile.synchronize() } catch { exit(2) }
        }
        #endif
        exit(code)
    }

    func log(_ fields: Message) {
        guard logFile != nil else { return }
        var row = fields
        if cameraSeat != nil { row["seatClock"] = "camera" }
        referenceClock?.record(into: &row)
        #if MAC_TAKE_LAB
        row["trackingSource"] = "macReplay"
        row["takeStarted"] = take.started
        #endif
        row["name"] = drawing
        row["run"] = activation
        row["now"] = CACurrentMediaTime()
        row["since"] = CACurrentMediaTime() - began
        row["policy"] = resolution.rawValue
        row["layout"] = stage
        row["hinge"] = detected
        row["opticalAngle"] = effectiveAngle
        row["angle"] = turn
        if studio {
            row["inspectRequested"] = inspect
            row["spreadRequested"] = handSpread
            row["alignment"] = aligning
            row["controlsFaded"] = false
        }
        if studio { row["headTravel"] = "Gentle" }
        row["thermal"] = ProcessInfo.processInfo.thermalState.rawValue
        row["lowPower"] = ProcessInfo.processInfo.isLowPowerModeEnabled
        let panel = surface.panel
        row["peak"] = panel.maximumFramesPerSecond
        row["hdrEnabled"] = MacLaunch.hdr(config, supported: panel.hdr)
        row["window"] = usesPanel
        row["headroom"] = panel.headroom
        row["potential"] = panel.potential
        row["brightness"] = NSNull()
        row["arm"] = studyArm
        if let link = surface.presentationInfo { row["latency"] = link.0; row["horizonMs"] = link.1 }
        row["pixels"] = [Int(panel.nativePixels.width), Int(panel.nativePixels.height)]
        #if MAC_TAKE_LAB
        guard JSONSerialization.isValidJSONObject(row) else { exit(2) }
        do { try logFile?.write(contentsOf: Data((json(row) + "\n").utf8)) } catch { exit(2) }
        #else
        guard JSONSerialization.isValidJSONObject(row) else { return }
        try? logFile?.write(contentsOf: Data((json(row) + "\n").utf8))
        #endif
    }

    func send(_ action: String, _ fields: Message? = nil) {
        guard let call = LandscapeMessage(["action": "metal", "generation": 1, "operation": action, "payload": fields.map(json) ?? "", "serial": prepared]) else {
            fail("Invalid " + action)
            return
        }
        surface.receive(call)
    }

    func fail(_ message: String) {
        log(["error": message])
        operations?.cancel()
        if benchmark { finish(2) } else { MacLandscapeApp.fail(message) }
    }

    func makeLayout() -> String {
        if usesPanel {
            let inset = surface.panel.screen.safeAreaInsets
            let viewport = MacViewport(points: surface.bounds.size, millimeters: surface.panel.millimeters,
                                       safeTop: inset.top, safeBottom: inset.bottom)
            return json(viewport.layout(controls: controls?.visibleFrames))
        }
        let angle = effectiveAngle
        let bounds = surfaceBounds
        let landscape = bounds.width > bounds.height
        let millimeters = emulated == nil ? surface.panel.millimeters : CGSize(width: 110.93, height: 157.72)
        let longMm = max(millimeters.width, millimeters.height), shortMm = min(millimeters.width, millimeters.height)
        let crease = emulated.map { $0.glass.crease / max(bounds.height, 1) } ?? 0.5
        let inset = emulated?.insets ?? NSEdgeInsets(top: surface.panel.screen.safeAreaInsets.top, left: 0, bottom: surface.panel.screen.safeAreaInsets.bottom, right: 0)
        let top = max(8, inset.top) + 56
        let bottom = bounds.height - inset.bottom - 59
        let size: Message = ["width": bounds.width, "height": bounds.height, "top": top, "bottom": bottom]
        if let emulated, !loggedGeometry {
            loggedGeometry = true
            log(["geometry": emulated.record, "sceneBounds": size])
        }
        let sight = [manualEye, 260, 350]
        var config: Message = ["mode": stage, "widthMm": landscape ? longMm : shortMm, "heightMm": landscape ? shortMm : longMm,
                               "auto": true, "bendRadius": measuredMount ? DuoGlass.bendRadius(at: angle) : 0, "instrument": aligning, "manualSide": false, "gauge": false, "raise": 0, "mirror": reversed, "tabletop": studio || self.config["LANDSCAPE_TABLE"] == "1", "grid": "lines",
                               "hinge": max(0.4, min(0.6, crease)), "stripMm": 0, "angle": angle, "eyeX": sight[0], "eyeY": sight[1], "eyeZ": sight[2]]
        looks.apply(to: &config, share: MacViewport.headShare, even: lookKeys.contains("evenTravel"))
        return json(["size": size, "config": config])
    }

    func plan() {
        guard setup, active, version > 0 else { return }
        if tracking && cameraMode != stage {
            cameraMode = stage
            seatOrigin = nil
            tracker.mount = cameraPlacement
            tracker.recenter(gestures: allowHands, registerHeight: true)
            surface.recenter()
            deliveredPoseValid = false
        }
        layout = makeLayout()
        #if MAC_TAKE_LAB
        surface.nativeRate = false
        #else
        surface.nativeRate = benchmark || controls?.nativeRate == true
        #endif
        let reduced = studio && reduceMotion
        send("plan", ["version": version, "resolution": resolution.rawValue, "layout": layout, "replay": replay, "duration": 1500, "fast": !studio || !aligning || tracking || simulated,
                      "live": (!studio || !aligning) && !reduced, "intro": !reduced, "reduced": reduced, "effects": true, "cinematic": true,
                      "hdr": MacLaunch.hdr(config, supported: surface.panel.hdr), "tracking": tracking || simulated,
                      "intensity": 0.8, "dark": true, "ambience": soundWorld, "epoch": soundEpoch])
    }

    func control() {
        var data: Message = ["angle": turn + handTurn, "inspect": inspect, "lift": handLift, "spread": handSpread]
        if !canCompare && studio { data["noMotion"] = true }
        send("control", data)
    }

    func resetHands() {
        controls?.aim(nil)
        handChannel += 1
        handTurn = 0
        handLift = 0
        handSpread = 0
        audio(["resetHands": handChannel])
        if active && version > 0 { control() }
    }

    func restartScene() {
        resetHands()
        send("restart")
        replay += 1
        syncMusic("replay")
        plan()
    }

    func mountAudio() {
        guard studio else { return }
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        studioAudio.configure(configuration)
        configuration.setURLSchemeHandler(RecordShelf(), forURLScheme: "studioaudio")
        if config["LANDSCAPE_CHECK_SONGS"] == "1" {
            configuration.userContentController.addUserScript(WKUserScript(source: "window.studioOffline=true;const getSource=window.fetch;window.fetch=async (...args)=>{const result=await getSource(...args);if(!result.ok)throw Error('Status '+result.status+' '+result.type+' '+result.redirected);return result};", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        let handler = StudioHandler()
        handler.owner = self
        configuration.userContentController.add(handler, name: "studio")
        let kit = MacStudioView(frame: .zero, configuration: configuration)
        kit.navigationDelegate = handler
        kit.underPageBackgroundColor = .clear
        kit.isHidden = aligning
        kit.wantsLayer = true
        kit.layer?.cornerRadius = 17
        kit.layer?.masksToBounds = true
        soundKit = kit
        surface.superview?.addSubview(kit, positioned: .above, relativeTo: surface)
        layoutStudio()
        _ = kit.load(URLRequest(url: RecordShelf.home))
    }

    func layoutStudio() {
        controls?.layout()
        guard let soundKit else { return }
        let bounds = surfaceBounds
        if let controls, let frames = controls.frames {
            soundKit.frame = frames.mixer
            soundKit.alphaValue = controls.hidden ? 0 : 1
            soundKit.setAccessibilityHidden(controls.hidden)
            return
        }
        let shown = surface.shownFrame
        let scale = shown.width / max(bounds.width, 1)
        let inset = emulated?.insets.top ?? surface.panel.screen.safeAreaInsets.top
        let width = min(bounds.width - 24, 612)
        let left = (bounds.width - width) / 2
        let top = max(8, inset)
        let wide = soundOpen && !aligning
        let audioWidth = wide ? width : 124
        soundKit.frame = CGRect(x: shown.minX + (left + width - audioWidth) * scale, y: shown.minY + top * scale, width: audioWidth, height: 56)
    }

    func soundMessage(_ fields: Message) {
        if let proof = fields["studioSound"] as? Message, config["LANDSCAPE_CHECK_SONGS"] == "1" {
            log(["studioSound": proof])
            if proof["complete"] != nil || proof["error"] != nil {
                if proof["error"] != nil { log(["complete": "unavailable"]) }
                finish(0)
            }
            return
        }
        if fields["ready"] as? Bool == true {
            soundReady = true
            syncMusic()
            log(["mixerLoaded": true])
            return
        }
        if studioAudio.accept(fields) { return }
        if let motion = fields["motion"] as? Message { return applyMotion(motion, fields) }
        let open = fields["expanded"] as? Bool == true
        if soundOpen != open {
            soundOpen = open
            if open { resetHands() }
            if tracking { tracker.configureHands(allowHands) }
        }
        if fields["failed"] as? Bool == true {
            log(["audioUnavailable": true])
            status("Audio unavailable. Use Sound to try again.")
        }
        guard active && !aligning && soundReady else { return }
        soundOn = fields["enabled"] as? Bool == true
        let world = fields["ambience"] as? Bool == true
        if soundWorld != world {
            soundWorld = world
            soundEpoch += 1
            plan()
        }
        log(["audio": fields])
    }

    func applyMotion(_ motion: Message, _ fields: Message) {
        guard studio, active, !aligning, fields["version"] as? Int == version, fields["replay"] as? Int == replay,
              fields["channel"] as? Int == handChannel, !soundOpen else { return }
        if let hit = motion["hit"] as? [Double], hit.count == 2, hit.allSatisfy({ (0...1).contains($0) }) {
            point += 1
            send("point", ["x": hit[0], "y": hit[1], "id": point])
            return
        }
        guard let angle = motion["angle"] as? Double, angle.isFinite,
              let lift = motion["lift"] as? Double, lift.isFinite,
              let spread = motion["spread"] as? Double, spread.isFinite else { return }
        controls?.aim(motion["pointer"] as? Message)
        handTurn = angle
        handLift = max(0, min(lift, 1))
        handSpread = max(0, min(spread, 1))
        control()
    }

    func audio(_ fields: Message) {
        guard soundReady else { return }
        var packet = fields
        packet["version"] = version
        packet["replay"] = replay
        if studioAudio.forward(packet) { return }
        soundKit?.callAsyncJavaScript("window.landscapeSound(packet)", arguments: ["packet": packet], in: nil, in: .page, completionHandler: nil)
    }

    func muteStudio() {
        audio(["pause": true])
        soundOn = false
        soundWorld = false
        soundEpoch += 1
        soundOpen = false
        layoutStudio()
    }

    func syncMusic(_ cue: String? = nil, direction: Int = 1) {
        guard active, !aligning, version > 0, soundReady else { return }
        var data: Message = ["place": drawing, "neighbors": [sequence[MacScene.step(from: index, by: -1)], sequence[MacScene.step(from: index, by: 1)]],
                             "inspect": inspect, "direction": direction, "channel": handChannel, "reduced": reduceMotion]
        if soundOn, let cue { data["cue"] = cue }
        audio(data)
        if config["LANDSCAPE_MIX"] == "1" && !didStartMix {
            didStartMix = true
            soundKit?.evaluateJavaScript("document.getElementById('sound').click()") { [weak self] _, error in
                self?.log(["mixStarted": error == nil])
            }
        }
    }

    func select(_ newIndex: Int) {
        guard setup, sequence.indices.contains(newIndex) else { return }
        let step = newIndex == MacScene.step(from: index, by: -1) ? -1 : 1
        drag = nil
        point += 1
        resetHands()
        index = newIndex
        turn = 0
        inspect = closeUps.indices.contains(benchmarkIndex) && closeUps[benchmarkIndex]
        controls?.index = index
        controls?.detail = inspect
        if version == 0 { idleHint() }
        replay += 1
        activation += 1
        surface.pace?.run = activation
        surface.pace?.name = drawing
        pending = nil
        fpsCount = 0
        presentCount = 0
        scheduleTour()
        began = CACurrentMediaTime()
        var model = scenes[drawing]!
        model["direction"] = step
        model["reason"] = version == 0 ? "entry" : guide && activation == 2 ? "filter" : "exhibit"
        version += 1
        log(["requested": version])
        syncMusic("chart", direction: step)
        send("set", model)
        control()
        plan()
    }

    func applyHand(_ event: HandEvent, age: Double, capture: TimeInterval? = nil) {
        gestureCount += 1
        guard studio, active, tracking, allowHands, soundReady else {
            handDeliveries["inactive", default: 0] += 1
            return
        }
        guard age.isFinite, age <= 190 else {
            handDeliveries["late", default: 0] += 1
            return
        }
        var move: Message = ["channel": handChannel]
        if let capture { move["capturedAt"] = capture * 1000 }
        switch event {
        case .gesture(let action):
            handDeliveries[action.rawValue, default: 0] += 1
            switch action {
            case .next: return select(MacScene.step(from: index, by: 1))
            case .previous: return select(MacScene.step(from: index, by: -1))
            case .replay: return restartScene()
            case .cancel, .release: move["kind"] = action.rawValue
            }
        case .control(let sample):
            handDeliveries[sample.kind.rawValue, default: 0] += 1
            move["kind"] = sample.kind.rawValue
            move["x"] = sample.position.x
            move["y"] = sample.position.y
            if let span = sample.span { move["span"] = span }
        case .unavailable:
            handsOn = false
            controls?.hands = false
            status("Hand gestures unavailable. Drag to turn instead.")
            resetHands()
            return
        }
        audio(["hand": move])
    }

    func stopTracker() {
        resetHands()
        tracker.stop()
        previousSample = nil
        tracking = false
        controls?.tracking = false
        surface.recenter()
        deliveredPoseValid = false
        cameraMode = ""
        surface.pose(nil, capture: CACurrentMediaTime(), arrival: CACurrentMediaTime())
        plan()
    }

    func toggleTracking() {
        if tracking { stopTracker(); return }
        #if !MAC_TAKE_LAB
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else {
            camera.cancel()
            status("Camera access is off. Enable Follow to try again.")
            log(["trackingUnavailable": "camera not authorized"])
            return
        }
        #endif
        seatOrigin = nil
        tracking = true
        lastFace = CACurrentMediaTime()
        controls?.tracking = true
        captureCadence = CaptureCadence()
        status("Centering…")
        surface.recenter()
        deliveredPoseValid = false
        cameraMode = stage
        tracker.mount = cameraPlacement
        tracker.handSample = { [weak self] duration, recognized in
            guard let self, tracking else { return }
            handDelays.append(duration)
            shapes[recognized, default: 0] += 1
            if recognized != "absent" && recognized != "unknown" && recognized != "error" { recognitionCount += 1 }
            if recognized == "open" { recentPalm = CACurrentMediaTime() }
        }
        tracker.start(in: surface, gestures: allowHands, deliver: { [weak self] pose, capture in
            guard let self, tracking, active else { return }
            let arrival = CACurrentMediaTime()
            let age = max(0, arrival - capture) * 1000
            captureCadence.receive(capture)
            cameraFrames += 1
            if let previousSample, let pose, capture > previousTime, capture - previousTime <= 0.08 {
                let d = pose - previousSample
                cameraSteps.append((d.x * d.x + d.y * d.y + d.z * d.z).squareRoot())
            }
            previousSample = pose
            previousTime = capture
            if !simulated {
                if let pose {
                    if seatOrigin == nil { seatOrigin = pose }
                    if surface.pose(pose, capture: capture, arrival: arrival) { deliveredPoseValid = true }
                } else if deliveredPoseValid, surface.pose(nil, capture: capture, arrival: arrival) {
                    deliveredPoseValid = false
                }
            } else if let cameraSeat {
                surface.pose(cameraSeat(capture), capture: capture, arrival: arrival)
            }
            if let controls {
                if pose != nil {
                    status(controls.hands ? "Following   ·   Swipe to change scenes   ·   Pinch to turn   ·   C to center" : "Following   ·   C to center   ·   G for hands")
                } else if lastFace > 0 && arrival - lastFace > 0.38 { status("Looking for your face…") }
            }
            if pose != nil {
                poseCount += 1
                poseAges.append(age)
                lastFace = CACurrentMediaTime()
                consecutiveFaces += 1
            } else { consecutiveFaces = 0 }
        }, handEvent: { [weak self] event, age, capture in self?.applyHand(event, age: age, capture: capture) }, failed: { [weak self] reason in
            self?.log(["trackingInterrupted": true, "reason": reason])
            #if MAC_TAKE_LAB
            self?.fail(reason)
            #else
            self?.camera.cancel()
            self?.stopTracker()
            self?.status(reason)
            #endif
        })
        plan()
    }

    func received(_ fields: Message) {
        if fields["error"] != nil { fail("Renderer failed"); return }
        if fields["audioClock"] != nil {
            guard active, soundWorld, !aligning, fields["version"] as? Int == version, fields["replay"] as? Int == replay, fields["epoch"] as? Int == soundEpoch else { return }
            var event = fields
            event["turn"] = turn + handTurn
            event["inspect"] = inspect
            audio(event)
            soundFrames += 1
            return
        }
        if fields["capabilities"] != nil {
            setup = true
            log(fields)
            if suite.isEmpty { select(0) } else { start() }
            return
        }
        if fields["prepared"] as? Int == prepared, let next = pending {
            pending = nil
            version += 1
            log(["preparedMs": (CACurrentMediaTime() - refreshAt) * 1000])
            syncMusic()
            send("set", next)
            plan()
            return
        }
        if !benchmark, let raw = fields["point"] as? String, fields["id"] as? Int == point,
           let result = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? Message, let id = result["id"] as? String {
            version += 1
            syncMusic("tap")
            send("set", ["selected": id, "reason": "selection", "direction": 1])
            plan()
            return
        }
        guard fields["version"] as? Int == version else { return }
        var info = fields
        if fields["presented"] as? Bool == true {
            presentCount += 1
            if presentCount == 1 {
                scheduleTour()
                if !suite.isEmpty { benchmarkPresented() }
            }
        }
        if let fps = fields["fps"] as? Double, fields["gpu"] as? Double != nil {
            let light = surface.panel.hdr && surface.panel.headroom > 1 ? String(format: "HDR %.1f×", surface.panel.headroom) : "SDR"
            let timing = captureCadence.take()
            let sensor = timing["hz"].map { String(format: "  ·  %.0f Hz camera", $0) } ?? ""
            controls?.rate = String(format: "%.0f fps  ·  ", fps) + light + (tracking ? sensor : "")
            fpsCount += 1
            if studio { info["h34"] = studioAudio.metrics() }
            if soundOn { info["audioFrames"] = soundFrames }
            soundFrames = 0
            if travelSetting != "measured" {
                info["comparison"] = depthMoves[motion]
                info["shape"] = shapeChoice
                info["sweepMM"] = distances[travel]
                info["sweepHz"] = frequencies[tempo]
            }
            info["poses"] = poseCount
            info["handPolicy"] = handsOn
            if !handDelays.isEmpty {
                handDelays.sort()
                info["handMedian"] = handDelays[handDelays.count / 2]
            }
            if !poseAges.isEmpty {
                poseAges.sort()
                info["ageMedian"] = poseAges[poseAges.count / 2]
            }
            if tracking || cameraFrames > 0 {
                info["cameraFrames"] = cameraFrames
                info["captureTiming"] = tracker.captureTiming(timing)
                #if MAC_TAKE_LAB
                take.absorb(self)
                #else
                info["trackingSource"] = "mac"
                #endif
                if !cameraSteps.isEmpty {
                    cameraSteps.sort()
                    info["step95"] = cameraSteps[cameraSteps.count * 95 / 100]
                    info["stepMax"] = cameraSteps[cameraSteps.count - 1]
                    cameraSteps.removeAll(keepingCapacity: true)
                }
                info["guardChanges"] = guardTransitions
                guardTransitions = 0
                if !tracker.frameAge.isEmpty {
                    tracker.frameAge.sort()
                    info["frameDelay"] = tracker.frameAge[tracker.frameAge.count / 2]
                    tracker.frameAge.removeAll(keepingCapacity: true)
                }
                info["sensorView"] = tracker.readout
                info["framing"] = framingCounts
                info["reversed"] = reversed
                framingCounts.removeAll(keepingCapacity: true)
                info["gates"] = tracker.diagnostics
                tracker.diagnostics.removeAll(keepingCapacity: true)
                info["inferences"] = handDelays.count
                info["hands"] = recognitionCount
                info["shapes"] = shapes
                shapes.removeAll(keepingCapacity: true)
                info["events"] = gestureCount
                info["handDeliveries"] = handDeliveries
                handDeliveries.removeAll(keepingCapacity: true)
                if !handDelays.isEmpty {
                    info["handMs"] = handDelays[handDelays.count * 95 / 100]
                }
                cameraFrames = 0
                gestureCount = 0
                recognitionCount = 0
            }
            handDelays.removeAll(keepingCapacity: true)
            if !poseAges.isEmpty { info["age"] = poseAges[poseAges.count * 95 / 100] }
            poseCount = 0
            poseAges.removeAll(keepingCapacity: true)
            if let camera = tracker.faceSummary() { info["macFace"] = camera }
        }
        log(info)
        #if MAC_TAKE_LAB
        if info["fps"] != nil, info["gpu"] != nil { take.sample(self, info: info) }
        #endif
    }
}

struct MacEmulatedGlass {
    let screen: CGRect
    let glass: DuoGlass
    let insets: NSEdgeInsets
    let record: [String: Any]

    init?(_ environment: [String: String]) {
        guard let text = environment["AAC_MAC_GEOMETRY"], let data = text.data(using: .utf8),
              let record = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let screen = Self.rect(record["screen"]) else { return nil }
        func core(_ key: String) -> CGRect? {
            (record[key] as? [[String: Any]])?.first.flatMap { Self.rect($0["core"]) }
        }
        self.screen = screen
        self.record = record
        glass = DuoGlass(screen: screen, division: core("division"), occlusion: core("occlusion"))
        let parts = (environment["AAC_MAC_INSETS"] ?? "0,0").split(separator: ",").compactMap { Double($0) }
        insets = NSEdgeInsets(top: parts.first ?? 0, left: 0, bottom: parts.count > 1 ? parts[1] : 0, right: 0)
    }

    private static func rect(_ value: Any?) -> CGRect? {
        guard let numbers = value as? [NSNumber], numbers.count == 4 else { return nil }
        let v = numbers.map { CGFloat($0.doubleValue) }
        return CGRect(x: v[0], y: v[1], width: v[2], height: v[3])
    }
}
