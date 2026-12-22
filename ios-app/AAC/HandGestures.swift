import Foundation
import ImageIO
import Vision
import simd

struct FrontImage {
    let orientation: CGImagePropertyOrientation
    let heightOverWidth: Double
    let upperLeftCamera: Bool

    func joint(_ location: CGPoint) -> SIMD2<Double> {
        let x = Double(location.x)
        return SIMD2(upperLeftCamera ? 1-x : x,Double(location.y) * heightOverWidth)
    }

    struct Alignment {
        private(set) var orientation: CGImagePropertyOrientation?

        mutating func register(faceInCamera face: simd_float4x4, left: SIMD4<Float>, right: SIMD4<Float>) {
            guard orientation == nil else { return }
            let eyes = face * (right - left)
            let side = SIMD2(eyes.x, eyes.y)
            let top = SIMD2(face.columns.1.x, face.columns.1.y)
            guard simd_length(side) > 0.017, simd_length(top) > 0.25 else { return }
            let fromEyes = simd_normalize(SIMD2(side.y, -side.x))
            let fromBrow = simd_normalize(top)
            guard simd_dot(fromEyes, fromBrow) > 0.7 else { return }
            let upright = fromEyes + fromBrow
            guard abs(abs(upright.x) - abs(upright.y)) > 0.32 else { return }
            if abs(upright.x) > abs(upright.y) {
                orientation = upright.x < 0 ? .leftMirrored : .rightMirrored
            } else {
                orientation = upright.y < 0 ? .downMirrored : .upMirrored
            }
        }
    }

    init?(display: CGAffineTransform, width: Int, height: Int, alignment: Alignment = Alignment(), upperLeftCamera: Bool = false) {
        self.upperLeftCamera = upperLeftCamera
        guard width > 0, height > 0, display.b.isFinite, display.d.isFinite,
              max(abs(display.b), abs(display.d)) > 0 else { return nil }
        if let aligned = alignment.orientation {
            orientation = aligned
        } else if abs(display.b) > abs(display.d) {
            orientation = display.b > 0 ? .leftMirrored : .rightMirrored
        } else {
            orientation = display.d > 0 ? .upMirrored : .downMirrored
        }
        let sideways = orientation == .leftMirrored || orientation == .rightMirrored
        heightOverWidth = sideways ? Double(width) / Double(height) : Double(height) / Double(width)
    }
}

enum HandShape: Sendable {
    typealias Point = SIMD2<Double>
    case open(Point, width: Double)
    case pinch(Point, palm: Point)
    case point(Point, palm: Point)
    case curling(palm: Point)
    case flexed(palm: Point)
    case pair(Point, span: Double)
    case multiple
    case released
    case partial(Continuation)

    enum Continuation: Sendable {
        case sweep(Point,width: Double)
        case point(Point,palm: Point)
    }
    case absent
    case unknown

    init(joint: (VNHumanHandPoseObservation.JointName) -> Point?) {
        self = .unknown
        guard let wrist = joint(.wrist), let index = joint(.indexMCP), let little = joint(.littleMCP),
              let tip = joint(.indexTip) else { return }
        let width = simd_distance(index, little)
        let knuckles = (index + little) / 2
        let palm = knuckles - wrist
        let length = simd_length(palm)
        guard (0.054...0.42).contains(width), (0.5...2.35).contains(length / width) else { return }
        let center = (knuckles + wrist) / 2
        let thumb = joint(.thumbTip)
        if let thumb {
            let gap = simd_distance(tip, thumb) / width
            if gap < 0.31 {
                guard simd_distance(tip, wrist) > length + width * 0.22,
                      simd_distance(tip, index) > width * 0.45 else { return }
                self = .pinch((thumb + tip) / 2, palm: center)
                return
            }
            guard gap > 0.47 else { return }
            self = .released
        }
        func reach(_ point: Point) -> Double {
            simd_dot(point - knuckles, palm / length) / width
        }
        func folded(_ point: Point) -> Bool {
            reach(point) < 0.28 && simd_distance(point, wrist) < length + 0.4 * width
        }
        let middleFinger = joint(.middleTip)
        let ringFinger = joint(.ringTip)
        let littleFinger = joint(.littleTip)
        guard let middle = middleFinger, let ring = ringFinger, let pinky = littleFinger else {
            guard thumb != nil else { return }
            let visible = [middleFinger,ringFinger,littleFinger].compactMap { $0 }
            guard visible.count == 2 else { return }
            if reach(tip) > 0.58 && visible.allSatisfy(folded) {
                self = .partial(.point(tip,palm:center))
            } else if let middle = middleFinger, let ring = ringFinger {
                if reach(tip) > 0.63, reach(middle) > 0.62, reach(ring) > 0.55, simd_distance(tip, ring) > width * 0.66 {
                    self = .open(center, width:width)
                }
            } else if let pinky = littleFinger, reach(tip) > 0.63,
                      reach(visible[0]) > 0.62, reach(pinky) > 0.3, simd_distance(tip,pinky) > width * 0.68 {
                self = .partial(.sweep(center,width:width))
            }
            return
        }
        let others = [middle,ring,pinky]
        let clearIndex = thumb != nil || (reach(tip) > 0.85 && reach(tip) >= reach(middle) * 0.7)
        if clearIndex, reach(tip) > 0.55, reach(middle) > 0.5, reach(ring) > 0.42, reach(pinky) > 0.3,
           simd_distance(tip, pinky) > width * 0.68 {
            self = .open(center, width: width)
        } else if thumb != nil, others.allSatisfy(folded) {
            if reach(tip) > 0.58 {
                self = .point(tip, palm: center)
            } else if reach(tip) < 0.25 {
                self = .flexed(palm: center)
            } else {
                self = .curling(palm: center)
            }
        }
    }

    var pairCenter: Point? {
        switch self {
        case .open(let center, _), .pinch(_, let center): center
        default: nil
        }
    }
}

struct HandObservation: Sendable {
    enum Acquisition: Sendable {
        case full, gated, cropped, recovered
    }

    let image: FrontImage
    let shape: HandShape
    let acquisition: Acquisition
    private(set) var continuation: HandShape.Continuation?

    var seesHand: Bool {
        if case .absent = shape { false } else { true }
    }

    init(_ hands: [HandShape], image: FrontImage, acquisition: Acquisition = .full) {
        self.image = image
        self.acquisition = acquisition
        if hands.count < 2 {
            if case .partial(let evidence) = hands.first {
                continuation = evidence
                shape = .released
            } else {
                shape = hands.first ?? .absent
            }
        } else if let a = hands[0].pairCenter, let b = hands[1].pairCenter, simd_distance(a, b) >= 0.08 {
            shape = .pair((a + b) / 2, span: min(1.8, simd_distance(a, b)))
        } else {
            shape = .multiple
        }
    }
}

enum HandAction: String {
    case next, previous, replay, release, cancel
}

struct HandControl {
    enum Kind: String {
        case point, pinch, pair, tap
    }

    let kind: Kind
    let position: HandShape.Point
    let span: Double?

    init(_ kind: Kind, at point: HandShape.Point, image: FrontImage, span: Double? = nil) {
        self.kind = kind
        position = SIMD2(min(1, max(0, point.x)), min(1, max(0, 1 - point.y / image.heightOverWidth)))
        self.span = span
    }
}

enum HandEvent {
    case gesture(HandAction)
    case control(HandControl)
    case unavailable
}

private struct IndexTap {
    private var aim: (since: TimeInterval, tip: HandShape.Point, palm: HandShape.Point)?
    private var lastTip: HandShape.Point?
    private var bend: (since: TimeInterval, frames: Int)?
    private var transit: TimeInterval?
    private var cooldownUntil: TimeInterval = 0

    var bending: Bool { bend != nil || transit != nil }

    mutating func reset() {
        aim = nil
        lastTip = nil
        bend = nil
        transit = nil
    }

    mutating func observe(_ shape: HandShape, at time: TimeInterval) -> HandShape.Point? {
        switch shape {
        case .point(let tip, let palm):
            transit = nil
            if let aim, let bend, bend.frames >= 2, time - bend.since <= 0.30,
               simd_distance(palm, aim.palm) < 0.04, simd_distance(tip, aim.tip) < 0.055 {
                let target = lastTip
                reset()
                cooldownUntil = time + 0.45
                return target
            }
            if bend != nil { reset() }
            if let aim, simd_distance(tip, aim.tip) < 0.03, simd_distance(palm, aim.palm) < 0.03 {
                lastTip = tip
            } else {
                aim = (time, tip, palm)
                lastTip = tip
            }
        case .curling(let palm):
            guard let aim, time >= cooldownUntil, time - aim.since >= 0.20,
                  simd_distance(palm, aim.palm) < 0.04 else {
                reset()
                return nil
            }
            if let transit {
                if time - transit > 0.12 { reset() }
            } else {
                transit = time
            }
        case .flexed(let palm):
            transit = nil
            guard let aim, time >= cooldownUntil, simd_distance(palm, aim.palm) < 0.04 else {
                reset()
                return nil
            }
            if let bend {
                if time - bend.since > 0.30 { reset() }
                else { self.bend = (bend.since, bend.frames + 1) }
            } else if time - aim.since >= 0.20 {
                bend = (time, 1)
            } else {
                reset()
            }
        default:
            reset()
        }
        return nil
    }
}

struct HandGestures {
    private typealias Palm = (time: TimeInterval, point: HandShape.Point, width: Double, recovered: Bool)
    private var sweep = [Palm]()
    private var middlePalm: Palm?
    private var lastPoint: (tip: HandShape.Point, palm: HandShape.Point)?
    private var sweepLocked = false
    private var interruptedAt = -TimeInterval.infinity
    private var rest: (time: TimeInterval, point: HandShape.Point?)?
    private var pinchBounds: (low: HandShape.Point, high: HandShape.Point)?
    private var holdStart: TimeInterval?
    private var pinchLocked = false
    private var releaseStart: TimeInterval?
    private var absentSince: TimeInterval?
    private var cooldownUntil: TimeInterval = 0
    private var lastTime: TimeInterval?
    private var tap = IndexTap()
    private var candidate: HandControl.Kind?
    private var lastControl: (time: TimeInterval, kind: HandControl.Kind)?
    private var leavingPair = false

    mutating func interrupt(keepingSweep: Bool = false) {
        if pinchBounds != nil { pinchLocked = true }
        pinchBounds = nil
        holdStart = nil
        releaseStart = nil
        absentSince = nil
        middlePalm = nil
        lastPoint = nil
        if !keepingSweep { sweep.removeAll(keepingCapacity: true) }
        if let last = sweep.last { interruptedAt = last.time }
        rest = nil
        tap.reset()
        candidate = nil
        lastControl = nil
    }

    mutating func observe(_ observation: HandObservation, at time: TimeInterval) -> HandEvent? {
        guard time.isFinite else { return nil }
        if let lastTime {
            guard time > lastTime else { return nil }
            if time - lastTime > 0.22 { interrupt() }
        }
        lastTime = time
        let shape = observation.shape
        let image = observation.image
        let action = navigation(observation, at: time)
        if leavingPair, lastControl?.kind != .pair { lastControl = nil }
        let target = tap.observe(shape, at: time)
        let control: HandControl?
        let previous = lastPoint
        lastPoint = nil
        switch shape {
        case .pair(let center, let span):
            control = HandControl(.pair, at: center, image: image, span: span)
        case .point(let tip, let palm) where !leavingPair:
            lastPoint = (tip,palm)
            control = HandControl(.point, at: tip, image: image)
        case .released where !leavingPair:
            if let previous, let lastControl, lastControl.kind == .point, time-lastControl.time < 0.12,
               case .point(let tip,let palm) = observation.continuation,
               simd_distance(previous.tip,tip) < 0.04, simd_distance(previous.palm,palm) < 0.04 {
                control = HandControl(.point, at: tip, image: image)
            } else {
                control = nil
            }
        case .pinch(let midpoint, _) where !leavingPair:
            control = HandControl(.pinch, at: midpoint, image: image)
        default:
            control = nil
        }

        let confirmed = candidate == control?.kind
        candidate = control?.kind
        if let action { return .gesture(action) }
        if let target, !leavingPair {
            lastControl = (time, .tap)
            return .control(HandControl(.tap, at: target, image: image))
        }
        if let control, confirmed {
            lastControl = (time, control.kind)
            return .control(control)
        }
        if let lastControl, !tap.bending, control == nil, time - lastControl.time >= 0.12 {
            self.lastControl = nil
            if lastControl.kind == .pinch {
                switch shape {
                case .absent, .multiple, .unknown: return .gesture(.cancel)
                default: break
                }
            }
            if case .unknown = shape { return nil }
            return .gesture(.release)
        }
        return nil
    }

    private mutating func navigation(_ observation: HandObservation, at time: TimeInterval) -> HandAction? {
        let shape = observation.shape
        let intermediate = middlePalm
        middlePalm = nil
        switch shape {
        case .pair, .multiple:
            leavingPair = true
            pinchLocked = true
            sweepLocked = true
            rest = nil
            releaseStart = nil
            absentSince = nil
            holdStart = nil
            sweep.removeAll(keepingCapacity: true)
            return nil
        case .absent:
            releaseStart = nil
            if absentSince == nil { absentSince = time }
            if let absentSince, time - absentSince >= 0.45 {
                rearmPinch()
                sweepLocked = false
                rest = nil
            }
        case .unknown, .pinch:
            absentSince = nil
            releaseStart = nil
        case .point, .open, .released, .partial, .flexed, .curling:
            absentSince = nil
            if releaseStart == nil { releaseStart = time }
        }

        if leavingPair && releaseStart == nil {
            rest = nil
        } else if sweepLocked {
            let palm: HandShape.Point?
            if case .open(let point, _) = shape { palm = point } else { palm = nil }
            if let rest, isAtRest(palm, near: rest.point) {
                if time - rest.time >= 0.18 {
                    sweepLocked = false
                    self.rest = nil
                }
            } else {
                rest = (time, palm)
            }
        }
        if let releaseStart, time - releaseStart >= 0.18, !leavingPair || !sweepLocked { rearmPinch() }

        if case .pinch(let point, _) = shape {
            sweep.removeAll(keepingCapacity: true)
            guard !pinchLocked else { return nil }
            let position = SIMD2(point.x, point.y / min(1, observation.image.heightOverWidth))
            let bounds = pinchBounds ?? (low: position, high: position)
            let low = SIMD2(min(bounds.low.x, position.x), min(bounds.low.y, position.y))
            let high = SIMD2(max(bounds.high.x, position.x), max(bounds.high.y, position.y))
            pinchBounds = (low, high)
            if simd_distance(low, high) >= 0.035 {
                pinchLocked = true
                return nil
            }
            guard time >= cooldownUntil else { return nil }
            if holdStart == nil { holdStart = time }
            if let holdStart, time - holdStart >= 0.55 {
                pinchLocked = true
                cooldownUntil = time + 0.95
                return .replay
            }
            return nil
        }
        holdStart = nil
        if case .sweep(let point,let width) = observation.continuation,
           intermediate == nil, let last = sweep.last, time-last.time < 0.16, last.time > interruptedAt,
           !sweepLocked, time >= cooldownUntil {
            middlePalm = (time,point,width,true)
            return nil
        }
        switch shape {
        case .unknown, .absent, .released:
            interruptedAt = time
            if let last = sweep.last, time - last.time <= 0.15 { return nil }
        default:
            break
        }
        guard case .open(let point, let width) = shape, !sweepLocked, time >= cooldownUntil else {
            sweep.removeAll(keepingCapacity: true)
            return nil
        }
        let current: Palm = (time,point,width,false)
        if let last = sweep.last {
            if let intermediate, time-last.time <= 0.16,
               Self.adjacent(last,intermediate), Self.adjacent(intermediate,current) {
                sweep.append(intermediate)
            } else {
                if let intermediate { interruptedAt = intermediate.time }
                if !Self.adjacent(last,current) { sweep.removeAll(keepingCapacity: true) }
            }
        }
        sweep.append(current)
        sweep.removeAll { time - $0.time > 0.68 }
        guard sweep.count >= 3 else { return nil }
        for start in sweep.indices.dropLast(2) {
            let first = sweep[start]
            guard !first.recovered else { continue }
            let elapsed = time - first.time
            if elapsed < 0.095 { break }
            let dx = point.x - first.point.x
            let reach = min(0.26, max(0.165, 1.12 * max(first.width, width)))
            guard abs(dx) >= reach else { continue }
            let direction = dx.sign == .minus ? -1.0 : 1.0
            var travel = 0.0
            var steps = 0
            var vertical = 0.0
            var longest = 0.0
            let span = sweep[start...]
            let repeated = span.lazy.filter { $0.recovered }.prefix(2).count > 1
            var a = first
            for b in span.dropFirst() {
                if repeated && b.recovered { continue }
                if repeated && !Self.adjacent(a,b) {
                    steps = 0
                    break
                }
                let step = (b.point.x - a.point.x) * direction
                travel += simd_distance(a.point, b.point)
                vertical = max(vertical,abs(b.point.y - first.point.y))
                longest = max(longest,step)
                if step > min(0.018, (b.time - a.time) * 0.17) { steps += 1 }
                a = b
            }
            let prior = sweep[..<start].last { !$0.recovered }
            let reversing = prior.map { (first.point.x - $0.point.x) * direction < -0.022 } ?? false
            let brisk = !repeated && first.time > interruptedAt && elapsed < 0.17 && !reversing && abs(dx) >= reach * 1.35 &&
                longest <= abs(dx) * 0.60 && abs(dx) >= travel * 0.96 &&
                span.allSatisfy { abs($0.width - first.width) <= 0.25 * first.width }
            guard (brisk && steps >= 2) || (elapsed >= 0.17 && steps >= (reversing ? 4 : 3)),
                  longest <= abs(dx) * 0.67, abs(dx) >= travel * 0.88,
                  vertical <= min(0.095,0.44 * abs(dx)) else { continue }
            sweepLocked = true
            cooldownUntil = time + 0.95
            sweep.removeAll(keepingCapacity: true)
            return dx < 0 ? .next : .previous
        }
        return nil
    }

    private static func adjacent(_ a: Palm, _ b: Palm) -> Bool {
        b.time-a.time <= 0.16 && simd_distance(b.point,a.point) <= 0.21 && (0.64...1.56).contains(b.width/a.width)
    }

    private mutating func rearmPinch() {
        pinchLocked = false
        pinchBounds = nil
        leavingPair = false
    }

    private func isAtRest(_ point: HandShape.Point?, near origin: HandShape.Point?) -> Bool {
        guard let point, let origin else { return point == origin }
        return simd_distance(point, origin) < 0.04
    }
}

struct HandTracking {
    static let idleSearchRateHz: Double = 10

    private static let idleVisionPeriod = 1.0 / idleSearchRateHz
    private static let idleCheckInterval: (frame: TimeInterval, clock: TimeInterval) = (0.048, 0.042)

    private enum Cadence {
        case idle, active, probe, recover, burst
    }

    private(set) var enabled = false
    private(set) var keptValid = false
    private var gestures = HandGestures()
    private var pending: TimeInterval?
    private var valid = false
    private var lastStart: (frame: TimeInterval, clock: TimeInterval)?
    private var absentSince: TimeInterval?
    private var lastRecognized: TimeInterval?
    private var unknownSince: TimeInterval?
    private var lastOpen: (time: TimeInterval, x: Double, sign: Double)?
    private var cadence: Cadence = .idle
    private var idleVisionDue = -TimeInterval.infinity
    private var lastKept: TimeInterval?
    private var resetNeeded = false
    private let frequent = ProcessInfo.processInfo.environment["LANDSCAPE_FREQUENT"] == "1"

    mutating func configure(_ enabled: Bool) {
        if enabled != self.enabled { gestures = HandGestures() }
        self.enabled = enabled
        interrupt()
    }

    mutating func interrupt() {
        valid = false
        keptValid = false
        absentSince = nil
        lastRecognized = nil
        unknownSince = nil
        lastOpen = nil
        cadence = .idle
        resetNeeded = true
        gestures.interrupt()
    }

    mutating func lostFace(at timestamp: TimeInterval) {
        valid = false
        keptValid = false
        let recent = lastStart.map { (0...0.13).contains(timestamp - $0.frame) } ?? false
        if !recent {
            absentSince = nil
            lastRecognized = nil
            unknownSince = nil
            lastOpen = nil
            cadence = .idle
        }
        resetNeeded = true
        gestures.interrupt(keepingSweep: recent)
    }

    func bridgesLostFace(at timestamp: TimeInterval, lastFace: TimeInterval?) -> Bool {
        guard enabled,
              let lastFace, (0...0.22).contains(timestamp - lastFace),
              let lastRecognized, (0...0.16).contains(timestamp - lastRecognized) else { return false }
        return true
    }

    var searching: Bool {
        guard let lastStart, let absentSince else { return false }
        return !frequent && lastStart.frame - absentSince >= 0.6
    }

    mutating func consumeReset() -> Bool {
        defer { resetNeeded = false }
        return resetNeeded
    }

    mutating func start(at timestamp: TimeInterval, now: TimeInterval) -> Bool {
        guard enabled, pending == nil, (0...0.15).contains(now - timestamp) else { return false }
        if let lastStart {
            let minimum: (frame: TimeInterval, clock: TimeInterval)
            switch cadence {
            case .idle:
                guard timestamp >= idleVisionDue - Self.idleVisionPeriod + Self.idleCheckInterval.frame else { return false }
                minimum = Self.idleCheckInterval
            case .active:
                minimum = (0.028, 0.008)
            case .probe, .recover, .burst:
                minimum = (0.014, 0.004)
            }
            guard timestamp - lastStart.frame >= minimum.frame,
                  now - lastStart.clock >= minimum.clock else { return false }
        }
        lastStart = (timestamp, now)
        pending = timestamp
        valid = true
        return true
    }

    private var accepting: Bool { enabled && valid }

    static func fresh(_ timestamp: TimeInterval, at now: TimeInterval) -> Bool {
        (0...0.18).contains(now - timestamp)
    }

    func looksBack(before observation: HandObservation, at timestamp: TimeInterval, finishing: TimeInterval) -> Bool {
        accepting && absentSince != nil && observation.seesHand && Self.fresh(timestamp, at: finishing)
    }

    mutating func keep(at timestamp: TimeInterval) -> Bool {
        guard enabled, pending == nil, cadence == .idle, let lastStart,
              timestamp - max(lastStart.frame, lastKept ?? lastStart.frame) >= Self.idleCheckInterval.frame else { return false }
        lastKept = timestamp
        keptValid = true
        return true
    }

    mutating func finish(_ observation: HandObservation?, at timestamp: TimeInterval, now: TimeInterval,
                         preceding: (observation: HandObservation, at: TimeInterval)? = nil) -> HandEvent? {
        guard pending == timestamp else { return nil }
        pending = nil
        guard accepting else { return nil }
        guard Self.fresh(timestamp, at: now) else {
            interrupt()
            return nil
        }
        guard let observation else {
            configure(false)
            return .unavailable
        }
        guard cadence == .idle else { return update(observation, at: timestamp) }
        if observation.acquisition != .gated {
            idleVisionDue = max(idleVisionDue, timestamp) + Self.idleVisionPeriod
        }
        if let preceding, looksBack(before: observation, at: timestamp, finishing: now) {
            _ = update(preceding.observation, at: preceding.at)
        }
        return update(observation, at: timestamp)
    }

    private mutating func update(_ observation: HandObservation, at timestamp: TimeInterval) -> HandEvent? {
        let recentActive = lastRecognized.map { (0...0.18).contains(timestamp - $0) } ?? false
        if case .absent = observation.shape {
            absentSince = absentSince ?? timestamp
        } else {
            absentSince = nil
        }
        switch observation.shape {
        case .absent:
            unknownSince = nil
            lastOpen = nil
            if recentActive {
                cadence = cadence == .active || cadence == .burst ? .recover : .active
            } else {
                cadence = .idle
            }
        case .open(let point, _):
            let fast: Bool
            if let prev = lastOpen, timestamp > prev.time, timestamp - prev.time <= 0.10 {
                let dx = point.x - prev.x
                let speed = abs(dx) / (timestamp - prev.time)
                let dir: Double = dx < 0 ? -1 : (dx > 0 ? 1 : 0)
                fast = speed >= 1.35 && (prev.sign == 0 || prev.sign == dir)
                lastOpen = (timestamp, point.x, speed >= 0.35 ? dir : 0)
            } else {
                fast = false
                lastOpen = (timestamp, point.x, 0)
            }
            lastRecognized = timestamp
            unknownSince = nil
            cadence = fast ? .burst : .active
        case .point, .pinch, .pair:
            let confirming = cadence == .recover
            lastRecognized = timestamp
            unknownSince = nil
            lastOpen = nil
            cadence = confirming ? .probe : .active
        case .curling, .flexed:
            lastRecognized = timestamp
            unknownSince = nil
            lastOpen = nil
            cadence = .active
        case .released where observation.continuation != nil:
            lastRecognized = timestamp
            unknownSince = nil
            if case .point = observation.continuation { lastOpen = nil }
            cadence = cadence == .recover ? .active : .recover
        case .unknown, .released:
            lastOpen = nil
            if recentActive {
                unknownSince = nil
                cadence = cadence == .recover ? .active : .recover
            } else {
                let started = unknownSince ?? timestamp
                unknownSince = started
                cadence = (0...0.15).contains(timestamp - started) ? .active : .idle
            }
        case .multiple, .partial:
            unknownSince = nil
            lastOpen = nil
            cadence = recentActive ? .active : .idle
        }
        return gestures.observe(observation, at: timestamp)
    }
}
