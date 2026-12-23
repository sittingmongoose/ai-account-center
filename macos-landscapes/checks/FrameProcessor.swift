import CoreVideo
import Foundation
import Synchronization

private final class RecognitionProbe: Sendable {
    private struct Seen {
        var blockedCamera = false
        var calls = 0
        var frames = [MacCameraFrame]()
    }

    let entered = DispatchSemaphore(value: 0)
    let release = DispatchSemaphore(value: 0)
    let camera = DispatchSpecificKey<Bool>()
    private let facesAfterGap: Int?
    private let seen = Mutex(Seen())
    var blockedCamera: Bool { seen.withLock { $0.blockedCamera } }
    var calls: Int { seen.withLock { $0.calls } }
    var frames: [MacCameraFrame] { seen.withLock { $0.frames } }

    init(facesAfterGap: Int? = nil) {
        self.facesAfterGap = facesAfterGap
    }

    func detect(_ buffer: CVPixelBuffer, _ fov: Float) -> (Int, [MacFace]) {
        let calls = seen.withLock { $0.calls += 1; return $0.calls }
        if calls == 1 {
            let blocked = DispatchQueue.getSpecific(key: camera) == true
            seen.withLock { $0.blockedCamera = blocked }
            entered.signal()
            if !blocked { precondition(release.wait(timeout: .now() + 5) == .success) }
        }
        let w = CVPixelBufferGetWidth(buffer), h = CVPixelBufferGetHeight(buffer)
        let face = MacFace(CGPoint(x: 210, y: 180), CGPoint(x: 270, y: 180), width: w, height: h, fieldOfView: fov)!
        if calls > 1, let facesAfterGap {
            return (facesAfterGap, [face.placed(at: face.center * 1.07)])
        }
        return (1, [face])
    }

    func receive(_ frame: MacCameraFrame) {
        precondition(DispatchQueue.getSpecific(key: camera) == true)
        seen.withLock { $0.frames.append(frame) }
    }
}

extension Checks {
    static func frameProcessor() {
        var pixels: CVPixelBuffer?
        precondition(CVPixelBufferCreate(nil, 480, 360, kCVPixelFormatType_32BGRA, nil, &pixels) == kCVReturnSuccess)
        let buffer = pixels!
        precondition(CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess)
        let base = CVPixelBufferGetBaseAddress(buffer)!
        for y in 0..<360 {
            let row = base.advanced(by: y * CVPixelBufferGetBytesPerRow(buffer)).assumingMemoryBound(to: UInt32.self)
            for x in 0..<480 {
                let u = Float(x), v = Float(y)
                let feature = 52 * sin(0.07 * u + 0.105 * v) + 45 * cos(0.12 * u - 0.095 * v)
                row[x] = 0xff000000 | (UInt32(127 + feature) * 0x010101)
            }
        }
        precondition(CVPixelBufferUnlockBaseAddress(buffer, []) == kCVReturnSuccess)
        let picture = CVReadOnlyPixelBuffer(unsafeBuffer: buffer)
        for (intervening, reset) in [(0, false), (1, false), (8, false), (0, true)] {
            let probe = RecognitionProbe()
            let processor = MacFrameProcessor(search: probe.detect)
            processor.queue.setSpecific(key: probe.camera, value: true)
            func submit(_ index: Int) {
                let time = 1 + Double(index) / 30
                processor.queue.sync {
                    processor.submit(picture, at: time, fieldOfView: 48, receive: probe.receive)
                }
            }
            func finish() {
                let drained = DispatchSemaphore(value: 0)
                processor.finish { drained.signal() }
                precondition(drained.wait(timeout: .now() + 5) == .success)
            }
            submit(0)
            precondition(probe.entered.wait(timeout: .now() + 5) == .success)
            precondition(!probe.blockedCamera, "Acquisition ran synchronously on the camera queue")
            for index in 0..<intervening { submit(index + 1) }
            if reset { processor.queue.sync { processor.reset() } }
            if intervening > 0 {
                precondition(probe.frames.count == intervening + 1)
                precondition(probe.frames.allSatisfy { $0.candidates.isEmpty && $0.detection == nil })
            }
            probe.release.signal()
            finish()
            precondition(probe.calls == 1)
            if reset { precondition(probe.frames.isEmpty) }
            if intervening == 0 && !reset {
                precondition(probe.frames.count == 1 && probe.frames[0].detection?.timestamp == 1)
                precondition(probe.frames[0].candidates.count == 1)
            }
            submit(intervening + 1)
            finish()
            let last = probe.frames.last!
            precondition(last.timestamp == 1 + Double(intervening + 1) / 30 && last.candidates.count == 1)
            if reset || intervening == 8 {
                precondition(last.flow == nil && last.detection?.timestamp == last.timestamp && probe.calls == 2)
            } else {
                precondition(last.flow != nil && probe.calls == 1)
            }
            let expected = reset ? [1] : Array(0...intervening + 1)
            precondition(probe.frames.map(\.timestamp) == expected.map { 1 + Double($0) / 30 })
        }
        for faces in [2, 1] {
            let probe = RecognitionProbe(facesAfterGap: faces)
            let processor = MacFrameProcessor(search: probe.detect)
            processor.queue.setSpecific(key: probe.camera, value: true)
            probe.release.signal()
            for time in [1.0, 1.03, 1.23] {
                processor.queue.sync {
                    processor.submit(picture, at: time, fieldOfView: 48, receive: probe.receive)
                }
                let drained = DispatchSemaphore(value: 0)
                processor.finish { drained.signal() }
                precondition(drained.wait(timeout: .now() + 5) == .success)
            }
            precondition(probe.frames.count == 3 && probe.frames[1].flow != nil)
            let previous = probe.frames[0].candidates.first!.center
            let last = probe.frames.last!
            let raw = last.detection!.candidates.first!.center
            precondition(last.flow == nil && last.detection!.faces == faces)
            precondition(raw.z < previous.z - 0.03)
            let shown = last.candidates.first!.center
            print("Single and multiple face recovery", faces, "depth shift mm", (shown.z - previous.z) * 1000)
            if faces == 2 {
                precondition(shown == raw)
            } else {
                precondition(abs(shown.z - previous.z) < 0.009, "The raw detection replaced a matched viewpoint")
            }
        }
        print("PASS camera delivery during recognition, measured flow, stale result and reset")
    }
}
