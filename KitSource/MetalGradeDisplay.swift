import SwiftUI
import UIKit
import QuartzCore
import Metal

struct GradeHost: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> GradeController { GradeController() }
    func updateUIViewController(_ controller: GradeController, context: Context) {}
}

private extension MetalFinish.Meter {
    func files(id: Int) throws -> [(name: String, bytes: Data)] {
        func bytes(_ buffer: any MTLBuffer, count: Int) throws -> Data {
            guard count <= buffer.length else { throw GradeFailure.invalid("capture size") }
            return Data(bytesNoCopy: buffer.contents(), count: count,
                        deallocator: .custom { _, _ in withExtendedLifetime(buffer) {} })
        }
        let points = columns * rows * 2
        return [("\(id).curve", try bytes(curve, count: 16 + 48 * points)),
                ("\(id).rgba16f", try bytes(output, count: 8 * (full ? width * height : points)))]
    }

    func readings(_ patches: [GradePatch]) -> [[String: Any]] {
        func rgb(_ v: SIMD4<Float>) -> [Float] { [v.x, v.y, v.z] }
        var result = [[String: Any]]()
        for side in 0..<2 {
            for (index, cell) in patches.enumerated() {
                let x = min(columns - 1, (cell.x + cell.width / 2) / step)
                let y = min(rows - 1, (cell.y + cell.height / 2) / step)
                let col = x * step + step / 2
                let row = y * step + step / 2 + side * (height / 2)
                let i = (side * rows + y) * columns + x
                let address = curve.contents().advanced(by: 16 + i * 48)
                let source = address.load(as: SIMD4<Float>.self)
                let light = address.load(fromByteOffset: 16, as: SIMD4<Float>.self)
                let mapped = address.load(fromByteOffset: 32, as: SIMD4<Float>.self)
                let texel = full ? row * width + col : i
                let out = SIMD4<Float>(output.contents().load(fromByteOffset: texel * 8, as: SIMD4<Float16>.self))
                let yOut = out.x * 0.2126 + out.y * 0.7152 + out.z * 0.0722
                result.append(["side": side, "patch": index, "xy": [col, row], "source": rgb(source),
                               "pre": rgb(light), "mapped": rgb(mapped), "output": rgb(out),
                               "alpha": out.w, "relativeY": yOut])
            }
        }
        return result
    }
}

@MainActor
final class GradeController: UIViewController, @preconcurrency CAMetalDisplayLinkDelegate {
    private struct Ticket {
        var row: [String: Any]
        let patches: [GradePatch]
        let meter: MetalFinish.Meter?
        var completed = false
        var presented: Double?
    }

    private let directory = URL.documentsDirectory.appendingPathComponent("Duo-\(UUID().uuidString)", isDirectory: true)
    private let surface = CAMetalLayer()
    private var link: CAMetalDisplayLink?
    private var log: FileHandle?
    private var trial: GradeTrial?
    private var renderer: GradeRenderer?
    private var flights: MetalFlights?
    private var headroom = GradeHeadroom()
    private var priorIdle: Bool?
    private var width = 0
    private var height = 0
    private var hinge: Double?
    private var origin: Double?
    #if LANDSCAPE_LAB
    private var reportedStep = -1
    private let meterLink = ProcessInfo.processInfo.environment["DUO_MEASURE"] == "1"
    #endif
    private var nextSample = 0
    private var serial = 0
    private var received = 0
    private var dropped = 0
    private var saving = false
    private var tickets = [Int: Ticket]()
    private var ended = false
    private var closed = false

    override var prefersHomeIndicatorAutoHidden: Bool { true }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        view.addInteraction(UIHingeInteraction { [weak self] _, update in
            guard let angle = update.hinge, angle.status != .unknown, angle.angle.isFinite else {
                self?.hinge = nil
                return
            }
            self?.hinge = Double(angle.angle) * 180 / .pi
        })
        NotificationCenter.default.addObserver(self, selector: #selector(interrupted),
                                               name: UIApplication.willResignActiveNotification, object: nil)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard log == nil, !closed else { return }
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
            let file = directory.appendingPathComponent("metrics.jsonl")
            try Data().write(to: file)
            log = try FileHandle(forWritingTo: file)
            print("DUO_GRADE_DIR \(directory.lastPathComponent)")
            let trial = try GradeTrial()
            self.trial = trial
            guard let screen = view.window?.windowScene?.screen, let device = MTLCreateSystemDefaultDevice(),
                  device.supportsFamily(.metal4), let library = device.makeDefaultLibrary(),
                  let space = CGColorSpace(name: CGColorSpace.extendedLinearSRGB) else { throw GradeFailure.unavailable }
            let scale = screen.nativeScale
            width = Int((view.bounds.width * scale).rounded())
            height = Int((view.bounds.height * scale).rounded())
            guard height > width, width >= 12 * trial.step, height.isMultiple(of: 2),
                  abs(view.bounds.height - screen.bounds.height) < 1, abs(view.bounds.width - screen.bounds.width) < 1
            else { throw GradeFailure.invalid("Expected a full portrait surface with equal halves") }
            renderer = try GradeRenderer(device: device, library: library, trial: trial)
            flights = try MetalFlights(device: device)
            surface.device = device
            surface.pixelFormat = .rgba16Float
            surface.colorspace = space
            surface.frame = view.bounds
            surface.contentsScale = scale
            surface.drawableSize = CGSize(width: width, height: height)
            surface.isOpaque = false
            surface.maximumDrawableCount = 3
            surface.framebufferOnly = true
            surface.wantsExtendedDynamicRangeContent = trial.hdr
            view.layer.addSublayer(surface)
            let link = CAMetalDisplayLink(metalLayer: surface)
            let peak = Float(min(120, screen.maximumFramesPerSecond))
            link.delegate = self
            link.preferredFrameLatency = 1
            link.preferredFrameRateRange = CAFrameRateRange(minimum: min(60, peak), maximum: peak, preferred: peak)
            self.link = link
            priorIdle = UIApplication.shared.isIdleTimerDisabled
            UIApplication.shared.isIdleTimerDisabled = true
            var start: [String: Any] = [
                "event": "start", "schema": 1, "run": directory.lastPathComponent, "pixels": [width, height],
                "space": "extendedLinearSRGB", "format": "rgba16Float", "mode": trial.mode.rawValue,
                "panes": trial.panes.rawValue, "patterns": trial.patterns, "samples": trial.samples,
                "dwell": trial.dwell, "stride": trial.step, "full": trial.full, "hdr": trial.hdr,
                "intensity": trial.intensity, "effects": trial.mode == .graded && trial.effects,
                "cinematic": trial.mode == .graded && trial.cinematic, "fpsCap": peak,
                "policyCap": 1600.0 / 203.0, "splitPx": height / 2, "observed": NSNull()
            ]
            start["window"] = trial.window.map { Double($0) as Any } ?? "peak"
            if let glass = DuoGlass(in: view) {
                start["creasePx"] = glass.crease * scale
                start["cameraOnTop"] = glass.cameraOnTop
            }
            try append(start)
            link.add(to: .main, forMode: .common)
        } catch { fail(error) }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if link != nil, !closed, surface.frame.size != view.bounds.size { interrupted() }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        interrupted()
    }

    @objc private func interrupted() {
        if log != nil, !closed { fail(GradeFailure.invalid("interrupted")) }
    }

    private func append(_ fields: [String: Any]) throws {
        guard let log else { throw GradeFailure.unavailable }
        var line = try JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])
        line.append(10)
        try log.write(contentsOf: line)
    }

    private func fail(_ error: Error) {
        guard !closed else { return }
        let message = String(describing: error)
        print("DUO_GRADE_FAILED \(message)")
        try? append(["event": "error", "now": CACurrentMediaTime(), "message": message])
        close(success: false)
    }

    private func close(success: Bool) {
        guard !closed else { return }
        closed = true
        link?.invalidate()
        link = nil
        surface.wantsExtendedDynamicRangeContent = false
        surface.removeFromSuperlayer()
        if let priorIdle { UIApplication.shared.isIdleTimerDisabled = priorIdle }
        do {
            try append(["event": "end", "now": CACurrentMediaTime(), "complete": success,
                        "captures": received, "submitted": serial, "dropped": dropped])
            try log?.synchronize()
            try log?.close()
            log = nil
            print("DUO_GRADE_END \(success ? "ok" : "incomplete") \(directory.lastPathComponent)")
            if ProcessInfo.processInfo.environment["LANDSCAPE_CONSOLE"] == "1" {
                let bytes = try Data(contentsOf: directory.appendingPathComponent("metrics.jsonl"))
                try FileHandle.standardOutput.write(contentsOf: Data("\nBEGIN_LANDSCAPE_CAPTURE\n".utf8))
                try FileHandle.standardOutput.write(contentsOf: bytes)
                try FileHandle.standardOutput.write(contentsOf: Data("\nEND_LANDSCAPE_CAPTURE\n".utf8))
                exit(success ? 0 : 2)
            }
        } catch { print("DUO_GRADE_LOG_FAILED \(error)") }
    }

    private func finishIfReady() {
        guard ended, tickets.isEmpty, !saving, let trial else { return }
        close(success: received == trial.patterns.count * trial.samples.count)
    }

    func metalDisplayLink(_ link: CAMetalDisplayLink, needsUpdate update: CAMetalDisplayLink.Update) {
        guard self.link === link, !ended, !closed, let trial, let renderer, let flights,
              let screen = view.window?.windowScene?.screen, let device = surface.device else { return }
        do {
            let now = CACurrentMediaTime()
            let unix = Date().timeIntervalSince1970
            let target = update.targetPresentationTimestamp
            let stamp = max(now, target)
            let drawable = update.drawable
            guard drawable.layer === surface, drawable.texture.width == width, drawable.texture.height == height,
                  screen.nativeScale == surface.contentsScale else { throw GradeFailure.invalid("surface changed") }
            if origin == nil { origin = stamp }
            let elapsed = stamp - (origin ?? stamp)
            let index = Int(elapsed / trial.dwell)
            if index >= trial.patterns.count {
                ended = true
                link.isPaused = true
                surface.isHidden = true
                try append(["event": "stop", "now": now, "since": elapsed])
                finishIfReady()
                return
            }
            let stepTime = elapsed - Double(index) * trial.dwell
            let available = Double(screen.displayHeadroom.current)
            guard let flight = try flights.begin(at: now) else {
                try append(["event": "busy", "now": now, "step": index])
                return
            }
            do {
                headroom.update(trial, available: available, at: stamp)
                let patches = trial.patches(index, width: width, pane: height / 2, ceiling: headroom.ceiling)
                let slot = index * trial.samples.count
                if !saving, nextSample < slot {
                    try append(["event": "missed", "from": nextSample, "until": slot])
                    nextSample = slot
                }
                var meter: MetalFinish.Meter?
                let sample = nextSample - slot
                if !saving, trial.samples.indices.contains(sample), stepTime >= trial.samples[sample] * trial.dwell {
                    meter = try MetalFinish.Meter(device: device, width: width, height: height, step: trial.step, full: trial.full)
                }
                try renderer.encode(flight, destination: drawable.texture, patterns: patches, limit: headroom.input, meter: meter)
                let id = serial + 1
                var row: [String: Any] = [
                    "event": "frame", "frame": id, "step": index, "pattern": trial.patterns[index],
                    "now": now, "unix": unix, "target": target, "since": elapsed,
                    "stepTime": stepTime, "deltaMs": headroom.delta, "available": available,
                    "potential": screen.potentialEDRHeadroom, "requested": headroom.requested,
                    "applied": headroom.applied, "ceiling": headroom.ceiling, "recovering": headroom.recovering,
                    "brightness": screen.brightness, "thermal": ProcessInfo.processInfo.thermalState.rawValue,
                    "lowPower": ProcessInfo.processInfo.isLowPowerModeEnabled, "reduceMotion": UIAccessibility.isReduceMotionEnabled
                ]
                row["hinge"] = hinge
                if meter != nil { row["sample"] = sample }
                tickets[id] = Ticket(row: row, patches: patches, meter: meter)
                drawable.addPresentedHandler { [weak self] drawable in
                    let stamp = drawable.presentedTime
                    Task { @MainActor in
                        self?.tickets[id]?.presented = stamp
                        self?.drain(id)
                    }
                }
                try flights.submit(flight, drawable: drawable, frameID: id) { [weak self] success in
                    Task { @MainActor in
                        guard let self, !self.closed else { return }
                        guard success else { self.fail(GradeFailure.encoding); return }
                        self.tickets[id]?.completed = true
                        self.drain(id)
                    }
                }
                serial = id
                if meter != nil { saving = true }
            } catch {
                flights.abort(flight)
                throw error
            }
        } catch { fail(error) }
    }

    private func drain(_ id: Int) {
        guard !closed, let ticket = tickets[id], ticket.completed, let stamp = ticket.presented else { return }
        tickets[id] = nil
        do {
            var row = ticket.row
            let shown = stamp.isFinite && stamp > 0
            row["presented"] = shown ? stamp : 0
            if !shown { dropped += 1 }
            #if LANDSCAPE_LAB
            if shown, meterLink, let step = row["step"] as? Int, let name = row["pattern"] as? String,
               step > reportedStep, let dwell = row["stepTime"] as? Double, dwell >= 0.18 {
                reportedStep = step
                FileHandle.standardOutput.write(Data(("DUO_METER_READY " + String(step) + " " + name + " " + String(stamp) + "\n").utf8))
            }
            #endif
            guard let meter = ticket.meter, shown else {
                if ticket.meter != nil { saving = false }
                try append(row)
                finishIfReady()
                return
            }
            row["curve"] = "\(id).curve"
            row["output"] = "\(id).rgba16f"
            row["patches"] = ticket.patches.map(\.fields)
            row["readings"] = meter.readings(ticket.patches)
            let files = try meter.files(id: id)
            nextSample += 1
            Task { [weak self, directory] in
                do {
                    try await Task.detached(priority: .utility) {
                        for file in files {
                            try file.bytes.write(to: directory.appendingPathComponent(file.name), options: .atomic)
                        }
                    }.value
                    guard let self, !self.closed else { return }
                    try self.append(row)
                    self.saving = false
                    self.received += 1
                    self.finishIfReady()
                } catch { self?.fail(error) }
            }
        } catch { fail(error) }
    }
}
