import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation

extension Checks {
    static func cameraFormats() {
        var lost = MacCaptureLoss()
        precondition(lost.take().values.allSatisfy { $0 == 0 })
        lost.dropped(kCMSampleBufferDroppedFrameReason_FrameWasLate)
        lost.dropped(kCMSampleBufferDroppedFrameReason_FrameWasLate)
        lost.dropped(kCMSampleBufferDroppedFrameReason_OutOfBuffers)
        lost.dropped(kCMSampleBufferDroppedFrameReason_Discontinuity)
        lost.dropped(nil)
        lost.dropped("unspecified" as CFString)
        lost.rejected(.unconfigured)
        lost.rejected(.geometry)
        lost.rejected(.clock)
        let report = lost.take()
        precondition(report["avLate"] == 2 && report["avBuffers"] == 1 && report["avDiscontinuity"] == 1)
        precondition(report["avOther"] == 2 && report["avMissingImage"] == 1 && report["avFormat"] == 1)
        precondition(report["avClock"] == 1 && report.values.reduce(0,+) == 9)
        precondition(lost.take().values.allSatisfy { $0 == 0 }, "Frame loss belongs to one reporting interval")
        var cadence = MacFeedCadence()
        cadence.receive(100, arrivalTime: 200)
        let singleFrame = cadence.take()
        precondition(singleFrame["feedFrames"] == 1 && singleFrame["feedHz"] == nil && singleFrame["arrivalHz"] == nil)
        for i in 1...30 {
            cadence.receive(100 + Double(i)/30, arrivalTime: 200 + Double(i)/24)
        }
        let delayed = cadence.take()
        precondition(delayed["feedFrames"] == 30 && delayed["feedIntervals"] == 30)
        precondition(abs(delayed["feedHz"]! - 30) < 0.000001)
        precondition(abs(delayed["arrivalHz"]! - 24) < 0.000001)
        precondition(cadence.take() == ["feedFrames": 0])
        for i in 1...30 {
            let sample = Double(i)/30
            cadence.receive(101 + sample, arrivalTime: 201.25 + sample)
        }
        let steady = cadence.take()
        precondition(steady["feedIntervals"] == 30 && steady["arrivalIntervals"] == 30)
        precondition(abs(steady["feedHz"]! - 30) < 0.000001 && abs(steady["arrivalHz"]! - 30) < 0.000001)
        precondition(abs(steady["feedSpanMs"]! - 1000) < 0.000001 && abs(steady["arrivalSpanMs"]! - 1000) < 0.000001)
        let sensor = MacCameraFormat.reference
        let letterbox = CGSize(width: 1280, height: 720)
        struct FaceFormat: Equatable {
            let fps: Int
            let pixels: CGSize
        }
        let live = FaceFormat(fps: 60, pixels: sensor)
        let slow = FaceFormat(fps: 30, pixels: sensor)
        let cropped = FaceFormat(fps: 60, pixels: letterbox)
        func match(_ rate: FaceCaptureRate, _ options: [FaceFormat], _ size: CGSize) -> FaceFormat? {
            rate.format(in: options, matching: size, rate: \.fps, resolution: \.pixels)
        }
        precondition(FaceCaptureRate.preferred(nil) == .matched, "The built-in camera must start at 30 Hz")
        precondition(FaceCaptureRate.preferred("120") == .matched && FaceCaptureRate.preferred("bad") == .matched)
        precondition(FaceCaptureRate.preferred("30") == .matched && FaceCaptureRate.preferred("60") == .live)
        precondition(FaceCaptureRate.configured == FaceCaptureRate.preferred(ProcessInfo.processInfo.environment["LANDSCAPE_SENSOR"]))
        precondition(FaceCaptureRate.requested("60") == .live)
        precondition(FaceCaptureRate.requested("30") == .matched)
        precondition(FaceCaptureRate.requested("120") == nil && FaceCaptureRate.requested(nil) == nil)
        precondition(match(.live, [slow,cropped,live], sensor) == live)
        precondition(match(.live, [slow,cropped], sensor) == cropped)
        precondition(match(.live, [slow], sensor) == nil)
        precondition(match(.matched, [slow,cropped], letterbox) == nil)
        precondition(match(.matched, [slow,live], sensor) == slow)
        let small = FaceFormat(fps: 30, pixels: letterbox)
        precondition(match(.matched, [cropped,slow,small,live], FaceCaptureSize.requested("1280x720")!) == small)
        for wrong in [nil,"","1280","1280x","x720","0x720","1280x-720","1280x720x3","wide"] {
            precondition(FaceCaptureSize.requested(wrong) == nil, "Keep the camera's own picture size for \(wrong ?? "nothing")")
        }
        var camera = CaptureCadence()
        for i in 0...30 where i != 12 && i != 21 && i != 22 {
            camera.receive(40 + Double(i) * 1.001 / 30)
        }
        let first = camera.take(requested: .matched)
        precondition(first["longIntervals"] == 2 && first["missedFramesEstimate"] == 3, "Report missed camera samples separately from the average rate")
        camera.receive(41 + 0.001 + 1.0/30)
        let next = camera.take(requested: .matched)
        precondition(next["longIntervals"] == 0 && next["missedFramesEstimate"] == 0)
        for i in 1...30 { camera.receive(42 + Double(i) / 30) }
        let reduced = camera.take(requested: .live)
        precondition(reduced["longIntervals"] == 30 && reduced["missedFramesEstimate"]! > 30)
        camera.receive(44)
        let unselected = camera.take(requested: nil)
        precondition(unselected["intervals"] == 1 && unselected["longIntervals"] == nil && unselected["missedFramesEstimate"] == nil)
        let hz120 = CMTime(value: 1, timescale: 120)
        let hz60 = CMTime(value: 1, timescale: 60)
        let hz5994 = CMTime(value: 1001, timescale: 60000)
        let hz30 = CMTime(value: 1, timescale: 30)
        let hz15 = CMTime(value: 1, timescale: 15)
        func mode(_ index: Int, _ size: CGSize, _ fast: CMTime, _ slow: CMTime, _ ceiling: Int = 60) -> MacCameraFormat? {
            MacCameraFormat(index: index, size: size, shortest: fast, longest: slow, maximumRate: ceiling)
        }

        let native = mode(0, sensor, hz30, hz15)!
        let fast = mode(1, letterbox, hz60, hz30)!
        let fractional = mode(2, sensor, hz5994, hz5994)!
        let variable = mode(3, sensor, hz120, hz15)!
        precondition(MacCameraFormat.best(in: []) == nil)
        precondition(native.rate == 30 && native.coversReference)
        precondition(!fast.coversReference && fast.rate == 60)
        precondition(fractional.duration == hz5994 && fractional.rate < 60)
        precondition(variable.duration == hz60)
        precondition(mode(4, sensor, hz60, hz30, 30)?.duration == hz30)
        precondition(mode(4, sensor, hz60, hz60, 30) == nil)
        precondition(mode(4, sensor, hz120, hz120) == nil)
        precondition(mode(4, sensor, hz15, hz60) == nil)
        precondition(mode(4, .zero, hz30, hz15) == nil)
        precondition(mode(4, sensor, .invalid, hz15) == nil)
        precondition(mode(4, sensor, hz30, .indefinite) == nil)
        precondition(MacCameraFormat.best(in: [native, fractional, fast])?.index == fast.index)
        precondition(MacCameraFormat.best(in: [fast, variable])?.index == variable.index)
        precondition(MacCameraFormat.best(in: [fractional, native])?.index == fractional.index)

        let fullHD = CGSize(width: 1920, height: 1080)
        let webcam1080 = mode(5, fullHD, hz30, hz15, 30)!
        let tall = mode(6, CGSize(width: 1760, height: 1328), hz30, hz15, 30)!
        let hd = mode(7, letterbox, hz30, hz15, 30)!
        let slowerWide = mode(8, fullHD, hz15, hz15, 30)!
        let larger = mode(9, CGSize(width: 3840, height: 2160), hz30, hz15, 30)!
        precondition(tall.coversReference && !webcam1080.coversReference)
        precondition(MacCameraFormat.best(in: [tall, webcam1080])?.index == webcam1080.index,
                     "Prefer 1080p for matched webcam rates even when the other format is closer to the Duo sensor")
        precondition(MacCameraFormat.best(in: [webcam1080, hd, native, tall, larger])?.index == webcam1080.index)
        precondition(MacCameraFormat.best(in: [larger, native, tall, hd, webcam1080])?.index == webcam1080.index)
        precondition(MacCameraFormat.best(in: [slowerWide, tall])?.index == tall.index)
        precondition(MacCameraFormat.best(in: [native, hd])?.index == native.index)
        precondition(MacCameraFormat.best(in: [hd, larger])?.index == hd.index)
        precondition(MacCameraFormat.best(in: [webcam1080, fractional])?.index == fractional.index)

        let full = kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        let video = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        let bgra = kCVPixelFormatType_32BGRA
        precondition(MacCameraFormat.output(from: [bgra, video, full]) == full)
        precondition(MacCameraFormat.output(from: [bgra, video]) == video)
        precondition(MacCameraFormat.output(from: [bgra]) == bgra)
        precondition(MacCameraFormat.output(from: []) == nil)

        precondition(MacCameraFormat.horizontalField(millidegrees: 62_125) == 62.125)
        for value: Float? in [nil, 0, -1, 180_000, .infinity, .nan] {
            precondition(MacCameraFormat.horizontalField(millidegrees: value) == nil)
        }
        let a = CGPoint(x: 590, y: 360), b = CGPoint(x: 690, y: 360)
        let narrow = MacFace(a, b, width: 1280, height: 720, fieldOfView: 55)!
        let wide = MacFace(a, b, width: 1280, height: 720, fieldOfView: 90)!
        precondition(narrow.center.z < wide.center.z)
        precondition(abs(wide.center.z + 0.4032) < 0.0001)
        precondition(MacFace(a, b, width: 1280, height: 720, fieldOfView: .nan) == nil)
        precondition(MacFace(a, b, width: 1280, height: 720, fieldOfView: 180) == nil)
        print("PASS built-in camera formats, fractional rates, color conversion and field of view")
    }
}
