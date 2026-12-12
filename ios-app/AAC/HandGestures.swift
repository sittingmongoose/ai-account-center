import Foundation
import ImageIO
import Vision
import simd

struct FrontImage {
    let orientation: CGImagePropertyOrientation
    let heightOverWidth: Double

    init?(display: CGAffineTransform, width: Int, height: Int) {
        guard width > 0, height > 0, display.b.isFinite, display.d.isFinite,
              max(abs(display.b), abs(display.d)) > 0 else { return nil }
        if abs(display.b) > abs(display.d) {
            orientation = display.b > 0 ? .leftMirrored : .rightMirrored
            heightOverWidth = Double(width) / Double(height)
        } else {
            orientation = display.d > 0 ? .upMirrored : .downMirrored
            heightOverWidth = Double(height) / Double(width)
        }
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
    case absent
    case unknown

    init(joint: (VNHumanHandPoseObservation.JointName) -> Point?) {
        self = .unknown
        guard let wrist = joint(.wrist), let index = joint(.indexMCP), let little = joint(.littleMCP),
              let thumb = joint(.thumbTip), let tip = joint(.indexTip) else { return }
        let width = simd_distance(index, little)
        let knuckles = (index + little) / 2
        let palm = knuckles - wrist
        let length = simd_length(palm)
        guard (0.065...0.42).contains(width), (0.55...2.1).contains(length / width) else { return }
        let center = (knuckles + wrist) / 2
        let gap = simd_distance(tip, thumb) / width
        if gap < 0.24 {
            guard simd_distance(tip, wrist) > length + width * 0.22,
                  simd_distance(tip, index) > width * 0.45 else { return }
            self = .pinch((thumb + tip) / 2, palm: center)
            return
        }
        guard gap > 0.55 else { return }
        self = .released
        guard let middle = joint(.middleTip), let ring = joint(.ringTip), let pinky = joint(.littleTip) else { return }
        func reach(_ point: Point) -> Double {
            simd_dot(point - knuckles, palm / length) / width
        }
        let others = [middle, ring, pinky]
        if reach(tip) > 0.55, others.allSatisfy({ reach($0) > 0.55 }), simd_distance(tip, pinky) > width * 0.75 {
            self = .open(center, width: width)
        } else if others.allSatisfy({ reach($0) < 0.28 && simd_distance($0, wrist) < length + 0.4 * width }) {
            if reach(tip) > 0.65 {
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
    let image: FrontImage
    let shape: HandShape

    init(_ hands: [HandShape], image: FrontImage) {
        self.image = image
        if hands.count < 2 {
            shape = hands.first ?? .absent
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
    private var sweep: [(time: TimeInterval, point: HandShape.Point, width: Double)] = []
    private var sweepLocked = false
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

    mutating func interrupt() {
        if pinchBounds != nil { pinchLocked = true }
        pinchBounds = nil
        holdStart = nil
        releaseStart = nil
        absentSince = nil
        sweep.removeAll(keepingCapacity: true)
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
        switch shape {
        case .pair(let center, let span):
            control = HandControl(.pair, at: center, image: image, span: span)
        case .point(let tip, _) where !leavingPair:
            control = HandControl(.point, at: tip, image: image)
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
        case .point, .open, .released, .flexed, .curling:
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
        guard case .open(let point, let width) = shape, !sweepLocked, time >= cooldownUntil else {
            sweep.removeAll(keepingCapacity: true)
            return nil
        }
        if let last = sweep.last,
           simd_distance(point, last.point) > 0.21 || !(0.68...1.47).contains(width / last.width) {
            sweep.removeAll(keepingCapacity: true)
        }
        sweep.append((time, point, width))
        sweep.removeAll { time - $0.time > 0.65 }
        guard sweep.count >= 4, let first = sweep.first, time - first.time >= 0.22 else { return nil }
        let dx = point.x - first.point.x
        guard abs(dx) >= max(0.21, 1.15 * max(first.width, width)) else { return nil }
        var travel = 0.0
        var steps = 0
        for (a, b) in zip(sweep, sweep.dropFirst()) {
            travel += simd_distance(a.point, b.point)
            if (b.point.x - a.point.x) * (dx < 0 ? -1 : 1) > min(0.025, (b.time - a.time) * 0.25) { steps += 1 }
        }
        guard steps >= 3, abs(dx) >= travel * 0.90,
              sweep.allSatisfy({ abs($0.point.y - first.point.y) <= 0.085 }) else { return nil }
        sweepLocked = true
        cooldownUntil = time + 0.95
        sweep.removeAll(keepingCapacity: true)
        return dx < 0 ? .next : .previous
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
    private(set) var enabled = false
    private var gestures = HandGestures()
    private var pending: TimeInterval?
    private var valid = false
    private var lastStart: (frame: TimeInterval, clock: TimeInterval)?

    mutating func configure(_ enabled: Bool) {
        if enabled != self.enabled { gestures = HandGestures() }
        self.enabled = enabled
        interrupt()
    }

    mutating func interrupt() {
        valid = false
        gestures.interrupt()
    }

    mutating func start(at timestamp: TimeInterval, now: TimeInterval) -> Bool {
        guard enabled, pending == nil, (0...0.12).contains(now - timestamp) else { return false }
        if let lastStart, timestamp - lastStart.frame < 0.048 || now - lastStart.clock < 0.042 { return false }
        lastStart = (timestamp, now)
        pending = timestamp
        valid = true
        return true
    }

    mutating func finish(_ observation: HandObservation?, at timestamp: TimeInterval, now: TimeInterval) -> HandEvent? {
        guard pending == timestamp else { return nil }
        pending = nil
        guard enabled, valid else { return nil }
        guard (0...0.18).contains(now - timestamp) else {
            interrupt()
            return nil
        }
        guard let observation else {
            configure(false)
            return .unavailable
        }
        return gestures.observe(observation, at: timestamp)
    }
}
