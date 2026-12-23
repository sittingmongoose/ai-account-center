import AVFoundation
import Synchronization

enum LandscapeFailure: Error { case unavailable }

@main
enum FeedChecks {
    private static let rate = 30
    private static let arrived = DispatchSemaphore(value: 0)
    private static let frames = Mutex([MacCameraFrame]())

    private static func picture(_ tick: Int, width: Int = 1920, height: Int = 1080) -> StandInCamera.Picture {
        var made: CVPixelBuffer?
        precondition(CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, nil, &made) == kCVReturnSuccess)
        let content = CVReadOnlyPixelBuffer(unsafeBuffer: made!)
        return .init(CMReadySampleBuffer(pixelBuffer: content, presentationTimeStamp: CMTime(value: Int64(tick), timescale: Int32(rate))))
    }

    private static func expect(_ ticks: [Int]) {
        for _ in ticks { precondition(arrived.wait(timeout: .now() + 20) == .success, "A picture did not arrive") }
        let seen = frames.withLock { frames in
            defer { frames.removeAll() }
            return frames
        }
        precondition(seen.map { Int(($0.timestamp * Double(rate)).rounded()) } == ticks)
        precondition(seen.allSatisfy { $0.picture.size.width == 1920 && $0.picture.size.height == 1080 })
    }

    static func main() throws {
        setvbuf(stdout, nil, _IOLBF, 0)
        let feed = MacCameraFeed(measuresCadence: true)
        let receive: @Sendable (MacCameraFrame) -> Void = { frame in
            frames.withLock { $0.append(frame) }
            arrived.signal()
        }
        let refused = DispatchSemaphore(value: 0)
        func start() { feed.start(receive, failed: { refused.signal() }) }

        let selected = try feed.configure(maximumRate: 60)
        precondition(selected["rate"] as? Double == Double(rate))
        start()
        let ticks = Array(3000..<3024)
        for tick in ticks {
            StandInCamera.deliver(picture(tick))
            _ = try feed.configure(maximumRate: 60)
        }
        expect(ticks)
        precondition(feed.takeMetrics()["feedFrames"] == Double(ticks.count))
        print("PASS the camera is set up anew while its pictures arrive, and none is lost")

        StandInCamera.deliver(picture(4000, width: 640, height: 480))
        StandInCamera.deliver(.init(CMReadySampleBuffer<Never>(markerAt: CMTime(value: 4001, timescale: Int32(rate)))))
        StandInCamera.drop(picture(4002))
        StandInCamera.deliver(picture(4003))
        expect([4003])
        let lost = feed.takeMetrics()
        precondition(lost["avFormat"] == 1 && lost["avMissingImage"] == 1 && lost["avLate"] == 1 && lost["feedFrames"] == 3)
        print("PASS pictures of the wrong size, without content or dropped by the camera are counted, not passed on")

        feed.stop()
        StandInCamera.deliver(picture(5000))
        StandInCamera.drop(picture(5001))
        start()
        StandInCamera.deliver(picture(5002))
        expect([5002])
        let fresh = feed.takeMetrics()
        precondition(fresh["feedFrames"] == 1 && fresh["avLate"] == 0)
        print("PASS nothing arrives between stop and start, and the counts begin again")

        feed.stop()
        StandInCamera.starts = false
        start()
        precondition(refused.wait(timeout: .now() + 20) == .success, "A camera that does not start was not reported")
        print("PASS a camera that does not start is reported")
    }
}
