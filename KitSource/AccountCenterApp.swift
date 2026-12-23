import UIKit
import SwiftUI
import Metal
import ARKit
import AVFoundation
import WebKit
import CryptoKit
import Darwin
import Synchronization

@MainActor
final class RecordShelf: NSObject, WKURLSchemeHandler {
    static let home = URL(string: "studioaudio://local/Studio.html")!
    static let files: [String: String] = [
        "studioaudio://local/pkg/195b59a74928/score-skyline.mp3": "195b59a74928",
        "studioaudio://local/pkg/f6b652ba1396/score-columns.mp3": "f6b652ba1396",
        "studioaudio://local/pkg/81930f3aa5c0/score-ribbon.mp3": "81930f3aa5c0",
        "studioaudio://local/pkg/cc9e6167b376/score-heat.mp3": "cc9e6167b376",
        "studioaudio://local/pkg/d03896774131/score-stack.mp3": "d03896774131",
        "studioaudio://local/pkg/92154c93ae4e/score-deck.mp3": "92154c93ae4e",
        "studioaudio://local/pkg/3bffea100af0/score-ring.mp3": "3bffea100af0",
        "studioaudio://local/pkg/36167edf960d/score-beams.mp3": "36167edf960d",
        "studioaudio://local/pkg/faf416037bae/field-skyline.mp3": "faf416037bae",
        "studioaudio://local/pkg/8ec439da73dc/field-columns.mp3": "8ec439da73dc",
        "studioaudio://local/pkg/8843f83192fd/field-ribbon.mp3": "8843f83192fd",
        "studioaudio://local/pkg/b6dc7a5d763a/field-heat.mp3": "b6dc7a5d763a",
        "studioaudio://local/pkg/e6afaf141a3f/field-stack.mp3": "e6afaf141a3f",
        "studioaudio://local/pkg/e77044073a0a/field-deck.mp3": "e77044073a0a",
        "studioaudio://local/pkg/d2570e2b6c92/field-ring.mp3": "d2570e2b6c92",
        "studioaudio://local/pkg/c4f29763a3a1/field-beams.mp3": "c4f29763a3a1",
        "studioaudio://local/pkg/1c46eb745aa5/touch.mp3": "1c46eb745aa5",
    ]
    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url,
              url == Self.home || Self.files[url.absoluteString] != nil,
              let location = Bundle.main.url(forResource: url.deletingPathExtension().lastPathComponent, withExtension: url.pathExtension),
              let bytes = try? Data(contentsOf: location, options: .mappedIfSafe)
        else {
            task.didFailWithError(URLError(.fileDoesNotExist))
            return
        }
        if let digest = Self.files[url.absoluteString], !SHA256.hash(data: bytes).prefix(6).map({ String(format: "%02x", $0) }).joined().elementsEqual(digest) {
            task.didFailWithError(URLError(.cannotDecodeContentData))
            return
        }
        let type = url == Self.home ? "text/html" : "audio/mpeg"
        guard let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": type + (url == Self.home ? "; charset=utf-8" : ""), "Content-Length": String(bytes.count)]) else { task.didFailWithError(URLError(.badServerResponse)); return }
        task.didReceive(response)
        task.didReceive(bytes)
        task.didFinish()
    }
    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {}
}

import Vision

final class WideCost: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, Sendable {
    private struct Ledger {
        var due = 0.0
        var spec = [Int]()
        var results = [[Double]]()
        var failures = 0
    }
    private let data = DispatchQueue(label:"comparison.wide.data", qos:.userInitiated)
    private let deviceQueue = DispatchQueue(label:"comparison.wide.input", qos:.userInitiated)
    private let mode: Int
    private let session = Mutex<AVCaptureSession?>(nil)
    private let ledger = Mutex(Ledger())
    init(_ mode: Int) {
        self.mode = mode
        super.init()
    }
    func start(_ size: Int32, rate: Int32, primary: Bool) {
        deviceQueue.async { [self] in
            do {
                try session.withLock {
                    $0 = try assemble(size, rate: rate, primary: primary)
                    $0?.startRunning()
                }
            } catch { ledger.withLock { $0.failures += 1 } }
        }
    }
    func stop() {
        deviceQueue.async { [self] in session.withLock { $0?.stopRunning(); $0 = nil } }
    }
    private func assemble(_ size:Int32, rate: Int32, primary: Bool) throws -> sending AVCaptureSession {
        guard let device = primary ? ARFaceTrackingConfiguration.configurableCaptureDeviceForPrimaryCamera
                : AVCaptureDevice.default(.builtInInnerUltraWideCamera,for:.video,position:.front) else { throw CocoaError(.fileReadUnknown) }
        let capture = AVCaptureSession()
        let output = AVCaptureVideoDataOutput()
        let input = try AVCaptureDeviceInput(device:device)
        guard let format = device.formats.first(where: { f in
            let d = CMVideoFormatDescriptionGetDimensions(f.formatDescription)
            return d.width == size && 4 * d.height == size * 3 && f.videoSupportedFrameRateRanges.contains { $0.minFrameRate <= Double(rate) && $0.maxFrameRate >= Double(rate) }
        }), capture.canAddInput(input) else { throw CocoaError(.fileReadUnknown) }
        capture.beginConfiguration()
        capture.addInput(input)
        guard capture.canAddOutput(output) else { capture.commitConfiguration();throw CocoaError(.fileReadUnknown) }
        capture.addOutput(output)
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self,queue:data)
        capture.sessionPreset = .inputPriority
        try device.lockForConfiguration()
        device.activeFormat = format
        device.activeVideoMinFrameDuration = CMTime(value:1,timescale:rate)
        device.activeVideoMaxFrameDuration = CMTime(value:1,timescale:rate)
        device.unlockForConfiguration()
        if let connection = output.connection(with:.video) {
            if connection.isVideoStabilizationSupported { connection.preferredVideoStabilizationMode = .off }
            if connection.isVideoMirroringSupported {
                connection.automaticallyAdjustsVideoMirroring = false
                connection.isVideoMirrored = false
            }
        }
        capture.commitConfiguration()
        return capture
    }
    func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer, from connection: AVCaptureConnection) {
        let t = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample))
        guard let image = CMSampleBufferGetImageBuffer(sample) else { return }
        let face = VNDetectFaceLandmarksRequest()
        let hand = VNDetectHumanHandPoseRequest()
        hand.maximumHandCount = 2
        let start = CACurrentMediaTime()
        let useHand = mode >= 2 && ledger.withLock { ledger in
            guard t >= ledger.due else { return false }
            ledger.due = t + 0.060
            return true
        }
        var requests = [VNRequest]()
        if mode != 0 && (mode != 3 || useHand) { requests.append(face) }
        if useHand { requests.append(hand) }
        var failed = false
        if !requests.isEmpty {
            do {
                try VNImageRequestHandler(cvPixelBuffer:image,orientation:.leftMirrored).perform(requests)
            } catch { failed = true }
        }
        let finish = CACurrentMediaTime()
        let faces = requests.isEmpty ? 0 : face.results?.count ?? 0
        let hands = useHand ? hand.results?.count ?? 0 : 0
        let view = [CVPixelBufferGetWidth(image),CVPixelBufferGetHeight(image),Int(connection.videoRotationAngle)]
        ledger.withLock {
            if $0.spec.isEmpty { $0.spec = view }
            if failed { $0.failures += 1 }
            $0.results.append([(start-t)*1000,(finish-t)*1000,(finish-start)*1000,Double(faces),Double(hands),useHand ? 1 : 0,requests.isEmpty ? 0 : 1])
        }
    }
    func report() -> [String:Any] {
        let (rows, spec, failures) = ledger.withLock { ledger in
            defer { ledger.results.removeAll(keepingCapacity:true) }
            return (ledger.results, ledger.spec, ledger.failures)
        }
        let busy = rows.filter { $0[6] == 1 }
        let together = rows.filter { $0[5] == 1 }
        let faced = busy.filter { $0[3] > 0 }
        func percentile(_ a:[[Double]],_ slot:Int,_ share:Int) -> Double { a.isEmpty ? 0 : a.map { $0[slot] }.sorted()[a.count*share/100] }
        var fields: [String:Any] = ["wideView":spec,"wideFrames":rows.count,"widePoses":busy.count,"wideHands":together.count,"wideError":failures,"wideAge":percentile(rows,0,50),"wideDone":percentile(busy,1,50),"wideCost":percentile(busy,2,50),"wideBoth":percentile(together,2,50),"wideAge95":percentile(rows,0,95),"wideDone95":percentile(busy,1,95),"wideCost95":percentile(busy,2,95),
        "wideSeen":rows.reduce(0) { $0+$1[3]+$1[4] }]
        fields["wideFaceFrames"] = faced.count
        if !faced.isEmpty {
            fields["wideFaceDone"] = percentile(faced,1,50)
            fields["wideFaceDone95"] = percentile(faced,1,95)
            fields["wideFaceCost"] = percentile(faced,2,50)
            fields["wideFaceCost95"] = percentile(faced,2,95)
        }
        return fields
    }
}


final class InsideReadout: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, AVCaptureDepthDataOutputDelegate, Sendable {
    private struct Reading {
        var captures = 0
        var depthCount = 0
        var depthInfo = [String:any Sendable]()
        var started = 0.0
        var times = [Double]()
        var last = [Double]()
        var sizes = [Int]()
    }
    private let data = DispatchQueue(label:"demo.field")
    private let enough = DispatchSemaphore(value:0)
    private let reading = Mutex(Reading())
    func depthDataOutput(_ output: AVCaptureDepthDataOutput, didOutput depth: AVDepthData, timestamp: CMTime, connection:AVCaptureConnection) {
        let map = depth.depthDataMap
        var info: [String:any Sendable] = ["absolute": depth.depthDataAccuracy == .absolute, "high": depth.depthDataQuality == .high,
                                           "pixels": [CVPixelBufferGetWidth(map), CVPixelBufferGetHeight(map)]]
        if let calibration = depth.cameraCalibrationData {
            let K = calibration.intrinsicMatrix
            let size = calibration.intrinsicMatrixReferenceDimensions
            info["K"] = [Double(K[0].x), Double(K[1].y), Double(K[2].x), Double(K[2].y), Double(size.width), Double(size.height)]
        }
        reading.withLock { reading in
            reading.depthCount += 1
            if reading.depthCount == 1 { reading.started = timestamp.seconds }
            info["count"] = reading.depthCount
            info["elapsed"] = timestamp.seconds - reading.started
            reading.depthInfo.merge(info) { _, new in new }
        }
    }
    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        let time = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sampleBuffer))
        let size = CMSampleBufferGetImageBuffer(sampleBuffer).map { [CVPixelBufferGetWidth($0), CVPixelBufferGetHeight($0)] }
        var intrinsics: [Double]?
        if let values = CMGetAttachment(sampleBuffer, key:kCMSampleBufferAttachmentKey_CameraIntrinsicMatrix, attachmentModeOut:nil) as? Data, values.count >= MemoryLayout<matrix_float3x3>.size {
            let K = values.withUnsafeBytes { $0.loadUnaligned(as:matrix_float3x3.self) }
            intrinsics = [Double(K[0].x), Double(K[1].y), Double(K[2].x), Double(K[2].y)]
        }
        let captures = reading.withLock { reading in
            reading.captures += 1
            reading.times.append(time)
            if let size { reading.sizes = size }
            if let intrinsics { reading.last = intrinsics }
            return reading.captures
        }
        if captures == 20 { enough.signal() }
    }
    func measure(width: Int32, height: Int32, rate: Int32) throws -> String {
        var result = [String:Any]()
        let devices = AVCaptureDevice.DiscoverySession(deviceTypes:[.builtInInnerUltraWideCamera,.builtInWideAngleCamera,.builtInUltraWideCamera,.builtInTrueDepthCamera,.builtInOuterUltraWideCamera], mediaType:.video, position:.front)
        result["available"] = devices.devices.map { $0.deviceType.rawValue }
        result["sets"] = devices.supportedMultiCamDeviceSets.map { $0.map { $0.deviceType.rawValue }.sorted() }
        guard let device = devices.devices.first(where: { $0.deviceType == .builtInInnerUltraWideCamera }) else { return "{}" }
        let session = AVCaptureSession()
        let output = AVCaptureVideoDataOutput()
        let input = try AVCaptureDeviceInput(device:device)
        let options = device.formats.filter { format in
            let size = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
            return size.width == width && size.height == height && format.videoSupportedFrameRateRanges.contains(where: { $0.maxFrameRate >= Double(rate) && $0.minFrameRate <= Double(rate) })
        }
        guard let selected = options.first, session.canAddInput(input) else { return "{}" }
        session.beginConfiguration()
        session.addInput(input)
        guard session.canAddOutput(output) else { session.commitConfiguration(); return "{}" }
        session.addOutput(output)
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue:data)
        session.sessionPreset = .inputPriority
        let depthFeed = AVCaptureDepthDataOutput()
        let formats = selected.supportedDepthDataFormats
        let matches = formats.filter {
            let code = CMFormatDescriptionGetMediaSubType($0.formatDescription)
            return (code == kCVPixelFormatType_DepthFloat16 || code == kCVPixelFormatType_DepthFloat32) && $0.videoSupportedFrameRateRanges.contains(where:{ $0.maxFrameRate >= Double(rate) })
        }.sorted { CMVideoFormatDescriptionGetDimensions($0.formatDescription).width > CMVideoFormatDescriptionGetDimensions($1.formatDescription).width }
        result["supported"] = formats.map { f in
            let s = CMVideoFormatDescriptionGetDimensions(f.formatDescription)
            return [Int(s.width), Int(s.height), Int(CMFormatDescriptionGetMediaSubType(f.formatDescription)), Int(f.videoSupportedFrameRateRanges.map(\.maxFrameRate).max() ?? 0)]
        }
        let available = session.canAddOutput(depthFeed)
        if available {
            session.addOutput(depthFeed)
            depthFeed.alwaysDiscardsLateDepthData = true
            depthFeed.isFilteringEnabled = false
            depthFeed.setDelegate(self,callbackQueue:data)
        }
        result["linked"] = available
        try device.lockForConfiguration()
        device.activeFormat = selected
        if available, let match = matches.first { device.activeDepthDataFormat = match }
        device.activeVideoMinFrameDuration = CMTime(value:1,timescale:rate)
        device.activeVideoMaxFrameDuration = CMTime(value:1,timescale:rate)
        device.unlockForConfiguration()
        if let connection = output.connection(with:.video) {
            if connection.isVideoStabilizationSupported { connection.preferredVideoStabilizationMode = .off }
            if connection.isCameraIntrinsicMatrixDeliverySupported { connection.isCameraIntrinsicMatrixDeliveryEnabled = true }
            result["delivery"] = connection.isCameraIntrinsicMatrixDeliveryEnabled
            result["rotation"] = connection.videoRotationAngle
        }
        if let dc = depthFeed.connection(with:.depthData) { dc.isEnabled = true }
        session.commitConfiguration()
        session.startRunning()
        _ = enough.wait(timeout:.now() + 3)
        session.stopRunning()
        result["activeFov"] = device.activeFormat.videoFieldOfView
        result["correctedFov"] = device.activeFormat.geometricDistortionCorrectedVideoFieldOfView
        result["zoom"] = device.videoZoomFactor
        result["minimumZoom"] = device.minAvailableVideoZoomFactor
        result["multiCam"] = selected.isMultiCamSupported
        result["depth"] = selected.supportedDepthDataFormats.count
        result["requested"] = [width,height,rate]
        let read = data.sync { reading.withLock { $0 } }
        result["count"] = read.captures
        result["size"] = read.sizes
        result["intrinsics"] = read.last
        result["depthInfo"] = read.depthInfo
        if read.times.count >= 10 { result["elapsed"] = read.times.last! - read.times[read.times.count-10] }
        return String(decoding:try JSONSerialization.data(withJSONObject:result),as:UTF8.self)
    }
}

@main
struct LandscapeDemo: App {
    var body: some Scene {
        WindowGroup {
            if GradeTrial.requested {
                GradeHost().ignoresSafeArea().statusBarHidden().persistentSystemOverlays(.hidden)
            } else {
                LandscapeHost().ignoresSafeArea().statusBarHidden()
            }
        }
    }
}

struct LandscapeHost: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> DemoController { DemoController() }
    func updateUIViewController(_ uiViewController: DemoController, context: Context) {}
}

final class FoldSurvey: UIView {
    lazy var grid = FoldSurveyGrid(quietMillimeters: ProcessInfo.processInfo.environment["LANDSCAPE_QUIET_MM"])
    let markers = [21344956, 1836774, 28249821, 17012215, 28226852, 30672941, 13883372, 14816363, 17654066, 20004773, 20770307, 27450048, 31861521, 6189414, 33356968, 5366655, 9938776, 12493423, 16141764, 17178088, 19782261, 22078528, 23792801, 12194526, 27054115, 27629938, 29609611, 2245190, 3905138, 2368059, 2570094, 3573875, 4247758, 4893384, 4604858, 8024042, 10062508, 8573185, 10136861, 8797298]
    var edgesOnly = false
    override func draw(_ rect: CGRect) {
        guard let g = UIGraphicsGetCurrentContext() else { return }
        g.setShouldAntialias(false)
        let panel = FoldSurveyGrid.panel
        g.scaleBy(x:bounds.width / panel.width, y:bounds.height / panel.height)
        let tint = UIColor(white:0.76, alpha:1)
        let marks = grid.marks(edgesOnly: edgesOnly)
        g.setFillColor(tint.cgColor)
        if grid.quiet == nil && !edgesOnly {
            g.fill(panel)
        } else {
            let radius = 7 + (grid.quiet ?? 2)
            for (_,center) in marks {
                g.fill(CGRect(x:center.x-radius, y:center.y-radius, width:2*radius, height:2*radius))
            }
        }
        for (id,center) in marks {
            let x = center.x, y = center.y, bits = markers[id]
            g.setFillColor(UIColor.black.cgColor)
            g.fill(CGRect(x:x-7,y:y-7,width:14,height:14))
            g.setFillColor(tint.cgColor)
            for i in 0..<25 where bits & (1 << (24-i)) != 0 {
                g.fill(CGRect(x:x-5+CGFloat(i % 5)*2,y:y-5+CGFloat(i / 5)*2,width:2,height:2))
            }
        }
    }
}

@MainActor
final class StudioHandler: NSObject, WKScriptMessageHandler {
    weak var owner: DemoController?
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let owner, message.name == "studio", message.webView === owner.soundKit, message.frameInfo.isMainFrame,
              message.webView?.url == RecordShelf.home,
              let data = message.body as? DemoController.Message else { return }
        owner.soundMessage(data)
    }
}

struct ParallaxGuard {
    var sample: SIMD3<Float>?
    var time = 0.0
    var moving = false
    mutating func note(_ point: SIMD3<Float>?, at now: Double) -> Bool {
        let previous = moving
        let elapsed = now - time
        if let point, let sample, elapsed >= 0, elapsed <= 0.18 {
            guard elapsed >= 0.08 else { return false }
            let d = point - sample
            let limit = Float(25 * elapsed)
            moving = d.x*d.x + d.y*d.y + d.z*d.z > limit*limit
        } else {
            moving = point == nil || sample != nil
        }
        sample = point
        time = now
        return moving != previous
    }
}

struct SightFit {
    private var samples: [(t: Double, bias: Float)] = []
    private var results: [Float] = []
    private var next = 0.0
    var position: Float { [0,-12,12][results.count] }
    var trial: Int { results.count + 1 }
    var instruction: String {
        "Line \(trial) of 3  ·  Keep both eyes open. Lean sideways until the line looks straight through the fold. Hold still and tap Straight."
    }
    mutating func add(x: Float?, half: Float, at t: Double) {
        guard let x, x.isFinite, (19...42).contains(half), t.isFinite, t >= next else {
            samples.removeAll(keepingCapacity:true)
            return
        }
        if let last = samples.last?.t, t <= last || t-last > 0.095 {
            samples.removeAll(keepingCapacity:true)
        }
        samples.removeAll { t - $0.t > 0.35 }
        samples.append((t,(position-x)/half))
    }
    enum Result: Equatable { case retry(String), advance, fit(Float) }
    mutating func accept(at t: Double) -> Result {
        guard let last = samples.last, t >= last.t, t-last.t < 0.21 else {
            return .retry("Look toward the camera with both eyes open")
        }
        guard samples.count >= 5, let first = samples.first, last.t-first.t >= 0.17 else {
            return .retry("Hold still for a moment and tap again")
        }
        let sorted = samples.map(\.bias).sorted()
        guard sorted[sorted.count-2] - sorted[1] < 0.12 else {
            return .retry("Hold your head still as you tap")
        }
        let value = sorted[sorted.count/2]
        guard abs(value) <= 1.08 else {
            return .retry("Move a little closer to the line and try again")
        }
        next = t+0.18
        samples.removeAll(keepingCapacity:true)
        results.append(value)
        if results.count < 3 { return .advance }
        let estimates = results.sorted()
        self = SightFit()
        next = t+0.18
        guard estimates[2] - estimates[0] <= 0.28 else {
            return .retry("Those views differed. Try the three lines again.")
        }
        return .fit(max(-1,min(1,estimates[1])))
    }
}

@MainActor
final class DepthPick: UITapGestureRecognizer {
    var touching: ((Bool) -> Void)?
    var pressed: ((CGPoint, Double) -> Void)?
    var origin: CGPoint?
    var started: Double?

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        if origin == nil, let touch = touches.first, let view, view.bounds.width > 0, view.bounds.height > 0 {
            let position = touch.location(in: view)
            let time = Date().timeIntervalSince1970 - max(0, CACurrentMediaTime() - touch.timestamp)
            origin = position
            started = time
            pressed?(position, time)
        }
        touching?(true)
        super.touchesBegan(touches, with: event)
    }

    override func reset() {
        super.reset()
        origin = nil
        started = nil
        touching?(false)
    }
}

@MainActor
final class StudioActivity: UIGestureRecognizer {
    var onContact: (Bool) -> Void = { _ in }
    private var fingers = Set<UITouch>()
    override func canPrevent(_ preventedGestureRecognizer: UIGestureRecognizer) -> Bool { false }
    override func canBePrevented(by preventingGestureRecognizer: UIGestureRecognizer) -> Bool { false }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        let started = fingers.isEmpty
        fingers.formUnion(touches)
        if started { onContact(true) }
    }
    private func finish(_ touches: Set<UITouch>) {
        fingers.subtract(touches)
        if fingers.isEmpty {
            onContact(false)
            state = .failed
        }
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) { finish(touches) }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) { finish(touches) }
    override func reset() {
        if !fingers.isEmpty {
            fingers.removeAll()
            onContact(false)
        }
        super.reset()
    }
}

enum StudioMenuTab: Int, CaseIterable {
    case scenes, view, tracking, sound
    var title: String {
        switch self {
        case .scenes: "Scenes"
        case .view: "View"
        case .tracking: "Tracking"
        case .sound: "Sound"
        }
    }
    var accessibilityIdentifier: String { "MenuTab." + title }
}

enum HourPeriod: Int, CaseIterable {
    case night, morning, afternoon, evening
    var title: String {
        switch self {
        case .night: "Night"
        case .morning: "Morning"
        case .afternoon: "Afternoon"
        case .evening: "Evening"
        }
    }
    var hours: ClosedRange<Int> {
        switch self {
        case .night: 0...5
        case .morning: 6...11
        case .afternoon: 12...17
        case .evening: 18...23
        }
    }
    static func period(for hour: Int) -> HourPeriod {
        let normalized = ((hour % 24) + 24) % 24
        return HourPeriod(rawValue: normalized / 6) ?? .morning
    }
    static func format(_ hour: Int) -> String {
        let normalized = ((hour % 24) + 24) % 24
        let display = normalized % 12 == 0 ? 12 : normalized % 12
        return "\(display) \(normalized < 12 ? "AM" : "PM")"
    }
}

enum StudioMenuAccessory {
    case none
    case checkmark
    case disclosure(String)
    case value(String, Bool)
}

@MainActor
struct StudioMenuItem {
    let id: String
    let title: String
    let subtitle: String?
    let symbol: String?
    let accessory: StudioMenuAccessory
    let enabled: Bool
    let accessibilityValue: String?
    let accessibilityHint: String?
    let dismissAfter: Bool
    let action: (@MainActor () -> Void)?

    init(id: String, title: String, subtitle: String? = nil, symbol: String? = nil,
         accessory: StudioMenuAccessory = .none, enabled: Bool = true,
         accessibilityValue: String? = nil, accessibilityHint: String? = nil,
         dismissAfter: Bool = false, action: (@MainActor () -> Void)? = nil) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.symbol = symbol
        self.accessory = accessory
        self.enabled = enabled
        self.accessibilityValue = accessibilityValue
        self.accessibilityHint = accessibilityHint
        self.dismissAfter = dismissAfter
        self.action = action
    }

    var isOn: Bool {
        if case .value(_, true) = accessory { true } else { false }
    }
}

@MainActor
struct StudioMenuSection {
    let header: String?
    let footer: String?
    let items: [StudioMenuItem]
    init(header: String? = nil, footer: String? = nil, items: [StudioMenuItem]) {
        self.header = header
        self.footer = footer
        self.items = items
    }
}

@MainActor
protocol StudioMenuRefreshable: AnyObject {
    func refreshContent()
}

@MainActor
final class StudioMenuHostController: UINavigationController, UISheetPresentationControllerDelegate {
    var onDismiss: (@MainActor () -> Void)?
    private var notifiedDismiss = false

    func configureSheet(folded: Bool) {
        overrideUserInterfaceStyle = .dark
        modalPresentationStyle = .pageSheet
        navigationBar.prefersLargeTitles = false
        let appearance = UINavigationBarAppearance()
        appearance.configureWithOpaqueBackground()
        appearance.backgroundColor = UIColor(red: 0.045, green: 0.068, blue: 0.10, alpha: 1)
        appearance.titleTextAttributes = [.foregroundColor: UIColor.white]
        navigationBar.standardAppearance = appearance
        navigationBar.scrollEdgeAppearance = appearance
        navigationBar.tintColor = UIColor(red: 0.45, green: 0.95, blue: 0.84, alpha: 1)
        if let sheet = sheetPresentationController {
            let share: CGFloat = folded ? 0.48 : 0.56
            let compactId = UISheetPresentationController.Detent.Identifier("studioCompact")
            let compact = UISheetPresentationController.Detent.custom(identifier: compactId) { context in
                let maxH = context.maximumDetentValue
                return min(maxH, max(min(400, maxH * 0.85), maxH * share))
            }
            sheet.detents = [compact, .large()]
            sheet.selectedDetentIdentifier = compactId
            sheet.prefersGrabberVisible = true
            sheet.prefersScrollingExpandsWhenScrolledToEdge = true
            sheet.prefersEdgeAttachedInCompactHeight = true
            sheet.widthFollowsPreferredContentSizeWhenEdgeAttached = true
            sheet.preferredCornerRadius = 22
            sheet.delegate = self
        }
    }

    func notifyDismissOnce() {
        guard !notifiedDismiss else { return }
        notifiedDismiss = true
        onDismiss?()
    }

    func dismissMenu(then after: (@MainActor () -> Void)? = nil) {
        dismiss(animated: !UIAccessibility.isReduceMotionEnabled) { [weak self] in
            self?.notifyDismissOnce()
            after?()
        }
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        notifyDismissOnce()
    }

    func refreshVisible() {
        for controller in viewControllers {
            (controller as? StudioMenuRefreshable)?.refreshContent()
        }
    }
}

@MainActor
final class StudioMenuPageController: UIViewController, UITableViewDataSource, UITableViewDelegate, StudioMenuRefreshable {
    private let tableView = UITableView(frame: .zero, style: .insetGrouped)
    private let tabContainer = UIView()
    private let tabControl = UISegmentedControl(items: StudioMenuTab.allCases.map(\.title))
    private var sections = [StudioMenuSection]()
    private let showsTabs: Bool
    private var activeTab: StudioMenuTab
    private let titleProvider: @MainActor (StudioMenuTab) -> String
    private let sectionProvider: @MainActor (StudioMenuTab) -> [StudioMenuSection]

    init(initialTab: StudioMenuTab,
         titleProvider: @escaping @MainActor (StudioMenuTab) -> String,
         sectionProvider: @escaping @MainActor (StudioMenuTab) -> [StudioMenuSection]) {
        self.showsTabs = true
        self.activeTab = initialTab
        self.titleProvider = titleProvider
        self.sectionProvider = sectionProvider
        super.init(nibName: nil, bundle: nil)
    }

    init(title: String,
         sectionProvider: @escaping @MainActor () -> [StudioMenuSection]) {
        self.showsTabs = false
        self.activeTab = .view
        self.titleProvider = { _ in title }
        self.sectionProvider = { _ in sectionProvider() }
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.backgroundColor = UIColor(red: 0.045, green: 0.068, blue: 0.10, alpha: 1)
        navigationItem.backButtonDisplayMode = .default
        let done = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
            (self?.navigationController as? StudioMenuHostController)?.dismissMenu()
        })
        done.accessibilityIdentifier = "MenuDone"
        navigationItem.rightBarButtonItem = done
        tableView.translatesAutoresizingMaskIntoConstraints = false
        tableView.backgroundColor = .clear
        tableView.separatorColor = UIColor(white: 1, alpha: 0.12)
        tableView.rowHeight = UITableView.automaticDimension
        tableView.estimatedRowHeight = 52
        tableView.sectionHeaderTopPadding = 10
        tableView.dataSource = self
        tableView.delegate = self
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        view.addSubview(tableView)
        var constraints = [
            tableView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            tableView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            tableView.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        ]
        if showsTabs {
            tabContainer.translatesAutoresizingMaskIntoConstraints = false
            tabContainer.backgroundColor = UIColor(red: 0.045, green: 0.068, blue: 0.10, alpha: 1)
            tabControl.translatesAutoresizingMaskIntoConstraints = false
            tabControl.selectedSegmentIndex = activeTab.rawValue
            tabControl.selectedSegmentTintColor = UIColor(red: 0.14, green: 0.42, blue: 0.44, alpha: 1)
            tabControl.backgroundColor = UIColor(white: 0.15, alpha: 1)
            tabControl.setTitleTextAttributes([.foregroundColor: UIColor.white, .font: UIFont.systemFont(ofSize: 13, weight: .semibold)], for: .selected)
            tabControl.setTitleTextAttributes([.foregroundColor: UIColor(white: 0.84, alpha: 1), .font: UIFont.systemFont(ofSize: 13, weight: .medium)], for: .normal)
            tabControl.accessibilityIdentifier = "MenuTabs"
            tabControl.addAction(UIAction { [weak self] _ in
                guard let self, let next = StudioMenuTab(rawValue: tabControl.selectedSegmentIndex) else { return }
                activeTab = next
                refreshContent()
                tableView.setContentOffset(.zero, animated: false)
            }, for: .valueChanged)
            tabContainer.addSubview(tabControl)
            view.addSubview(tabContainer)
            constraints += [
                tabContainer.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
                tabContainer.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
                tabContainer.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
                tabControl.topAnchor.constraint(equalTo: tabContainer.topAnchor, constant: 6),
                tabControl.bottomAnchor.constraint(equalTo: tabContainer.bottomAnchor, constant: -6),
                tabControl.leadingAnchor.constraint(equalTo: tabContainer.leadingAnchor, constant: 16),
                tabControl.trailingAnchor.constraint(equalTo: tabContainer.trailingAnchor, constant: -16),
                tabControl.heightAnchor.constraint(greaterThanOrEqualToConstant: 36),
                tableView.topAnchor.constraint(equalTo: tabContainer.bottomAnchor)
            ]
        } else {
            constraints.append(tableView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor))
        }
        NSLayoutConstraint.activate(constraints)
        refreshContent()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        refreshContent()
    }

    func refreshContent() {
        title = titleProvider(activeTab)
        if showsTabs && tabControl.selectedSegmentIndex != activeTab.rawValue {
            tabControl.selectedSegmentIndex = activeTab.rawValue
        }
        sections = sectionProvider(activeTab)
        tableView.reloadData()
    }

    func numberOfSections(in tableView: UITableView) -> Int { sections.count }
    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { sections[section].items.count }
    func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? { sections[section].header }
    func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? { sections[section].footer }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        let item = sections[indexPath.section].items[indexPath.row]
        let accent = UIColor(red: 0.45, green: 0.95, blue: 0.84, alpha: 1)
        let usesValueCell: Bool
        let trailingValue: String?
        let isSelected: Bool
        switch item.accessory {
        case .none:
            usesValueCell = false
            trailingValue = nil
            isSelected = false
            cell.accessoryType = .none
        case .checkmark:
            usesValueCell = false
            trailingValue = nil
            isSelected = true
            cell.accessoryType = .checkmark
        case .disclosure(let value):
            usesValueCell = item.subtitle == nil
            trailingValue = value.isEmpty ? nil : value
            isSelected = false
            cell.accessoryType = .disclosureIndicator
        case .value(let value, let on):
            usesValueCell = item.subtitle == nil
            trailingValue = value
            isSelected = on
            cell.accessoryType = on ? .checkmark : .none
        }
        var content = usesValueCell ? UIListContentConfiguration.valueCell() : UIListContentConfiguration.subtitleCell()
        content.text = item.title
        content.textProperties.color = item.enabled ? .white : UIColor(white: 0.56, alpha: 1)
        content.textProperties.font = .preferredFont(forTextStyle: .body)
        content.textProperties.adjustsFontForContentSizeCategory = true
        content.textProperties.numberOfLines = 0
        if usesValueCell {
            content.secondaryText = trailingValue
            content.secondaryTextProperties.color = isSelected ? accent : UIColor(white: 0.72, alpha: 1)
        } else {
            if let trailingValue, let subtitle = item.subtitle {
                content.secondaryText = "\(trailingValue) · \(subtitle)"
            } else {
                content.secondaryText = trailingValue ?? item.subtitle
            }
            content.secondaryTextProperties.color = UIColor(white: 0.72, alpha: 1)
        }
        content.secondaryTextProperties.font = .preferredFont(forTextStyle: .footnote)
        content.secondaryTextProperties.adjustsFontForContentSizeCategory = true
        content.secondaryTextProperties.numberOfLines = 0
        if let symbol = item.symbol {
            content.image = UIImage(systemName: symbol)
            content.imageProperties.tintColor = item.enabled ? (isSelected ? accent : UIColor(white: 0.88, alpha: 1)) : UIColor(white: 0.5, alpha: 1)
        }
        content.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 16)
        cell.contentConfiguration = content
        var background = cell.defaultBackgroundConfiguration()
        background.backgroundColor = UIColor(white: 0.13, alpha: 1)
        cell.backgroundConfiguration = background
        cell.tintColor = accent
        cell.selectionStyle = item.enabled && item.action != nil ? .default : .none
        cell.accessibilityIdentifier = item.id
        cell.accessibilityLabel = item.title
        cell.accessibilityValue = item.accessibilityValue ?? trailingValue ?? (isSelected ? "Selected" : nil)
        cell.accessibilityHint = item.accessibilityHint ?? item.subtitle
        var traits: UIAccessibilityTraits = item.action != nil ? .button : .staticText
        if !item.enabled { traits.insert(.notEnabled) }
        if isSelected { traits.insert(.selected) }
        cell.accessibilityTraits = traits
        return cell
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: !UIAccessibility.isReduceMotionEnabled)
        let item = sections[indexPath.section].items[indexPath.row]
        guard item.enabled, let action = item.action else { return }
        if item.dismissAfter, let host = navigationController as? StudioMenuHostController {
            host.dismissMenu { action() }
        } else {
            action()
            (navigationController as? StudioMenuHostController)?.refreshVisible()
        }
    }
}

@MainActor
final class StudioHourPickerController: UIViewController, StudioMenuRefreshable {
    private weak var owner: DemoController?
    private let scrollView = UIScrollView()
    private let stack = UIStackView()
    private let statusLabel = UILabel()
    private let quickRow = UIStackView()
    private let periodControl = UISegmentedControl(items: HourPeriod.allCases.map(\.title))
    private let gridRows = [UIStackView(), UIStackView()]
    private let stepRow = UIStackView()
    private let prevButton = UIButton(type: .system)
    private let nextButton = UIButton(type: .system)
    private var quickButtons = [(hour: Int, name: String, button: UIButton)]()
    private var gridButtons = [UIButton]()
    private var activePeriod: HourPeriod = .morning

    init(owner: DemoController) {
        self.owner = owner
        if let hour = owner.selectedHour {
            self.activePeriod = HourPeriod.period(for: hour)
        }
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        overrideUserInterfaceStyle = .dark
        view.backgroundColor = UIColor(red: 0.045, green: 0.068, blue: 0.10, alpha: 1)
        title = "Light by Hour"
        let done = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
            (self?.navigationController as? StudioMenuHostController)?.dismissMenu()
        })
        done.accessibilityIdentifier = "MenuDone"
        navigationItem.rightBarButtonItem = done
        scrollView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scrollView)
        stack.axis = .vertical
        stack.spacing = 14
        stack.translatesAutoresizingMaskIntoConstraints = false
        scrollView.addSubview(stack)
        statusLabel.font = .preferredFont(forTextStyle: .headline)
        statusLabel.adjustsFontForContentSizeCategory = true
        statusLabel.textColor = UIColor(red: 1, green: 0.87, blue: 0.63, alpha: 1)
        statusLabel.textAlignment = .center
        statusLabel.numberOfLines = 0
        statusLabel.accessibilityIdentifier = "HourCurrent"
        stack.addArrangedSubview(statusLabel)
        quickRow.axis = .horizontal
        quickRow.distribution = .fillEqually
        quickRow.spacing = 8
        for (hour, name) in [(6, "Dawn"), (12, "Noon"), (18, "Dusk"), (0, "Midnight")] {
            let button = UIButton(type: .system)
            button.accessibilityIdentifier = "HourQuick.\(hour)"
            button.addAction(UIAction { [weak self] _ in
                guard let self else { return }
                activePeriod = HourPeriod.period(for: hour)
                owner?.chooseHour(hour)
                refreshContent()
            }, for: .touchUpInside)
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
            quickButtons.append((hour, name, button))
            quickRow.addArrangedSubview(button)
        }
        stack.addArrangedSubview(quickRow)
        periodControl.selectedSegmentIndex = activePeriod.rawValue
        periodControl.selectedSegmentTintColor = UIColor(red: 0.14, green: 0.42, blue: 0.44, alpha: 1)
        periodControl.backgroundColor = UIColor(white: 0.15, alpha: 1)
        periodControl.setTitleTextAttributes([.foregroundColor: UIColor.white, .font: UIFont.systemFont(ofSize: 13, weight: .semibold)], for: .selected)
        periodControl.setTitleTextAttributes([.foregroundColor: UIColor(white: 0.84, alpha: 1), .font: UIFont.systemFont(ofSize: 13, weight: .medium)], for: .normal)
        periodControl.accessibilityIdentifier = "HourPeriods"
        periodControl.heightAnchor.constraint(greaterThanOrEqualToConstant: 40).isActive = true
        periodControl.addAction(UIAction { [weak self] _ in
            guard let self, let period = HourPeriod(rawValue: periodControl.selectedSegmentIndex) else { return }
            activePeriod = period
            refreshContent()
        }, for: .valueChanged)
        stack.addArrangedSubview(periodControl)
        for rowIndex in 0..<2 {
            let row = gridRows[rowIndex]
            row.axis = .horizontal
            row.distribution = .fillEqually
            row.spacing = 8
            for slot in 0..<3 {
                let button = UIButton(type: .system)
                let position = rowIndex * 3 + slot
                button.addAction(UIAction { [weak self] _ in
                    guard let self else { return }
                    let hour = activePeriod.hours.lowerBound + position
                    owner?.chooseHour(hour)
                    refreshContent()
                }, for: .touchUpInside)
                button.heightAnchor.constraint(greaterThanOrEqualToConstant: 50).isActive = true
                gridButtons.append(button)
                row.addArrangedSubview(button)
            }
            stack.addArrangedSubview(row)
        }
        stepRow.axis = .horizontal
        stepRow.distribution = .fillEqually
        stepRow.spacing = 10
        styleStepButton(prevButton, title: "Earlier hour", symbol: "chevron.left", id: "HourSheetPrev")
        styleStepButton(nextButton, title: "Later hour", symbol: "chevron.right", id: "HourSheetNext")
        prevButton.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            owner?.stepHour(-1)
            if let hour = owner?.selectedHour { activePeriod = HourPeriod.period(for: hour) }
            refreshContent()
        }, for: .touchUpInside)
        nextButton.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            owner?.stepHour(1)
            if let hour = owner?.selectedHour { activePeriod = HourPeriod.period(for: hour) }
            refreshContent()
        }, for: .touchUpInside)
        stepRow.addArrangedSubview(prevButton)
        stepRow.addArrangedSubview(nextButton)
        stack.addArrangedSubview(stepRow)
        NSLayoutConstraint.activate([
            scrollView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scrollView.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            scrollView.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor),
            stack.topAnchor.constraint(equalTo: scrollView.contentLayoutGuide.topAnchor, constant: 16),
            stack.leadingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: scrollView.contentLayoutGuide.trailingAnchor, constant: -16),
            stack.bottomAnchor.constraint(equalTo: scrollView.contentLayoutGuide.bottomAnchor, constant: -16),
            stack.widthAnchor.constraint(equalTo: scrollView.frameLayoutGuide.widthAnchor, constant: -32)
        ])
        refreshContent()
    }

    private func styleStepButton(_ button: UIButton, title: String, symbol: String, id: String) {
        var config = UIButton.Configuration.filled()
        config.title = title
        config.image = UIImage(systemName: symbol)
        config.imagePadding = 6
        config.cornerStyle = .large
        config.baseBackgroundColor = UIColor(white: 0.16, alpha: 1)
        config.baseForegroundColor = .white
        button.configuration = config
        button.accessibilityIdentifier = id
        button.heightAnchor.constraint(greaterThanOrEqualToConstant: 46).isActive = true
    }

    func refreshContent() {
        let current = owner?.selectedHour
        let available = Set(owner?.hourChoices.map(\.col) ?? [])
        if let current {
            statusLabel.text = "Current: \(HourPeriod.format(current)) · \(HourPeriod.period(for: current).title)"
        } else {
            statusLabel.text = "Choose an hour"
        }
        if periodControl.selectedSegmentIndex != activePeriod.rawValue {
            periodControl.selectedSegmentIndex = activePeriod.rawValue
        }
        let warm = UIColor(red: 1, green: 0.87, blue: 0.63, alpha: 1)
        let accent = UIColor(red: 0.45, green: 0.95, blue: 0.84, alpha: 1)
        for entry in quickButtons {
            let selected = current == entry.hour
            let enabled = available.contains(entry.hour)
            var config = UIButton.Configuration.filled()
            config.title = entry.name
            config.cornerStyle = .medium
            config.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 4, bottom: 6, trailing: 4)
            config.baseBackgroundColor = selected ? warm : UIColor(white: 0.16, alpha: 1)
            config.baseForegroundColor = selected ? .black : warm
            config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
                var updated = incoming
                updated.font = .systemFont(ofSize: 13, weight: .semibold)
                return updated
            }
            entry.button.configuration = config
            entry.button.isEnabled = enabled
            entry.button.accessibilityLabel = "\(entry.name), \(HourPeriod.format(entry.hour))"
            entry.button.accessibilityValue = selected ? "Selected" : nil
            entry.button.accessibilityTraits = selected ? [.button, .selected] : .button
        }
        let hours = Array(activePeriod.hours)
        for (offset, button) in gridButtons.enumerated() {
            let hour = hours[offset]
            let selected = current == hour
            let enabled = available.contains(hour)
            var config = UIButton.Configuration.filled()
            config.title = HourPeriod.format(hour)
            if selected {
                config.image = UIImage(systemName: "checkmark")
                config.imagePlacement = .trailing
                config.imagePadding = 5
            }
            config.cornerStyle = .large
            config.baseBackgroundColor = selected ? accent : UIColor(white: 0.15, alpha: 1)
            config.baseForegroundColor = selected ? .black : .white
            config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
                var updated = incoming
                updated.font = .systemFont(ofSize: 15, weight: .semibold)
                return updated
            }
            button.configuration = config
            button.isEnabled = enabled
            button.accessibilityIdentifier = "Hour.\(hour)"
            button.accessibilityLabel = HourPeriod.format(hour)
            button.accessibilityValue = selected ? "Selected" : nil
            button.accessibilityTraits = selected ? [.button, .selected] : .button
        }
        prevButton.isEnabled = !available.isEmpty
        nextButton.isEnabled = !available.isEmpty
    }
}

@MainActor
final class LandscapeToolbar: UIView {
    static let font = UIFont.systemFont(ofSize: 11, weight: .semibold)
    private let gap: CGFloat = 3
    private let rowHeight: CGFloat = 54
    private var minimum = [UIButton: CGFloat]()

    func reserve(_ button: UIButton, titles: [String]) {
        let width = titles.map { ($0 as NSString).size(withAttributes: [.font: Self.font]).width }.max() ?? 0
        let target = max(44, ceil(width) + 10)
        if minimum[button] != target {
            minimum[button] = target
            superview?.setNeedsLayout()
        }
    }

    func place(left: CGFloat, bottom: CGFloat, width: CGFloat) {
        let buttons = subviews.compactMap { $0 as? UIButton }
        let widths = buttons.map { minimum[$0] ?? 44 }
        let count = buttons.count
        var rows = [ArraySlice<UIButton>]()
        var best = [(lines: Int, slack: CGFloat, start: Int)](repeating: (0, 0, 0), count: count + 1)
        for index in buttons.indices {
            let end = index + 1
            var used: CGFloat = 0
            for start in (0...index).reversed() {
                used += widths[start] + (start == index ? 0 : gap)
                if start != index && used > width { break }
                let lines = best[start].lines + 1
                let slack = best[start].slack + (width - used) * (width - used)
                let previous = best[end]
                if start == index || lines < previous.lines || (lines == previous.lines && slack < previous.slack) {
                    best[end] = (lines, slack, start)
                }
            }
        }
        var end = count
        while end > 0 {
            let start = best[end].start
            rows.append(buttons[start..<end])
            end = start
        }
        let height = max(0, CGFloat(rows.count) * (rowHeight + gap) - gap)
        frame = CGRect(x: left, y: bottom - height, width: width, height: height)
        let span = width.rounded(.down)
        for (index, row) in rows.reversed().enumerated() {
            let available = span - gap * CGFloat(row.count - 1)
            var remaining = available
            var share = available / CGFloat(row.count)
            for (offset, required) in row.map({ minimum[$0] ?? 44 }).sorted(by: >).enumerated() {
                share = remaining / CGFloat(row.count - offset)
                if required <= share { break }
                remaining -= required
            }
            var x: CGFloat = 0
            for (offset, button) in row.enumerated() {
                let right = offset == row.count - 1 ? span : x + max(share, minimum[button] ?? 44)
                button.frame = CGRect(x: x.rounded(), y: CGFloat(index) * (rowHeight + gap),
                                      width: right.rounded() - x.rounded(), height: rowHeight)
                x = right + gap
            }
        }
    }

    var textFit: [Bool] {
        subviews.map { item in
            guard let b = item as? UIButton, let label = b.titleLabel, let name = b.configuration?.title, !name.isEmpty else { return false }
            return !label.isHidden && label.frame.width > 0 && label.frame.height > 0 && label.intrinsicContentSize.width <= label.bounds.width + 1 && label.frame.maxY <= b.bounds.maxY + 1
        }
    }
}

@MainActor
final class DemoController: UIViewController {
    weak var activeMenu: StudioMenuHostController?
    private let wakeSurface = UIView()
    private var idleTimer: Task<Void,Never>?
    private var touchingControls = false
    private var controlsFaded = false
    private var menuPresented = false { didSet { scheduleControls() } }
    private var renderingError = false { didSet { scheduleControls() } }
    private var checking: Bool { config["LANDSCAPE_TRACK"] == "1" }
    private var endurance: Bool { config["LANDSCAPE_ENDURANCE"] == "1" }
    private var tourFinished = false { didSet { scheduleControls() } }
    private var instructsTheViewer: Bool { tourFinished || (!suite.isEmpty && checking && !endurance) }
    private var allowsQuiet: Bool {
        active && !aligning && !soundOpen && !fitting && !testingDepth && !menuPresented && !touchingControls && !renderingError && !instructsTheViewer &&
        !UIAccessibility.isVoiceOverRunning && !UIAccessibility.isSwitchControlRunning
    }
    private func installImmersion() {
        guard studio, !measuring else { return }
        wakeSurface.frame = view.bounds
        wakeSurface.autoresizingMask = [.flexibleWidth,.flexibleHeight]
        wakeSurface.isMultipleTouchEnabled = true
        wakeSurface.isHidden = true
        view.addSubview(wakeSurface)
        let watch = StudioActivity(target:nil,action:nil)
        watch.cancelsTouchesInView = false
        watch.delaysTouchesBegan = false
        watch.delaysTouchesEnded = false
        watch.onContact = { [weak self] pressed in self?.contactChanged(pressed) }
        view.addGestureRecognizer(watch)
        for event in [UIAccessibility.voiceOverStatusDidChangeNotification, UIAccessibility.switchControlStatusDidChangeNotification] {
            NotificationCenter.default.addObserver(self, selector:#selector(scheduleControls), name:event, object:nil)
        }
        scheduleControls()
    }
    private func contactChanged(_ pressed: Bool) {
        touchingControls = pressed
        scheduleControls()
    }
    private func fadeControls(_ hide: Bool) {
        if hide { wakeSurface.isHidden = false }
        else if !touchingControls { wakeSurface.isHidden = true }
        guard controlsFaded != hide else { return }
        controlsFaded = hide
        let alpha: CGFloat = hide ? 0 : 1
        let nodes: [UIView] = [titleView,stats,sceneButton,clockBar,bar,actionMeter,depthBar,soundKit].compactMap { $0 }
        let duration = UIAccessibility.isReduceMotionEnabled ? 0.0 : (hide ? 0.28 : 0.13)
        UIView.animate(withDuration:duration, delay:0, options:[.beginFromCurrentState,.allowUserInteraction]) {
            for item in nodes { item.alpha = alpha }
        }
    }
    private func restControls() {
        if allowsQuiet && wakeSurface.superview != nil { fadeControls(true) }
    }
    @objc private func scheduleControls() {
        guard wakeSurface.superview != nil else { return }
        idleTimer?.cancel()
        idleTimer = nil
        fadeControls(false)
        guard allowsQuiet else { return }
        idleTimer = Task { [weak self] in
            do { try await Task.sleep(for:.milliseconds(4500)) } catch { return }
            self?.restControls()
        }
    }
    var touchingDepth = false
    var pendingDepthPick: Int?
    func touchDepth(_ down: Bool) {
        guard down != touchingDepth else { return }
        touchingDepth = down
        if testingDepth { control() }
    }
    var parallaxGuard = ParallaxGuard()
    var sightBias: Float?
    var fitting = false { didSet { if oldValue != fitting { scheduleControls() } } }
    var priorEye = 3
    var lineFit = SightFit()
    let sightSheet = UIView()
    let sightLine = UIView()
    let sightText = UILabel()
    let sightNote = UILabel()
    let alignedButton = UIButton(type:.system)
    let skipButton = UIButton(type:.system)
    var supportsSight: Bool { stage == "duo" && measuredMount && surface.bounds.width < surface.bounds.height }
    func setupSight() {
        sightSheet.isHidden = true
        sightSheet.accessibilityViewIsModal = true
        sightSheet.backgroundColor = UIColor(red:0.015,green:0.028,blue:0.046,alpha:1)
        sightLine.backgroundColor = .white
        sightSheet.addSubview(sightLine)
        for label in [sightText,sightNote] {
            label.textAlignment = .center
            label.textColor = .white
            label.numberOfLines = 0
            label.font = .systemFont(ofSize:17,weight:.medium)
            label.adjustsFontSizeToFitWidth = true
            label.minimumScaleFactor = 0.76
            sightSheet.addSubview(label)
        }
        sightNote.textColor = .systemMint
        for button in [skipButton,alignedButton] {
            button.titleLabel?.font = .systemFont(ofSize:17,weight:.semibold)
            button.layer.cornerRadius = 14
            button.setTitleColor(.white,for:.normal)
            button.backgroundColor = UIColor(white:0.19,alpha:1)
            sightSheet.addSubview(button)
        }
        alignedButton.setTitle("Straight",for:.normal)
        alignedButton.accessibilityLabel = "Straight"
        alignedButton.accessibilityHint = "Record aligned viewpoint for the current line"
        alignedButton.backgroundColor = UIColor(red:0,green:0.35,blue:0.37,alpha:1)
        skipButton.setTitle("Cancel",for:.normal)
        skipButton.accessibilityLabel = "Cancel viewpoint fit"
        skipButton.addAction(UIAction { [weak self] _ in self?.endSight(nil) },for:.touchUpInside)
        alignedButton.addAction(UIAction { [weak self] _ in self?.sampleSight() },for:.touchUpInside)
        view.addSubview(sightSheet)
    }
    func layoutSight() {
        guard fitting else { return }
        let box = view.bounds
        sightSheet.frame = box
        let horizontal = max(16, max(view.safeAreaInsets.left, view.safeAreaInsets.right))
        let w = min(490, max(240, box.width - 2 * horizontal))
        let l = box.midX-w/2
        let h = box.height - max(16, view.safeAreaInsets.bottom) - 60
        let y = max(12, view.safeAreaInsets.top + 8)
        sightText.frame = CGRect(x:l,y:y,width:w,height:min(122,box.height*0.19))
        sightNote.frame = CGRect(x:l,y:h-74,width:w,height:66)
        let lineStart = sightText.frame.maxY + 16
        let center = box.midX+CGFloat(lineFit.position)*box.width/110.93
        sightLine.frame = CGRect(x:center-1,y:lineStart,width:2,height:max(1,sightNote.frame.minY-lineStart-14))
        skipButton.frame = CGRect(x:l,y:h,width:w*0.38,height:53)
        alignedButton.frame = CGRect(x:l+w*0.38+10,y:h,width:w*0.62-10,height:53)
        sightText.text = lineFit.instruction
    }
    func chooseSight(_ choice: Int) {
        chosenEye = choice
        seatOrigin = nil
        lastAdjustment = 0
        if tracking {
            tracker.mount = cameraPlacement
            tracker.recenter(gestures:allowHands,registerHeight:true)
            surface.recenter()
            deliveredPoseValid = false
        }
        updateStudio()
    }
    func startSight() {
        guard !fitting, tracking, supportsSight else { return }
        if testingDepth { compareDepth(false) }
        priorEye = chosenEye
        fitting = true
        tracker.findingSight = true
        lineFit = SightFit()
        sightNote.text = "Keep the Duo still. Only move your head."
        chooseSight(3)
        layoutSight()
        sightSheet.isHidden = false
        view.bringSubviewToFront(sightSheet)
    }
    func sampleSight() {
        guard fitting, tracking, supportsSight else { endSight(nil); return }
        switch lineFit.accept(at:CACurrentMediaTime()) {
        case .advance: sightNote.text = "Now line up the next one"
        case .retry(let hint): sightNote.text = hint
        case .fit(let bias): endSight(bias)
        }
        layoutSight()
    }
    func endSight(_ value: Float?) {
        guard fitting else { return }
        tracker.findingSight = false
        tracker.halfSpan = 0
        fitting = false
        sightSheet.isHidden = true
        lineFit = SightFit()
        if let value { sightBias = value }
        chooseSight(value == nil ? priorEye : 4)
    }

    enum HeadTravel: Int, CaseIterable {
        case measured, balanced, steady, gentle, middle
        static let usual = HeadTravel.middle
        static let menuOrder: [HeadTravel] = [.gentle, .middle, .balanced, .measured]
        var title: String {
            switch self {
            case .measured: "Head 100%"
            case .balanced: "Head 80%"
            case .steady: "Steady"
            case .gentle: "Gentle"
            case .middle: "Balanced"
            }
        }
        var subtitle: String {
            switch self {
            case .gentle: "Shows a quarter of your movement"
            case .middle: "Shows just over half of your movement"
            case .steady: "Reduced movement for a calmer frame"
            case .balanced: "Slightly damped follow"
            case .measured: "Full 1:1 head follow"
            }
        }
        func attenuation(even: Bool) -> SIMD3<Float> {
            switch self {
            case .measured, .gentle, .middle: .zero
            case .balanced: SIMD3(repeating: 0.20)
            case .steady: even ? SIMD3(repeating: 0.55) : SIMD3(0.40,0.55,0.55)
            }
        }
        var share: Double? {
            switch self {
            case .gentle: 0.256
            case .middle: 0.55
            case .measured, .balanced, .steady: nil
            }
        }
        var next: HeadTravel { Self.allCases[(rawValue + 1) % Self.allCases.count] }
    }
    static let sceneGroups: [(title: String, indices: [Int])] = [
        ("Coast & Cities", [0, 1, 2, 4]),
        ("Nature & Weather", [3, 5, 6, 7])
    ]
    static let qualityOptions: [(title: String, subtitle: String)] = [
        ("Automatic", "Balances detail and smooth movement"),
        ("Native", "Draws every pixel at full scale"),
        ("Spatial", "Single-frame upscaling"),
        ("Temporal", "Uses previous frames for detail"),
        ("Adaptive temporal", "Adapts temporal scaling to motion")
    ]
    var travelSetting = HeadTravel.usual
    var looks = LandscapeLooks.folded()
    var evenTravel = false
    var freshPose = false { didSet { surface.freshPose = freshPose } }
    var unpacedFrames = false { didSet { tracker.unpacedFrames = unpacedFrames } }
    var beforeComparison = HeadTravel.usual
    var seatOrigin: SIMD3<Float>?
    var seatBlend: SIMD3<Float> = .zero
    var lastAdjustment = 0.0
    func eyeForDisplay(_ point: SIMD3<Float>?, at now: Double = CACurrentMediaTime()) -> SIMD3<Float>? {
        guard let point else { return nil }
        if seatOrigin == nil { seatOrigin = point }
        let anchor = seatOrigin ?? point
        guard !aligning && stage == "duo" else {
            lastAdjustment = 0
            return point
        }
        let target = travelSetting.attenuation(even: evenTravel)
        let step = Float(min(0.05,max(0,now-lastAdjustment))) * 1.7
        if lastAdjustment == 0 {
            seatBlend = target
        } else {
            for axis in 0..<3 {
                seatBlend[axis] += max(-step,min(step,target[axis]-seatBlend[axis]))
            }
        }
        lastAdjustment = now
        return point + (anchor-point)*seatBlend
    }
    let depthBar = UIStackView()
    private var depthButtons = [UIButton]()
    private var depthRowsCompact: Bool?
    let depthMoves = ["Normal", "Flip", "Smooth", "Anchor", "Pulse"]
    let distances = [0.5,1.0,2.0,3.0,6.0,12.0,20.0]
    let frequencies = [0.5,0.6,1.0,1.5]
    var pulseStart = 0.0
    var pulseReturn: Task<Void,Never>?
    var draggingDepth = false
    var testingDepth = false { didSet { if oldValue != testingDepth { scheduleControls() } } }
    var stance = 0
    var stances: [String] {
        switch drawing {
        case "ring": ["Slope", "Steeper", "Gentler"]
        case "heat", "columns": ["Tilt", "Upright", "Set back"]
        default: []
        }
    }
    var poseControl: Bool { !inspect && !stances.isEmpty }
    var shapeChoice: Int {
        testingDepth && canCompare && !stances.isEmpty ? [0,2,3][stance] : 0
    }
    var motion = 0
    var travel = 0
    var tempo = 0
    var canCompare: Bool { studio && !aligning && stage == "duo" && !UIAccessibility.isReduceMotionEnabled }
    func styleDepth() {
        let speed = String(format: "%g Hz", frequencies[tempo])
        let distance = String(format: "±%g mm", distances[travel])
        let names = depthMoves + [distance,speed,travelSetting.title,stances.isEmpty ? "Tilt" : stances[stance],"Done"]
        let hints = ["Keep your usual view", "Alternate two viewpoints", "Move continuously", "Hold the subject still as the view moves, or tap a reading to steady it", "Sweep once to either side and return to Normal", "Change the distance on either side", "Change cycles per second", "Change how far the view follows your head when the camera is on", "Cycle the usual shape and two different angles for this landscape", "Stop and return to the usual view"]
        for (index, button) in depthButtons.enumerated() {
            button.isHidden = index == 8 && !poseControl
            let selected = index == motion || (index == 8 && stance != 0)
            var style = UIButton.Configuration.filled()
            style.title = names[index]
            style.contentInsets = NSDirectionalEdgeInsets(top:2,leading:1,bottom:2,trailing:1)
            style.cornerStyle = .large
            let tint = UIColor(red:0.45,green:0.95,blue:0.84,alpha:1)
            style.baseBackgroundColor = selected ? tint : UIColor(red:0.045,green:0.077,blue:0.103,alpha:0.95)
            style.baseForegroundColor = selected ? .black : index >= depthMoves.count ? tint : .white
            style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { original in
                var updated = original
                updated.font = .systemFont(ofSize:13,weight:.semibold)
                return updated
            }
            button.configuration = style
            button.titleLabel?.numberOfLines = 1
            button.titleLabel?.adjustsFontSizeToFitWidth = true
            button.titleLabel?.minimumScaleFactor = 0.7
            button.accessibilityLabel = names[index]
            button.accessibilityHint = hints[index]
            button.accessibilityTraits = selected ? [.button,.selected] : .button
        }
    }
    func arrangeDepthBar(compact: Bool) {
        guard depthRowsCompact != compact else { return }
        depthRowsCompact = compact
        for subview in depthBar.arrangedSubviews {
            depthBar.removeArrangedSubview(subview)
            subview.removeFromSuperview()
        }
        for button in depthButtons {
            button.removeFromSuperview()
        }
        depthBar.axis = compact ? .vertical : .horizontal
        depthBar.distribution = .fillEqually
        depthBar.spacing = compact ? 4 : 3
        if compact {
            let split = 5
            for slice in [Array(depthButtons[0..<split]), Array(depthButtons[split..<depthButtons.count])] {
                let row = UIStackView(arrangedSubviews: slice)
                row.axis = .horizontal
                row.distribution = .fillEqually
                row.spacing = 4
                depthBar.addArrangedSubview(row)
            }
        } else {
            for button in depthButtons {
                depthBar.addArrangedSubview(button)
            }
        }
    }
    func chooseDepth(_ index: Int) {
        pulseReturn?.cancel()
        pulseReturn = nil
        if motion == 4 { motion = 0 }
        switch index {
        case 5: travel = (travel + 1) % distances.count
        case 6: tempo = (tempo + 1) % frequencies.count
        case 7:
            setTravel(travelSetting.next)
        case 8: if poseControl { stance = (stance + 1) % 3 }
        case 9: return compareDepth(false)
        default: motion = index
        }
        if index == 4 {
            pulseStart = CACurrentMediaTime() * 1000
            let duration = 1 / frequencies[tempo]
            pulseReturn = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(duration)) } catch { return }
                guard let self, motion == 4, testingDepth else { return }
                motion = 0
                pulseReturn = nil
                styleDepth()
                control()
            }
        }
        styleDepth()
        control()
    }
    func compareDepth(_ on: Bool) {
        pulseReturn?.cancel()
        pulseReturn = nil
        if on && !testingDepth {
            beforeComparison = travelSetting
            travel = 0
            tempo = 0
        }
        let restore = !on && testingDepth && travelSetting != beforeComparison
        if restore { travelSetting = beforeComparison }
        parallaxGuard = ParallaxGuard()
        pendingDepthPick = nil
        testingDepth = on && canCompare
        if restore { plan() }
        stance = 0
        motion = 0
        styleDepth()
        view.setNeedsLayout()
        control()
    }
    func makeDepthBar() {
        depthBar.isHidden = true
        depthButtons.removeAll()
        for index in 0..<(depthMoves.count + 5) {
            let button = UIButton(type:.system)
            button.accessibilityIdentifier = "Compare " + (depthMoves + ["Distance","Rate","Head travel","Model angle","Done"])[index]
            button.addAction(UIAction { [weak self] _ in
                guard let self, testingDepth && canCompare else { return }
                chooseDepth(index)
            }, for: .touchUpInside)
            depthButtons.append(button)
        }
        arrangeDepthBar(compact: false)
        styleDepth()
        view.addSubview(depthBar)
    }
    func setTravel(_ setting: HeadTravel) {
        guard travelSetting != setting else { return }
        travelSetting = setting
        plan()
        if testingDepth { styleDepth() }
        updateButtons()
    }
    func setGlassLook(_ key: String) {
        guard looks.glassLook != key else { return }
        looks.glassLook = key
        plan()
        updateButtons()
    }
    func toggleDepthLook(_ key: String) {
        if looks.depthLooksOn.remove(key) == nil { looks.depthLooksOn.insert(key) }
        plan()
        updateButtons()
    }
    func setDisplayMode(_ mode: String) {
        guard displayMode != mode else { return }
        displayMode = mode
        plan()
        updateButtons()
    }
    func setPolicy(_ nextPolicy: Int) {
        guard (0..<policies.count).contains(nextPolicy), policy != nextPolicy else { return }
        policy = nextPolicy
        plan()
        updateButtons()
    }
    func setReversed(_ value: Bool) {
        guard reversed != value else { return }
        reversed = value
        updateCameraProfile()
    }
    func selectViewingEye(_ choice: Int) {
        guard chosenEye != choice else { return }
        chooseSight(choice)
    }
    func selectScene(_ newIndex: Int) {
        guard (0..<sequence.count).contains(newIndex), newIndex != index else { return }
        select(newIndex)
    }
    func resetLegacyExperiments() {
        for experiment in legacyExperiments() where experiment.isOn { experiment.action?() }
    }
    func presentMenu(_ root: UIViewController) {
        guard presentedViewController == nil else { return }
        if tracking { tracker.configureHands(false) }
        resetHands()
        menuPresented = true
        let host = StudioMenuHostController(rootViewController: root)
        host.configureSheet(folded: stage == "duo")
        host.onDismiss = { [weak self] in self?.finishMenuDismissal() }
        activeMenu = host
        present(host, animated: !UIAccessibility.isReduceMotionEnabled)
    }
    func finishMenuDismissal() {
        activeMenu = nil
        menuPresented = false
        updateStudio()
        if tracking { tracker.configureHands(allowHands) }
    }
    func openMenu(tab: StudioMenuTab) {
        let page = StudioMenuPageController(
            initialTab: tab,
            titleProvider: { [weak self] current in self?.menuTitle(for: current) ?? current.title },
            sectionProvider: { [weak self] current in self?.menuSections(for: current) ?? [] }
        )
        presentMenu(page)
    }
    func openSubmenu(_ title: String, sections: @escaping @MainActor () -> [StudioMenuSection]) {
        let page = StudioMenuPageController(title: title, sectionProvider: sections)
        if let host = activeMenu {
            host.pushViewController(page, animated: !UIAccessibility.isReduceMotionEnabled)
        } else {
            presentMenu(page)
        }
    }
    func openHourPicker() {
        guard !hourChoices.isEmpty, drawing == "heat", !aligning else { return }
        let picker = StudioHourPickerController(owner: self)
        if let host = activeMenu {
            host.pushViewController(picker, animated: !UIAccessibility.isReduceMotionEnabled)
        } else {
            presentMenu(picker)
        }
    }
    @objc func openSceneMenu() {
        guard studio && !aligning && !measuring && suite.isEmpty else { return }
        openMenu(tab: .scenes)
    }
    func menuTitle(for tab: StudioMenuTab) -> String {
        switch tab {
        case .scenes: "Scenes"
        case .view: "View"
        case .tracking: "Tracking"
        case .sound: "Sound"
        }
    }
    func menuSections(for tab: StudioMenuTab) -> [StudioMenuSection] {
        switch tab {
        case .scenes: sceneMenuSections()
        case .view: viewMenuSections()
        case .tracking: trackingMenuSections()
        case .sound: soundMenuSections()
        }
    }
    func activeGlassTitle() -> String {
        (LandscapeLooks.everydayGlassLooks + LandscapeLooks.legacyGlassLooks).first(where: { $0.key == looks.glassLook })?.title ?? "Standard rim"
    }
    func activeShadingSummary() -> String {
        let count = LandscapeLooks.workingDepthLooks.filter { looks.depthLooksOn.contains($0.key) }.count
        return count == 0 ? "Default" : "\(count) on"
    }
    func activeAdvancedCount() -> Int {
        var count = 0
        if testingDepth { count += 1 }
        if evenTravel { count += 1 }
        if freshPose { count += 1 }
        if unpacedFrames { count += 1 }
        return count + legacyExperiments().count(where: \.isOn)
    }
    func viewSummary() -> String {
        let fold = displayMode == "auto" ? "Auto (\(stage == "duo" ? "Folded" : "Flat"))" : (displayMode == "duo" ? "Folded" : "Flat")
        return "\(travelSetting.title), \(activeGlassTitle()), \(fold)"
    }
    func trackingSummary() -> String {
        if !tracking { return "Camera off" }
        return handsOn ? "Camera and hands on" : "Camera on, hands off"
    }
    func soundSummary() -> String {
        if soundFailed { return "Tap to retry" }
        guard soundOn else { return "Off" }
        var active = [String]()
        if soundMusic { active.append("Music") }
        if soundWorld { active.append("World") }
        if soundTaps { active.append("Taps") }
        return active.isEmpty ? "On" : active.joined(separator: ", ")
    }
    func sceneMenuSections() -> [StudioMenuSection] {
        var quick = [
            StudioMenuItem(
                id: "Scene.Framing",
                title: inspect ? "Switch to Overview" : "Switch to Close-up",
                subtitle: "Current framing: \(inspect ? "Close-up" : "Overview")",
                symbol: "magnifyingglass",
                accessory: .value(inspect ? "Close-up" : "Overview", inspect),
                accessibilityValue: inspect ? "Close-up" : "Overview",
                action: { [weak self] in
                    guard let self else { return }
                    resetHands()
                    inspect.toggle()
                    updateButtons()
                    control()
                    audio(["focus": inspect, "cue": "tap"])
                }
            )
        ]
        if drawing == "heat", !hourChoices.isEmpty {
            let currentHourText = selectedHour.map(HourPeriod.format) ?? "Choose"
            quick.append(StudioMenuItem(
                id: "Scene.Hours",
                title: "Light by hour",
                symbol: "sun.max",
                accessory: .disclosure(currentHourText),
                accessibilityValue: currentHourText,
                accessibilityHint: "Opens hours grouped by time of day",
                action: { [weak self] in self?.openHourPicker() }
            ))
        }
        quick.append(StudioMenuItem(
            id: "Scene.Replay",
            title: "Replay \(titles[index])",
            subtitle: "Restart animation for the current landscape",
            symbol: "arrow.counterclockwise",
            dismissAfter: true,
            action: { [weak self] in self?.restartScene() }
        ))
        var result = [StudioMenuSection(header: "Current: \(titles[index])", items: quick)]
        for group in Self.sceneGroups {
            let items = group.indices.map { idx in
                let active = idx == index
                return StudioMenuItem(
                    id: "Scene.\(sequence[idx])",
                    title: titles[idx],
                    accessory: active ? .checkmark : .none,
                    accessibilityValue: active ? "Current landscape" : nil,
                    accessibilityHint: active ? "Already showing this landscape" : "Switch to \(titles[idx])",
                    dismissAfter: true,
                    action: { [weak self] in self?.selectScene(idx) }
                )
            }
            result.append(StudioMenuSection(header: group.title, items: items))
        }
        return result
    }
    func viewMenuSections() -> [StudioMenuSection] {
        let travelItems = HeadTravel.menuOrder.map { option in
            let selected = travelSetting == option
            return StudioMenuItem(
                id: "View.Travel.\(option.rawValue)",
                title: option.title,
                subtitle: option.subtitle,
                accessory: selected ? .checkmark : .none,
                accessibilityValue: selected ? "Selected" : nil,
                action: { [weak self] in self?.setTravel(option) }
            )
        }
        let glassItems = LandscapeLooks.everydayGlassLooks.map { option in
            let selected = looks.glassLook == option.key
            return StudioMenuItem(
                id: "View.Glass.\(option.key.isEmpty ? "default" : option.key)",
                title: option.title,
                subtitle: option.subtitle,
                accessory: selected ? .checkmark : .none,
                accessibilityValue: selected ? "Selected" : nil,
                action: { [weak self] in self?.setGlassLook(option.key) }
            )
        }
        let resolvedFold = stage == "duo" ? String(format: "Folded · %.0f°", effectiveAngle) : "Flat"
        let foldModes: [(key: String, title: String, subtitle: String)] = [
            ("auto", "Automatic", "Follows the hinge (now \(resolvedFold))"),
            ("duo", "Folded", "Always use two-pane folded view"),
            ("flat", "Flat", "Always use single flat view")
        ]
        let foldItems = foldModes.map { mode in
            let selected = displayMode == mode.key
            return StudioMenuItem(
                id: "View.Fold.\(mode.key)",
                title: mode.title,
                subtitle: mode.subtitle,
                accessory: selected ? .checkmark : .none,
                accessibilityValue: selected ? "Selected" : nil,
                action: { [weak self] in self?.setDisplayMode(mode.key) }
            )
        }
        let advancedCount = activeAdvancedCount()
        let moreItems = [
            StudioMenuItem(
                id: "View.Shading",
                title: "Shading & Depth",
                symbol: "shadow",
                accessory: .disclosure(activeShadingSummary()),
                accessibilityValue: activeShadingSummary(),
                accessibilityHint: "Pane shadows, contact shading and close-up base",
                action: { [weak self] in self?.openSubmenu("Shading & Depth") { [weak self] in self?.shadingMenuSections() ?? [] } }
            ),
            StudioMenuItem(
                id: "View.Quality",
                title: "Picture quality",
                symbol: "square.3.layers.3d",
                accessory: .disclosure(Self.qualityOptions[policy].title),
                accessibilityValue: Self.qualityOptions[policy].title,
                accessibilityHint: "Choose resolution and temporal upscaling mode",
                action: { [weak self] in self?.openSubmenu("Picture Quality") { [weak self] in self?.qualityMenuSections() ?? [] } }
            ),
            StudioMenuItem(
                id: "View.Advanced",
                title: "Advanced & Experiments",
                symbol: "wrench.and.screwdriver",
                accessory: .disclosure(advancedCount > 0 ? "\(advancedCount) on" : ""),
                accessibilityValue: advancedCount > 0 ? "\(advancedCount) active" : "Default",
                accessibilityHint: "Depth comparison, camera diagnostics and legacy experiments",
                action: { [weak self] in self?.openSubmenu("Advanced & Experiments") { [weak self] in self?.advancedMenuSections() ?? [] } }
            )
        ]
        return [
            StudioMenuSection(header: "Head Response", items: travelItems),
            StudioMenuSection(header: "Frame & Margin", items: glassItems),
            StudioMenuSection(header: "Display Fold", items: foldItems),
            StudioMenuSection(header: "More", items: moreItems)
        ]
    }
    func shadingMenuSections() -> [StudioMenuSection] {
        let items = LandscapeLooks.workingDepthLooks.map { option in
            let on = looks.depthLooksOn.contains(option.key)
            return StudioMenuItem(
                id: "Shading.\(option.key)",
                title: option.title,
                subtitle: option.subtitle,
                accessory: .value(on ? "On" : "Off", on),
                accessibilityValue: on ? "On" : "Off",
                action: { [weak self] in self?.toggleDepthLook(option.key) }
            )
        }
        return [StudioMenuSection(header: "Lighting & Grounding", footer: "Changes preview live without restarting the scene.", items: items)]
    }
    func qualityMenuSections() -> [StudioMenuSection] {
        let items = Self.qualityOptions.enumerated().map { idx, option in
            let selected = policy == idx
            return StudioMenuItem(
                id: "Quality.\(policies[idx])",
                title: option.title,
                subtitle: option.subtitle,
                accessory: selected ? .checkmark : .none,
                accessibilityValue: selected ? "Selected" : nil,
                action: { [weak self] in self?.setPolicy(idx) }
            )
        }
        return [StudioMenuSection(header: "Resolution Policy", items: items)]
    }
    func advancedMenuSections() -> [StudioMenuSection] {
        var tools = [StudioMenuItem]()
        if canCompare {
            tools.append(StudioMenuItem(
                id: "Advanced.CompareDepth",
                title: testingDepth ? "End depth comparison" : "Compare depth",
                subtitle: testingDepth ? "Return to your normal view" : "Test motion sweeps, reach and head travel",
                symbol: "waveform.path",
                accessory: .value(testingDepth ? "On" : "Off", testingDepth),
                accessibilityValue: testingDepth ? "On" : "Off",
                dismissAfter: true,
                action: { [weak self] in
                    guard let self else { return }
                    compareDepth(!testingDepth)
                }
            ))
        } else {
            let reason = UIAccessibility.isReduceMotionEnabled ? "Off while Reduce Motion is enabled" : "Fold the Duo or pick Folded display mode"
            tools.append(StudioMenuItem(
                id: "Advanced.CompareDepth",
                title: "Compare depth",
                subtitle: reason,
                symbol: "waveform.path",
                enabled: false,
                accessibilityValue: "Unavailable"
            ))
        }
        if studio {
            tools.append(StudioMenuItem(
                id: "Advanced.Calibrate",
                title: aligning ? "Return to scenes" : "Calibrate depth check",
                subtitle: "Keeps your scene, framing and settings",
                symbol: "scope",
                dismissAfter: true,
                action: { [weak self] in
                    guard let self else { return }
                    useStudio(!aligning)
                }
            ))
        }
        let diagnostics = [
            StudioMenuItem(
                id: "Diagnostics.EvenTravel",
                title: "Even head travel",
                subtitle: "Match damping across all three axes",
                accessory: .value(evenTravel ? "On" : "Off", evenTravel),
                accessibilityValue: evenTravel ? "On" : "Off",
                action: { [weak self] in
                    guard let self else { return }
                    evenTravel.toggle()
                    plan()
                    if testingDepth { styleDepth() }
                }
            ),
            StudioMenuItem(
                id: "Diagnostics.FreshPose",
                title: "Fresh face pose",
                subtitle: "Frame waits for the latest camera pose",
                accessory: .value(freshPose ? "On" : "Off", freshPose),
                accessibilityValue: freshPose ? "On" : "Off",
                action: { [weak self] in
                    guard let self else { return }
                    freshPose.toggle()
                }
            ),
            StudioMenuItem(
                id: "Diagnostics.UnpacedFrames",
                title: "Camera frames without view pacing",
                subtitle: tracking ? "Restarts camera tracking when changed" : "Skip ARKit view-layer frame pacing",
                accessory: .value(unpacedFrames ? "On" : "Off", unpacedFrames),
                accessibilityValue: unpacedFrames ? "On" : "Off",
                action: { [weak self] in
                    guard let self else { return }
                    unpacedFrames.toggle()
                    if tracking {
                        stopTracker()
                        toggleTracking()
                    }
                }
            )
        ]
        let legacyCount = legacyExperiments().count(where: \.isOn)
        let legacyEntry = [
            StudioMenuItem(
                id: "Advanced.LegacyExperiments",
                title: "Legacy experiments",
                symbol: "flask",
                accessory: .disclosure(legacyCount > 0 ? "\(legacyCount) on" : "Off"),
                accessibilityValue: legacyCount > 0 ? "\(legacyCount) active" : "Off",
                accessibilityHint: "Dots on glass, mid-glass and deep wall experiments",
                action: { [weak self] in self?.openSubmenu("Legacy Experiments") { [weak self] in self?.legacyExperimentsSections() ?? [] } }
            )
        ]
        return [
            StudioMenuSection(header: "Tools", items: tools),
            StudioMenuSection(header: "Camera & Pose Diagnostics", items: diagnostics),
            StudioMenuSection(header: "Compatibility", items: legacyEntry)
        ]
    }
    func legacyExperimentsSections() -> [StudioMenuSection] {
        let items = legacyExperiments()
        var sections = [StudioMenuSection(header: "Experimental Looks", footer: "Kept off the everyday menu for testing compatibility.", items: items)]
        if items.contains(where: \.isOn) {
            sections.append(StudioMenuSection(items: [
                StudioMenuItem(
                    id: "Legacy.Reset",
                    title: "Reset experimental looks",
                    symbol: "arrow.uturn.backward",
                    action: { [weak self] in self?.resetLegacyExperiments() }
                )
            ]))
        }
        return sections
    }
    func legacyExperiments() -> [StudioMenuItem] {
        var items = LandscapeLooks.legacyGlassLooks.map { option in
            let on = looks.glassLook == option.key
            return StudioMenuItem(
                id: "Legacy.\(option.key)",
                title: option.title,
                subtitle: option.subtitle,
                accessory: .value(on ? "On" : "Off", on),
                accessibilityValue: on ? "On" : "Off",
                action: { [weak self] in
                    guard let self else { return }
                    setGlassLook(looks.glassLook == option.key ? LandscapeLooks.foldedGlass : option.key)
                }
            )
        }
        items += LandscapeLooks.legacyDepthLooks.map { option in
            let on = looks.depthLooksOn.contains(option.key)
            return StudioMenuItem(
                id: "Legacy.\(option.key)",
                title: option.title,
                subtitle: option.subtitle,
                accessory: .value(on ? "On" : "Off", on),
                accessibilityValue: on ? "On" : "Off",
                action: { [weak self] in self?.toggleDepthLook(option.key) }
            )
        }
        let steady = travelSetting == .steady
        items.append(StudioMenuItem(
            id: "Legacy.steady",
            title: HeadTravel.steady.title,
            subtitle: HeadTravel.steady.subtitle,
            accessory: .value(steady ? "On" : "Off", steady),
            accessibilityValue: steady ? "On" : "Off",
            action: { [weak self] in
                guard let self else { return }
                setTravel(travelSetting == .steady ? .usual : .steady)
            }
        ))
        return items
    }
    func trackingMenuSections() -> [StudioMenuSection] {
        let cameraItem = StudioMenuItem(
            id: "Tracking.Camera",
            title: tracking ? "Stop camera" : "Start camera",
            subtitle: tracking ? "Face tracking is active" : "Use the front camera for 3D perspective",
            symbol: "viewfinder",
            accessory: .value(tracking ? "On" : "Off", tracking),
            accessibilityValue: tracking ? "On" : "Off",
            action: { [weak self] in self?.toggleTracking() }
        )
        let handsTitle = tracking ? (handsOn ? "Turn hands off" : "Turn hands on") : "Start camera with hands"
        let handsSubtitle = tracking ? (handsOn ? "Open palm, pinch, point and spread active" : "Camera stays on without hand gestures") : "Turns on face tracking and hand controls"
        let handsItem = StudioMenuItem(
            id: "Tracking.Hands",
            title: handsTitle,
            subtitle: handsSubtitle,
            symbol: "hand.raised",
            accessory: .value(tracking && handsOn ? "On" : "Off", tracking && handsOn),
            accessibilityValue: tracking && handsOn ? "On" : "Off",
            action: { [weak self] in
                guard let self else { return }
                if tracking {
                    handsOn.toggle()
                    updateButtons()
                } else {
                    handsOn = true
                    toggleTracking()
                }
            }
        )
        let spreadItem = StudioMenuItem(
            id: "Tracking.Spread",
            title: "Spread readings",
            subtitle: "Toggle expanded reading layout",
            symbol: "arrow.left.and.right",
            dismissAfter: true,
            action: { [weak self] in
                guard let self else { return }
                audio(["hand": ["channel": handChannel, "toggle": true]])
            }
        )
        var alignment = [
            StudioMenuItem(
                id: "Tracking.Eye",
                title: "Viewing eye",
                symbol: "eye",
                accessory: .disclosure(eyeLabels[chosenEye]),
                accessibilityValue: eyeLabels[chosenEye],
                action: { [weak self] in self?.openSubmenu("Viewing Eye") { [weak self] in self?.viewingEyeSections() ?? [] } }
            ),
            StudioMenuItem(
                id: "Tracking.Direction",
                title: "Tracking direction",
                symbol: "arrow.left.arrow.right",
                accessory: .disclosure(reversed ? "Reversed" : "Normal"),
                accessibilityValue: reversed ? "Reversed" : "Normal",
                action: { [weak self] in self?.openSubmenu("Tracking Direction") { [weak self] in self?.trackingDirectionSections() ?? [] } }
            )
        ]
        if supportsSight {
            alignment.append(StudioMenuItem(
                id: "Tracking.FitSight",
                title: sightBias == nil ? "Fit my viewpoint" : "Repeat viewpoint fit",
                subtitle: tracking ? "Align three lines through the fold" : "Start the camera first to fit your viewpoint",
                symbol: "scope",
                enabled: tracking,
                accessibilityValue: tracking ? (sightBias == nil ? "Not fitted" : "Fitted") : "Camera off",
                dismissAfter: true,
                action: { [weak self] in self?.startSight() }
            ))
        }
        if tracking {
            alignment.append(StudioMenuItem(
                id: "Tracking.Recenter",
                title: "Recenter viewpoint",
                subtitle: "Use your current head position as center",
                symbol: "dot.scope",
                dismissAfter: true,
                action: { [weak self] in self?.resetViewpoint() }
            ))
        }
        var tools = [
            StudioMenuItem(
                id: "Tracking.Guide",
                title: "Hand gesture guide",
                symbol: "book",
                accessory: .disclosure(""),
                action: { [weak self] in self?.openSubmenu("Hand Gestures") { [weak self] in self?.handGuideSections() ?? [] } }
            )
        ]
        if studio {
            tools.append(StudioMenuItem(
                id: "Tracking.Calibrate",
                title: aligning ? "Return to scenes" : "Calibrate depth check",
                subtitle: "Keeps your current scene and settings",
                symbol: "ruler",
                dismissAfter: true,
                action: { [weak self] in
                    guard let self else { return }
                    useStudio(!aligning)
                }
            ))
        }
        return [
            StudioMenuSection(header: "Camera & Hands", items: [cameraItem, handsItem, spreadItem]),
            StudioMenuSection(header: "Viewpoint", items: alignment),
            StudioMenuSection(header: "Guides & Calibration", items: tools)
        ]
    }
    func viewingEyeSections() -> [StudioMenuSection] {
        var order = [3]
        if sightBias != nil { order.append(4) }
        order += [0, 1, 2]
        let items = order.map { choice in
            let selected = chosenEye == choice
            let subtitle: String
            switch choice {
            case 3: subtitle = "Midpoint between both eyes (default)"
            case 4: subtitle = "Your personalized fold alignment"
            case 0: subtitle = "Follow whichever eye is open"
            case 1: subtitle = "Track from your right eye"
            default: subtitle = "Track from your left eye"
            }
            return StudioMenuItem(
                id: "Eye.\(viewpoints[choice])",
                title: eyeLabels[choice],
                subtitle: subtitle,
                accessory: selected ? .checkmark : .none,
                accessibilityValue: selected ? "Selected" : nil,
                action: { [weak self] in self?.selectViewingEye(choice) }
            )
        }
        var sections = [StudioMenuSection(header: "Eye Reference", items: items)]
        if supportsSight {
            sections.append(StudioMenuSection(header: "Calibration", items: [
                StudioMenuItem(
                    id: "Eye.Fit",
                    title: sightBias == nil ? "Fit my viewpoint" : "Repeat viewpoint fit",
                    subtitle: tracking ? "Keep both eyes open and align 3 lines" : "Start camera first to fit your viewpoint",
                    symbol: "scope",
                    enabled: tracking,
                    dismissAfter: true,
                    action: { [weak self] in self?.startSight() }
                )
            ]))
        }
        return sections
    }
    func trackingDirectionSections() -> [StudioMenuSection] {
        let items = [
            StudioMenuItem(
                id: "Direction.Normal",
                title: "Normal",
                subtitle: "View follows the direction you lean",
                accessory: !reversed ? .checkmark : .none,
                accessibilityValue: !reversed ? "Selected" : nil,
                action: { [weak self] in self?.setReversed(false) }
            ),
            StudioMenuItem(
                id: "Direction.Reversed",
                title: "Reversed",
                subtitle: "Invert left-right head tracking",
                accessory: reversed ? .checkmark : .none,
                accessibilityValue: reversed ? "Selected" : nil,
                action: { [weak self] in self?.setReversed(true) }
            )
        ]
        return [StudioMenuSection(header: "Side-to-Side Direction", footer: "Lean right in Calibrate: if the dot moves right, keep Normal.", items: items)]
    }
    func handGuideSections() -> [StudioMenuSection] {
        let rows = [
            ("Position", "Keep your wrist and fingers in view beside your face."),
            ("Switch scenes", "Swipe an open palm left for Next or right for Previous."),
            ("Lift & turn", "Pinch and move to lift or rotate the landscape."),
            ("Replay", "Hold a still pinch to replay the scene."),
            ("Tap & spread", "Point and bend to tap; move two open hands apart to spread readings.")
        ]
        let items = rows.enumerated().map { idx, row in
            StudioMenuItem(id: "Guide.\(idx)", title: row.0, subtitle: row.1)
        }
        return [StudioMenuSection(header: "Gestures", items: items)]
    }
    func soundMenuSections() -> [StudioMenuSection] {
        let master = StudioMenuItem(
            id: "Sound.Master",
            title: soundFailed ? "Retry sound" : (soundOn ? "Mute sound" : "Play sound"),
            subtitle: soundSummary(),
            symbol: soundOn ? "speaker.wave.2.fill" : "speaker.slash",
            accessory: .value(soundFailed ? "Retry" : (soundOn ? "On" : "Off"), soundOn),
            enabled: soundReady,
            accessibilityValue: soundSummary(),
            action: { [weak self] in self?.toggleMasterSound() }
        )
        let channels: [(id: String, key: String, title: String, subtitle: String, active: Bool)] = [
            ("Sound.Music", "music", "Music", "Original score for each landscape", soundMusic),
            ("Sound.World", "ambience", "World", "Spatial environmental soundscape", soundWorld),
            ("Sound.Taps", "sounds", "Taps", "Subtle interaction cues", soundTaps)
        ]
        let channelItems = channels.map { channel in
            StudioMenuItem(
                id: channel.id,
                title: channel.title,
                subtitle: channel.subtitle,
                accessory: .value(channel.active ? "On" : "Off", channel.active),
                enabled: soundReady,
                accessibilityValue: channel.active ? "On" : "Off",
                action: { [weak self] in self?.toggleSoundChannel(channel.key) }
            )
        }
        return [
            StudioMenuSection(header: "Master", items: [master]),
            StudioMenuSection(header: "Channels", footer: soundReady ? "Turning any channel on enables sound." : "Preparing audio engine.", items: channelItems)
        ]
    }
    func viewChoices() {
        openMenu(tab: .view)
    }
    var actionMeter = UILabel()
    var previousHandNotice = 0.0
    func showHand(_ text:String) {
        guard !aligning, !soundOpen, tracking, handsOn else { return }
        if actionMeter.text != text { actionMeter.text = text }
        actionMeter.isHidden = false
        let moment = CACurrentMediaTime()
        guard moment-previousHandNotice > 0.14 else { return }
        previousHandNotice = moment
        DispatchQueue.main.asyncAfter(deadline:.now()+0.82) { [weak self] in
            if self?.previousHandNotice == moment { self?.actionMeter.isHidden = true }
        }
    }
    var handChannel = 0
    var handTurn = 0.0
    var handLift = 0.0
    var handSpread = 0.0
    var handsOn = true
    var handNotice = ""
    var noticeUntil = 0.0
    var handLabel = ""
    let cursor = UIView()
    var actions = [String:UIButton]()
    var wideCost: WideCost?
    var studyArm = ""
    var allowHands: Bool { handsOn && !fitting && (!studio || (!aligning && !soundOpen && !menuPresented && presentedViewController == nil)) }
    func resetHands() {
        handChannel += 1
        handTurn = 0
        handLift = 0
        handSpread = 0
        cursor.isHidden = true
        handLabel = ""
        audio(["resetHands":handChannel])
        if active && version > 0 { control() }
    }
    func restartScene() {
        resetHands()
        send("restart")
        replay += 1
        syncMusic("replay")
        plan()
    }
    func indicate(_ name: String) {
        handNotice = name
        noticeUntil = CACurrentMediaTime() + 1
        showHand(name)
    }
    func applyHand(_ event: HandEvent, age: Double, capture: TimeInterval? = nil) {
        gestureCount += 1
        guard studio, active, tracking, allowHands, soundReady else {
            handDeliveries["inactive",default:0] += 1
            return
        }
        guard age.isFinite, age <= 190 else {
            handDeliveries["late",default:0] += 1
            return
        }
        var move: Message = ["channel":handChannel]
        if let capture { move["capturedAt"] = capture * 1000 }
        switch event {
        case .gesture(let action):
            handDeliveries[action.rawValue,default:0] += 1
            switch action {
            case .next: indicate("Next scene"); return select((index + 1) % 8)
            case .previous: indicate("Previous scene"); return select((index + 7) % 8)
            case .replay: indicate("Replaying"); return restartScene()
            case .cancel, .release: move["kind"] = action.rawValue
            }
        case .control(let sample):
            handDeliveries[sample.kind.rawValue,default:0] += 1
            move["kind"] = sample.kind.rawValue
            move["x"] = sample.position.x
            move["y"] = sample.position.y
            if let span = sample.span { move["span"] = span }
            switch sample.kind {
            case .point: indicate("Pointing")
            case .tap: indicate("Tap")
            case .pinch: indicate("Grabbed")
            case .pair: indicate("Two hands")
            }
        case .unavailable:
            handsOn = false
            resetHands()
            updateStudio()
            indicate("Hands unavailable")
            return
        }
        audio(["hand":move])
    }
    func applyMotion(_ motion: Message, _ fields: Message) {
        guard studio, active, !aligning, fields["version"] as? Int == version, fields["replay"] as? Int == replay,
              fields["channel"] as? Int == handChannel, !soundOpen else { return }
        if let hit = motion["hit"] as? [Double], hit.count == 2, hit.allSatisfy({ (0...1).contains($0) }) {
            point += 1
            send("point", ["x":hit[0], "y":hit[1], "id":point])
            return
        }
        guard let angle = motion["angle"] as? Double, angle.isFinite,
              let lift = motion["lift"] as? Double, lift.isFinite,
              let spread = motion["spread"] as? Double, spread.isFinite else { return }
        if let pos = motion["pointer"] as? Message,
           let x = pos["x"] as? Double, let y = pos["y"] as? Double, (0...1).contains(x), (0...1).contains(y) {
            cursor.center = CGPoint(x:x*surface.bounds.width, y:y*surface.bounds.height)
            cursor.isHidden = false
        } else { cursor.isHidden = true }
        handTurn = angle
        handLift = max(0, min(lift, 1))
        handSpread = max(0, min(spread, 1))
        control()
    }
    func label(_ id:String, _ caption:String, alternate: String? = nil, accessibility: String? = nil, value: String? = nil) {
        guard let button = actions[id], var style = button.configuration else { return }
        bar.reserve(button, titles: [caption, alternate].compactMap { $0 })
        if style.title != caption {
            style.title = caption
            button.configuration = style
        }
        button.accessibilityLabel = accessibility ?? caption
        button.accessibilityValue = value
    }
    func updateButtons() {
        if testingDepth { styleDepth(); view.setNeedsLayout() }
        label("Previous", "Prev", accessibility: "Previous landscape")
        label("Replay", "Replay", accessibility: "Replay landscape")
        label("Detail", inspect ? "Overview" : "Close-up", alternate: inspect ? "Close-up" : "Overview", value: inspect ? "Close-up active" : "Overview active")
        label("Fold", "View", accessibility: "View options", value: viewSummary())
        let whileTracking = studio ? "Tracking" : "Stop"
        label("Tracking", tracking ? whileTracking : "Camera", alternate: tracking ? "Camera" : whileTracking, accessibility: studio ? "Tracking options" : (tracking ? "Stop camera" : "Start camera"), value: trackingSummary())
        label("Next", "Next", accessibility: "Next landscape")
        label("Depth check", "Calibrate", accessibility: "Calibrate depth check")
        actions["Tracking"]?.tintColor = tracking ? (handsOn ? .systemMint : .systemTeal) : .white
        sceneButton.accessibilityLabel = "Choose landscape"
        sceneButton.accessibilityValue = titles[index]
        sceneButton.accessibilityHint = "Opens landscape list"
        activeMenu?.refreshVisible()
    }
    lazy var studioAudio = StudioAudio(self)
    var soundKit: WKWebView?
    var soundReady = false
    var soundOpen = false { didSet { if oldValue != soundOpen { scheduleControls() } } }
    var announcedPose = false
    var didStartMix = false
    var soundOn = false
    var soundMusic = false
    var soundWorld = false
    var soundTaps = false
    var soundFailed = false
    private var resumeSoundAfterCalibrate = false
    var soundEpoch = 0
    var soundFrames = 0
    func mountAudio() {
        guard studio, !measuring else { return }
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        studioAudio.configure(configuration)
        configuration.setURLSchemeHandler(RecordShelf(), forURLScheme: "studioaudio")
        configuration.mediaTypesRequiringUserActionForPlayback = []
        if config["LANDSCAPE_CHECK_SONGS"] == "1" {
            configuration.userContentController.addUserScript(WKUserScript(source: "window.studioOffline=true;const getSource=window.fetch;window.fetch=async (...args)=>{const result=await getSource(...args);if(!result.ok)throw Error('Status '+result.status+' '+result.type+' '+result.redirected);return result};", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        let handler = StudioHandler()
        handler.owner = self
        configuration.userContentController.add(handler, name: "studio")
        let kit = WKWebView(frame: .zero, configuration: configuration)
        kit.navigationDelegate = handler
        kit.scrollView.isScrollEnabled = false
        kit.scrollView.contentInsetAdjustmentBehavior = .never
        kit.scrollView.backgroundColor = .clear
        kit.backgroundColor = .clear
        kit.isOpaque = false
        kit.isHidden = aligning
        soundKit = kit
        view.addSubview(kit)
        _ = kit.load(URLRequest(url: RecordShelf.home))
    }
    func toggleMasterSound() {
        guard soundReady else { return }
        soundKit?.evaluateJavaScript("document.getElementById('sound')?.click()", completionHandler: nil)
    }
    func toggleSoundChannel(_ id: String) {
        guard soundReady, ["music", "ambience", "sounds"].contains(id) else { return }
        soundKit?.evaluateJavaScript("(() => { const el = document.getElementById('\(id)'); if (el) { el.checked = !el.checked; el.onchange?.(); } })()", completionHandler: nil)
    }
    func soundMessage(_ fields: Message) {
        if let proof = fields["studioSound"] as? Message, config["LANDSCAPE_CHECK_SONGS"] == "1" {
            log(["studioSound": proof])
            if proof["complete"] != nil || proof["error"] != nil {
                if proof["error"] != nil { log(["complete": "unavailable"]) }
                relay(URL.documentsDirectory.appendingPathComponent("metrics.jsonl"))
            }
            return
        }
        if fields["ready"] as? Bool == true {
            soundReady = true
            syncMusic()
            activeMenu?.refreshVisible()
            log(["mixerLoaded": true])
            return
        }
        if studioAudio.accept(fields) { return }
        if let motion = fields["motion"] as? Message { return applyMotion(motion, fields) }
        if fields["expanded"] as? Bool == true {
            soundKit?.evaluateJavaScript("document.getElementById('close')?.click()", completionHandler: nil)
            if soundOpen {
                soundOpen = false
                view.setNeedsLayout()
            }
            if active && !aligning && presentedViewController == nil {
                openMenu(tab: .sound)
            }
        } else if soundOpen {
            soundOpen = false
            if tracking { tracker.configureHands(allowHands) }
            view.setNeedsLayout()
        }
        soundFailed = fields["failed"] as? Bool == true
        if soundFailed { log(["audioUnavailable": true]) }
        guard active && !aligning && soundReady else {
            activeMenu?.refreshVisible()
            return
        }
        soundOn = fields["enabled"] as? Bool == true
        soundMusic = fields["music"] as? Bool == true
        soundTaps = fields["taps"] as? Bool == true
        let world = fields["ambience"] as? Bool == true
        if soundWorld != world {
            soundWorld = world
            soundEpoch += 1
            plan()
        }
        activeMenu?.refreshVisible()
        log(["audio": fields])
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
        soundMusic = false
        soundWorld = false
        soundTaps = false
        soundEpoch += 1
        soundOpen = false
        activeMenu?.refreshVisible()
        view.setNeedsLayout()
    }
    func syncMusic(_ cue: String? = nil, direction: Int = 1) {
        guard active, !aligning, version > 0, soundReady else { return }
        var data: Message = ["place": drawing, "neighbors": [sequence[(index + 7) % 8], sequence[(index + 1) % 8]],
                             "inspect": inspect, "direction": direction, "channel": handChannel, "reduced": UIAccessibility.isReduceMotionEnabled]
        if soundOn, let cue { data["cue"] = cue }
        audio(data)
        if config["LANDSCAPE_MIX"] == "1" && !didStartMix {
            didStartMix = true
            soundKit?.evaluateJavaScript("document.getElementById('sound').click()") { [weak self] _, error in
                self?.log(["mixStarted":error == nil])
            }
        }
    }

    typealias Message = [String: Any]
    static weak var instance: DemoController?
    let surface = DisplayView()
    let titleView = UILabel()
    let sceneButton = UIButton(type: .system)
    let clockBar = UIStackView()
    let prevHourButton = UIButton(type: .system)
    let clockButton = UIButton(type: .system)
    let nextHourButton = UIButton(type: .system)
    private var quickHourButtons = [(hour: Int, title: String, button: UIButton)]()
    var hourChoices = [(col: Int, id: String)]()
    var selectedHour: Int?
    var selectedReading = [String: String]()
    let stats = UILabel()
    let bar = LandscapeToolbar()
    let tracker = FaceTracker(collectDiagnostics: true)
    let survey = FoldSurvey()
    var lens: [Double] { (config["LANDSCAPE_LENS"] ?? "").split(separator:",").compactMap { Double($0) } }
    var measuring: Bool { config["LANDSCAPE_LENS"] == "board" || lens.count >= 3 }
    let config = ProcessInfo.processInfo.environment
    let sequence = ["skyline", "beams", "heat", "ring", "deck", "columns", "stack", "ribbon"]
    let titles = ["Rainy Skyline", "Singapore Strait", "Atlantic Light", "Crater Cove", "Kyoto", "Prairie Storm", "Sandstone Canyon", "Alpine Valley"]
    let policies = ["auto", "native", "spatial", "temporal", "adaptiveTemporal"]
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
    var point = 0
    var index = 0
    var policy = 0
    var displayMode = "auto"
    var detected = 180.0
    var layout = ""
    var presentCount = 0
    var fpsCount = 0
    var activation = 0
    var began = 0.0
    var handDelays = [Double]()
    var guide: Bool { config["LANDSCAPE_GUIDE"] == "1" }
    var studio: Bool { config["LANDSCAPE_LIST"] == nil || config["LANDSCAPE_LAB"] == "1" }
    var instrument = true { didSet { if oldValue != instrument { scheduleControls() } } }
    var aligning: Bool { studio ? instrument : guide && activation == 1 }
    var cameraMode = ""
    var manualEye = 0.0
    var manualSide = false
    var latestEye = 0.0
    var simulated = false
    var cameraSeat: ((TimeInterval) -> SIMD3<Float>)?
    private var referenceClock: ReferenceLeanClock?
    var pathSample: Task<Void,Never>?
    func simulateView(_ x: Float) {
        guard config["LANDSCAPE_PROBE"] == "1", !tracking, !simulated else { return }
        simulated = true
        manualEye = 0
        surface.recenter()
        deliveredPoseValid = false
        plan()
        pathSample = Task { [weak self] in
            for _ in 0..<140 {
                guard let self, simulated, active, !Task.isCancelled else { return }
                surface.pose(SIMD3(x,0,0), capture: CACurrentMediaTime()-0.079, arrival: CACurrentMediaTime())
                try? await Task.sleep(for: .milliseconds(17))
            }
        }
    }
    var buttonDelay = 0.0
    var leftFound = false
    var rightFound = false
    var reversed = false
    let lab = UIStackView()
    private var labCompact: Bool?
    let eyeButton = UIButton(type: .system)
    let viewpoints = ["auto", "right", "left", "both", "fitted"]
    let eyeLabels = ["Auto eye", "Right eye", "Left eye", "Both eyes","My fit"]
    var chosenEye = 3
    let cameraButton = UIButton(type: .system)
    let raiseButton = UIButton(type: .system)
    var raiseCount = 1
    let centerButton = UIButton(type: .system)
    let sideButton = UIButton(type: .system)
    let scenesButton = UIButton(type: .system)
    let scaleRail = UIView()
    let tick = UIView()
    let indicator = UIView()
    var framingCounts = [String: Int]()
    var openingTip: String? {
        guard measuredMount else { return nil }
        if effectiveAngle < 126 { return "Tilt the upper half back to 130–135°" }
        if effectiveAngle > 139 { return "Bring the upper half up to 130–135°" }
        return nil
    }
    func frameViewer() {
        guard studio && aligning else { return }
        let nextTitle = openingTip ?? (tracking ? "Look toward the camera · hold still for a moment" : "Tracking build · Tap Start camera")
        if titleView.text != nextTitle { titleView.text = nextTitle }
        let state = (126...139).contains(effectiveAngle) ? "Ready" : "Adjust the fold"
        let nextStats = String(format:"%.0f°   ·   %@",effectiveAngle,tracking ? "Looking for your eyes" : state)
        if stats.text != nextStats { stats.text = nextStats }
        if indicator.backgroundColor != .lightGray { indicator.backgroundColor = .lightGray }
    }
    func updateStudio() {
        guard studio else { return }
        updateButtons()
        lab.isHidden = !aligning
        bar.isHidden = aligning
        scaleRail.isHidden = !aligning
        cameraButton.setTitle(tracking ? "Stop" : "Start camera", for: .normal)
        cameraButton.accessibilityLabel = tracking ? "Stop camera" : "Start camera"
        cameraButton.accessibilityValue = tracking ? "On" : "Off"
        eyeButton.setTitle(eyeLabels[chosenEye], for: .normal)
        eyeButton.accessibilityLabel = "Viewing eye"
        eyeButton.accessibilityValue = eyeLabels[chosenEye]
        eyeButton.accessibilityHint = "Choose viewing eye or fit viewpoint"
        eyeButton.accessibilityIdentifier = "Viewing eye"
        raiseButton.accessibilityLabel = "Raise"
        raiseButton.accessibilityHint = "Raise calibration rings"
        centerButton.accessibilityLabel = "Recenter"
        centerButton.accessibilityHint = "Recenter tracked viewpoint"
        sideButton.setTitle(reversed ? "Reversed" : "Direction", for: .normal)
        sideButton.accessibilityLabel = "Tracking direction"
        sideButton.accessibilityValue = reversed ? "Reversed" : "Normal"
        sideButton.accessibilityHint = "Choose normal or reversed head direction"
        sideButton.accessibilityIdentifier = "Reverse"
        sideButton.backgroundColor = reversed ? .systemBrown : UIColor(white: 0.18, alpha: 1)
        scenesButton.accessibilityLabel = "Show scenes"
        scenesButton.accessibilityHint = "Return to landscapes without losing settings"
        if !allowHands || !tracking { actionMeter.isHidden = true }
        if aligning {
            titleView.text = tracking ? "Hold still at center · then lean slowly" : "Depth check · Face the center of the fold"
            stats.text = tracking ? "Finding your eyes" : "Drag sideways to preview the view · Camera off"
            if !tracking { resetMeter(); frameViewer() }
        }
    }
    func placeManualIndicator() {
        indicator.center.x = scaleRail.bounds.midX + max(-1, min(1, CGFloat(manualEye) / 70)) * max(0, scaleRail.bounds.midX - 6)
    }
    func resetMeter() {
        placeManualIndicator()
        indicator.backgroundColor = .lightGray
        leftFound = false
        rightFound = false
        consecutiveFaces = 0
        lastFace = 0
    }
    func meter(_ pose: SIMD3<Float>?) {
        guard studio && aligning && tracking else { return }
        guard let pose else {
            if CACurrentMediaTime() - lastFace > 0.25 {
                frameViewer()
            }
            return
        }
        let slope = (effectiveAngle - 90) * .pi / 180
        let eye = EyePose.position(pose)
        let up = Double(eye.y)
        let away = Double(eye.z)
        let localY = up*cos(slope) - away*sin(slope) - Double(DuoGlass.lensToFold)
        let localZ = up*sin(slope) + away*cos(slope)
        let aim = atan2(localY,localZ) * 180 / .pi
        framingCounts[aim > 16 ? "high" : aim < -16 ? "low" : "center",default:0] += 1
        let distance = CGFloat(pose.x) * (reversed ? -1 : 1)
        latestEye = Double(distance)
        indicator.center.x = scaleRail.bounds.midX + max(-1, min(1, distance / 115)) * (scaleRail.bounds.midX - 6)
        indicator.backgroundColor = abs(distance) > 114 ? .systemOrange : .systemTeal
        if distance < -22 { leftFound = true }
        if distance > 22 { rightFound = true }
        guard CACurrentMediaTime() > buttonDelay else { return }
        buttonDelay = CACurrentMediaTime() + 0.12
        let foot = Int(detected.rounded())
        if foot < 90 || foot > 150 {
            titleView.text = "Rest the Duo on a table and fold it to 130–135°"
        } else if aim > 16 && effectiveAngle < 139 {
            titleView.text = "Tilt the upper half back a little to keep your eyes in view"
        } else if aim < -16 && effectiveAngle > 117 {
            titleView.text = "Bring the upper half a little more upright"
        } else if leftFound && rightFound {
            titleView.text = "Watch the floor opening as you lean"
        } else {
            titleView.text = "Lean slowly · Look around the brass rings"
        }
        if abs(distance) > 114 {
            stats.text = "Edge of tracking · Move back toward center"
        } else {
            stats.text = String(format: "To crease center %.0f mm  ·  Up %.0f  Forward %.0f  Side %+.0f  ·  %.1f°", Double(simd_length(eye)), up, away, Double(distance), effectiveAngle)
            if pose.y < -110 || pose.y > 420 || pose.z < -230 || pose.z > 330 {
                titleView.text = "Outside the tracked area · Move back slightly"
            }
        }
    }
    func updateCameraProfile() {
        if tracking {
            tracker.mount = cameraPlacement
        }
        resetMeter()
        updateStudio()
        plan()
    }
    private func stopSimulatedView() {
        pathSample?.cancel()
        pathSample = nil
        simulated = false
        cameraSeat = nil
        surface.referencePose = nil
        referenceClock = nil
    }
    func resetViewpoint() {
        stopSimulatedView()
        seatOrigin = nil
        lastAdjustment = 0
        manualSide = !tracking
        manualEye = 0
        surface.recenter()
        deliveredPoseValid = false
        resetMeter()
        if tracking { tracker.recenter(gestures: allowHands, registerHeight: true, centerSide: chosenEye != 4) }
        updateStudio()
        plan()
    }
    func useStudio(_ on: Bool) {
        guard instrument != on || !setup || version == 0 else { return }
        if on {
            resumeSoundAfterCalibrate = soundOn
            muteStudio()
            if testingDepth { compareDepth(false) }
        }
        resetHands()
        instrument = on
        if tracking { tracker.configureHands(allowHands) }
        soundKit?.isHidden = on
        if on { raiseCount += 1 }
        manualEye = 0
        guard setup && version > 0 else {
            updateStudio()
            view.setNeedsLayout()
            select(index)
            return
        }
        presentCount = 0
        titleView.accessibilityIdentifier = "waiting"
        if !on {
            titleView.text = titles[index]
            displayClock(selectedReading[drawing])
        } else {
            displayClock(nil)
        }
        updateStudio()
        view.setNeedsLayout()
        if !on {
            syncMusic()
            if resumeSoundAfterCalibrate {
                resumeSoundAfterCalibrate = false
                toggleMasterSound()
            }
        }
        control()
        plan()
    }
    func arrangeLab(compact: Bool) {
        guard labCompact != compact else { return }
        labCompact = compact
        let buttons = [cameraButton, eyeButton, raiseButton, centerButton, sideButton, scenesButton]
        for subview in lab.arrangedSubviews {
            lab.removeArrangedSubview(subview)
            subview.removeFromSuperview()
        }
        for button in buttons {
            button.removeFromSuperview()
        }
        lab.axis = compact ? .vertical : .horizontal
        lab.spacing = 6
        lab.distribution = .fillEqually
        if compact {
            for slice in [Array(buttons[0..<3]), Array(buttons[3..<6])] {
                let row = UIStackView(arrangedSubviews: slice)
                row.axis = .horizontal
                row.spacing = 6
                row.distribution = .fillEqually
                lab.addArrangedSubview(row)
            }
        } else {
            for button in buttons {
                lab.addArrangedSubview(button)
            }
        }
    }
    func setupStudio() {
        guard studio else { return }
        view.addSubview(lab)
        for button in [cameraButton, eyeButton, raiseButton, centerButton, sideButton, scenesButton] {
            button.titleLabel?.font = .systemFont(ofSize: 13, weight: .semibold)
            button.titleLabel?.adjustsFontSizeToFitWidth = true
            button.titleLabel?.minimumScaleFactor = 0.75
            button.tintColor = .white
            button.backgroundColor = UIColor(white: 0.18, alpha: 1)
            button.layer.cornerRadius = 14
        }
        arrangeLab(compact: false)
        cameraButton.accessibilityIdentifier = "Studio camera"
        cameraButton.backgroundColor = UIColor(red: 0.0, green: 0.32, blue: 0.37, alpha: 1)
        raiseButton.setTitle("Raise", for: .normal)
        raiseButton.accessibilityIdentifier = "Raise"
        raiseButton.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            raiseCount += 1
            plan()
        }, for: .touchUpInside)
        centerButton.setTitle("Recenter", for: .normal)
        centerButton.accessibilityIdentifier = "Recenter"
        scenesButton.setTitle("Scenes →", for: .normal)
        scenesButton.accessibilityIdentifier = "Show scenes"
        cameraButton.addAction(UIAction { [weak self] _ in self?.toggleTracking() }, for: .touchUpInside)
        centerButton.addAction(UIAction { [weak self] _ in self?.resetViewpoint() }, for: .touchUpInside)
        eyeButton.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            openSubmenu("Viewing Eye") { [weak self] in self?.viewingEyeSections() ?? [] }
        }, for: .touchUpInside)
        sideButton.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            if config["LANDSCAPE_PROBE"] == "1" {
                simulateView(Float(manualEye))
                return
            }
            openSubmenu("Tracking Direction") { [weak self] in self?.trackingDirectionSections() ?? [] }
        }, for: .touchUpInside)
        scenesButton.addAction(UIAction { [weak self] _ in self?.useStudio(false) }, for: .touchUpInside)
        _ = button("Depth check", "scope") { $0.useStudio(true) }
        scaleRail.backgroundColor = UIColor(white: 0.32, alpha: 0.82)
        scaleRail.layer.cornerRadius = 1.5
        tick.backgroundColor = .white
        indicator.backgroundColor = .lightGray
        indicator.layer.cornerRadius = 5.5
        view.addSubview(scaleRail)
        scaleRail.addSubview(tick)
        scaleRail.addSubview(indicator)
        updateStudio()
    }
    var census = [String: Int]()
    var direction = 0
    var guidedFrames = 0
    var targetHits = 0
    var consecutiveFaces = 0
    var shapes = [String: Int]()
    var recentPalm = 0.0
    var lastFace = 0.0
    var recognitionCount = 0
    var gestureCount = 0
    private var handDeliveries: [String:Int] = [:]
    var cameraFrames = 0
    var previousSample: SIMD3<Float>?
    var deliveredPoseValid = false
    var previousTime = 0.0
    var cameraSteps = [Float]()
    var guardTransitions = 0
    var poseCount = 0
    var poseAges = [Double]()
    private var trackedPositions = [SIMD4<Float>]()
    private var headTrace = [[Int]]()
    var active = true { didSet { if oldValue != active { scheduleControls() } } }
    var operations = Task<Void, Never>?.none
    var suite = [String]()
    var runLength = 10.0
    var drawing: String { sequence[index] }
    var cameraPlacement: CameraMount {
        let onTop = DuoGlass(in: surface)?.cameraOnTop ?? true
        return CameraMount(["mode": stage, "auto": true, "angle": effectiveAngle,
                            "camera": onTop ? "top" : "floor", "viewingEye": viewpoints[chosenEye], "sightBias": sightBias ?? 0, "mirror": reversed])
    }
    var effectiveAngle: Double {
        let raw = detected >= 158 ? 105 : max(90, min(150, detected))
        let trim = Double(config["LANDSCAPE_TRIM"] ?? "") ?? 0
        return max(90, min(150, (measuredMount ? DuoGlass.opticalOpening(raw) : raw) + trim))
    }
    var measuredMount: Bool {
        (90...150).contains(detected) && DuoGlass(in: surface)?.cameraOnTop == true
    }
    var stage: String { studio && aligning ? "duo" : displayMode == "auto" ? ((90...150).contains(detected) ? "duo" : "flat") : displayMode }
    var trackingButton: UIButton?
    var refreshAt = 0.0

    func json(_ object: Message) -> String {
        String(decoding: try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]), as: UTF8.self)
    }
    private func finishMetrics() {
        try? logFile?.synchronize()
        if config["LANDSCAPE_CONSOLE"] == "1" {
            relay(URL.documentsDirectory.appendingPathComponent("metrics.jsonl"))
        }
    }
    func relay(_ url: URL) -> Never {
        restoreLabBrightness()
        guard let data = try? Data(contentsOf: url) else { exit(2) }
        let console = FileHandle.standardOutput
        do {
            try console.write(contentsOf: Data("\nBEGIN_LANDSCAPE_CAPTURE\n".utf8))
            try console.write(contentsOf: data)
            try console.write(contentsOf: Data("\nEND_LANDSCAPE_CAPTURE\n".utf8))
        } catch {
            exit(3)
        }
        exit(0)
    }

    private let traceGate = ProcessInfo.processInfo.environment["LANDSCAPE_POWER_TRACE"] == "1"
    private var traceStarted = false
    private var deviceCondition: Message = [:]
    private var volumeWatch: NSKeyValueObservation?
    private var nextProcessSample = 0.0
    #if LANDSCAPE_LAB
    private lazy var processCounters = LabProcessCounters(environment: config)
    private lazy var dropToken = config["LANDSCAPE_LAB"] == "1" && traceGate && config["LANDSCAPE_CONSOLE"] == "1" ? config["LANDSCAPE_D2S"] : nil
    private var dropSequence = 0
    private var lastDropReading: (active: Bool, headroom: Double)?

    private func reportDropReading(_ row: inout Message) {
        guard let token = dropToken, !token.isEmpty, traceStarted || row["error"] != nil else { return }
        let visible = active && UIApplication.shared.applicationState == .active && activation > 0 && presentCount > 0
        row["d2sActive"] = visible
        let room = (row["headroom"] as? NSNumber)?.doubleValue
        guard row["fps"] != nil || row["complete"] != nil || row["error"] != nil ||
              visible != lastDropReading?.active || room != lastDropReading?.headroom else { return }
        dropSequence += 1
        if let room { lastDropReading = (visible, room) }
        let cue: Message = ["seq": dropSequence, "token": token, "pid": ProcessInfo.processInfo.processIdentifier,
                            "active": visible, "now": row["now"] ?? NSNull(), "headroom": row["headroom"] ?? NSNull(),
                            "wall": Date().timeIntervalSince1970, "error": row["error"] != nil]
        guard JSONSerialization.isValidJSONObject(cue) else { return }
        row["d2s"] = cue
        try? FileHandle.standardOutput.write(contentsOf: Data(("\nD2S " + json(cue) + "\n").utf8))
    }

    #endif
    private func sampleProcess(into row: inout Message) {
        let now = CACurrentMediaTime()
        guard now >= nextProcessSample else { return }
        nextProcessSample = now + 1
        #if LANDSCAPE_LAB
        var cpu: (user: Double, system: Double)?
        #endif
        var usage = rusage()
        if getrusage(RUSAGE_SELF, &usage) == 0 {
            let user = Double(usage.ru_utime.tv_sec) + Double(usage.ru_utime.tv_usec) / 1e6
            let system = Double(usage.ru_stime.tv_sec) + Double(usage.ru_stime.tv_usec) / 1e6
            row["processCPU"] = user + system
            #if LANDSCAPE_LAB
            cpu = (user, system)
            #endif
        }
        var info = task_vm_info_data_t()
        let capacity = MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.stride
        var count = mach_msg_type_number_t(capacity)
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: capacity) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        #if LANDSCAPE_LAB
        if active, let counters = processCounters?.sample(at: now, cpu: cpu, vm: info, result: result, words: count) {
            row["processCounters"] = counters
        }
        #endif
        guard result == KERN_SUCCESS else {
            row["taskInfoError"] = result
            return
        }
        if info.phys_footprint > 0 { row["physicalFootprint"] = info.phys_footprint }
        if info.ledger_phys_footprint_peak > 0 { row["peakPhysicalFootprint"] = info.ledger_phys_footprint_peak }
        if info.resident_size > 0 { row["residentBytes"] = info.resident_size }
        if info.resident_size_peak > 0 { row["peakResidentBytes"] = info.resident_size_peak }
    }

    func watchDeviceCondition() {
        UIDevice.current.isBatteryMonitoringEnabled = true
        for event in [UIDevice.batteryLevelDidChangeNotification, UIDevice.batteryStateDidChangeNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(readDeviceCondition), name: event, object: nil)
        }
        volumeWatch = AVAudioSession.sharedInstance().observe(\.outputVolume, options: [.new]) { @Sendable [weak self] _, _ in
            Task { @MainActor [weak self] in self?.readDeviceCondition() }
        }
        readDeviceCondition()
    }
    @objc func readDeviceCondition() {
        let device = UIDevice.current
        if device.batteryLevel >= 0 {
            deviceCondition["batteryLevel"] = device.batteryLevel
        } else {
            deviceCondition["batteryLevel"] = NSNull()
        }
        switch device.batteryState {
        case .unknown: deviceCondition["batteryState"] = "unknown"
        case .unplugged: deviceCondition["batteryState"] = "unplugged"
        case .charging: deviceCondition["batteryState"] = "charging"
        case .full: deviceCondition["batteryState"] = "full"
        @unknown default: deviceCondition["batteryState"] = "raw" + String(device.batteryState.rawValue)
        }
        deviceCondition["outputVolume"] = AVAudioSession.sharedInstance().outputVolume
    }
    private var brightnessChecked = false
    private var foundBrightness: (screen: UIScreen, level: CGFloat)?
    func applyLabBrightness() {
        guard !brightnessChecked, let text = config["LANDSCAPE_BRIGHTNESS"], let screen = view.window?.windowScene?.screen else { return }
        brightnessChecked = true
        guard let level = Double(text), (0.5...1.0).contains(level) else {
            log(["error": "LANDSCAPE_BRIGHTNESS " + text + " is not a level from 0.5 to 1.0"])
            return
        }
        foundBrightness = (screen, screen.brightness)
        screen.brightness = CGFloat(level)
        for event in [UIApplication.didEnterBackgroundNotification, UIApplication.willTerminateNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(restoreLabBrightness), name: event, object: nil)
        }
    }
    @objc func restoreLabBrightness() {
        guard let found = foundBrightness else { return }
        foundBrightness = nil
        found.screen.brightness = found.level
    }
    func log(_ fields: Message) {
        if traceGate && !traceStarted && fields["fps"] != nil && CACurrentMediaTime()-began >= 2 {
            traceStarted=true
            try? FileHandle.standardOutput.write(contentsOf: Data("\nSTART_DUO_PROFILE\n".utf8))
        }
        var row = fields
        row["name"] = drawing
        row["run"] = activation
        row["now"] = CACurrentMediaTime()
        if fields["fps"] != nil { sampleProcess(into: &row) }
        if measuring && !announcedPose && fields["fps"] != nil && CACurrentMediaTime() - began >= 2 && presentCount > 0 && config["LANDSCAPE_READY"] == "1" {
            announcedPose = true
            FileHandle.standardOutput.write(Data(("DUO_REFERENCE " + drawing + " " + String(version) + " " + String(turn) + "\n").utf8))
        }
        row["since"] = CACurrentMediaTime() - began
        row["policy"] = policies[policy]
        row["layout"] = stage
        row["hinge"] = detected
        row["opticalAngle"] = effectiveAngle
        row["angle"] = turn
        if studio {
            row["inspectRequested"] = inspect
            row["spreadRequested"] = handSpread
            row["alignment"] = aligning
            row["controlsFaded"] = controlsFaded
        }
        if studio || (fields["fps"] != nil && (testingDepth || travelSetting != .measured)) {
            row["headTravel"] = travelSetting.title
        }
        if measuring {
            let grid = survey.grid
            row["surveyGridMM"] = [Double(grid.pitch.width), Double(grid.pitch.height)]
            if let quiet = grid.quiet { row["surveyQuietMM"] = Double(quiet) }
            row["surveyUTC"] = Date().timeIntervalSince1970
        }
        row["thermal"] = ProcessInfo.processInfo.thermalState.rawValue
        row["lowPower"] = ProcessInfo.processInfo.isLowPowerModeEnabled
        if freshPose { row["freshPose"] = true }
        if unpacedFrames { row["unpacedFrames"] = true }
        if cameraSeat != nil { row["seatClock"] = "camera" }
        referenceClock?.record(into: &row)
        row.merge(deviceCondition) { _, reading in reading }
        if let screen = view.window?.windowScene?.screen {
            row["peak"] = screen.maximumFramesPerSecond
            row["headroom"] = screen.displayHeadroom.current
            row["potential"] = screen.potentialEDRHeadroom
            row["brightness"] = screen.brightness
            row["arm"] = studyArm
            if let link = surface.presentationInfo { row["latency"] = link.0; row["horizonMs"] = link.1 }
            row["pixels"] = [Int((view.bounds.width * screen.nativeScale).rounded()), Int((view.bounds.height * screen.nativeScale).rounded())]
        }
        #if LANDSCAPE_LAB
        reportDropReading(&row)
        #endif
        guard JSONSerialization.isValidJSONObject(row) else { return }
        try? logFile?.write(contentsOf: Data((json(row) + "\n").utf8))
    }
    func send(_ action: String, _ fields: Message? = nil) {
        guard let call = LandscapeMessage(["action": "metal", "generation": 1, "operation": action, "payload": fields.map(json) ?? "", "serial": prepared]) else {
            fail("Invalid " + action)
            return
        }
        surface.receive(call)
    }
    func fail(_ message: String) {
        renderingError = true
        titleView.text = message
        titleView.accessibilityIdentifier = "failed"
        log(["error": message])
        operations?.cancel()
        restoreLabBrightness()
        UIApplication.shared.isIdleTimerDisabled = false
    }
    func button(_ name: String, _ symbol: String, _ action: @escaping @MainActor (DemoController) -> Void) -> UIButton {
        let button = UIButton(type: .system)
        button.backgroundColor = UIColor.black.withAlphaComponent(0.58)
        button.layer.cornerRadius = 20
        button.tintColor = .white
        var style = UIButton.Configuration.plain()
        style.title = name
        style.image = UIImage(systemName: symbol)
        style.imagePlacement = .top
        style.imagePadding = 3
        style.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(pointSize:16, weight:.semibold)
        style.contentInsets = NSDirectionalEdgeInsets(top:3, leading:1, bottom:3, trailing:1)
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { original in
            var updated = original
            updated.font = LandscapeToolbar.font
            return updated
        }
        button.configuration = style
        button.titleLabel?.adjustsFontSizeToFitWidth = true
        button.titleLabel?.minimumScaleFactor = 0.72
        actions[name] = button
        button.accessibilityLabel = name
        button.accessibilityIdentifier = name
        button.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            action(self)
        }, for: .touchUpInside)
        bar.addSubview(button)
        return button
    }
    override func viewDidLoad() {
        super.viewDidLoad()
        Self.instance = self
        view.backgroundColor = .black
        view.addSubview(surface)
        surface.isUserInteractionEnabled = true
        for label in [titleView, stats] {
            label.textColor = .white
            label.textAlignment = .center
            label.backgroundColor = UIColor.black.withAlphaComponent(0.58)
            label.layer.cornerRadius = 13
            label.layer.masksToBounds = true
            label.adjustsFontSizeToFitWidth = true
            view.addSubview(label)
        }
        titleView.font = .systemFont(ofSize: 15, weight: .semibold)
        titleView.isUserInteractionEnabled = true
        titleView.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(openSceneMenu)))
        var sceneStyle = UIButton.Configuration.filled()
        sceneStyle.image = UIImage(systemName: "chevron.up.chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold))
        sceneStyle.baseBackgroundColor = UIColor.black.withAlphaComponent(0.62)
        sceneStyle.baseForegroundColor = .white
        sceneStyle.cornerStyle = .medium
        sceneButton.configuration = sceneStyle
        sceneButton.accessibilityIdentifier = "Scenes"
        sceneButton.accessibilityLabel = "Choose landscape"
        sceneButton.isHidden = true
        sceneButton.addAction(UIAction { [weak self] _ in self?.openSceneMenu() }, for: .touchUpInside)
        view.addSubview(sceneButton)
        clockBar.axis = .horizontal
        clockBar.spacing = 6
        clockBar.alignment = .fill
        clockBar.distribution = .fill
        clockBar.isHidden = true
        for (btn, symbol, id, label, delta) in [
            (prevHourButton, "chevron.left", "Previous hour", "Previous hour", -1),
            (nextHourButton, "chevron.right", "Next hour", "Next hour", 1)
        ] {
            var style = UIButton.Configuration.filled()
            style.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold))
            style.baseBackgroundColor = UIColor(white: 0.06, alpha: 0.88)
            style.baseForegroundColor = UIColor(red: 1, green: 0.87, blue: 0.63, alpha: 1)
            style.cornerStyle = .capsule
            btn.configuration = style
            btn.accessibilityIdentifier = id
            btn.accessibilityLabel = label
            btn.widthAnchor.constraint(equalToConstant: 44).isActive = true
            btn.addAction(UIAction { [weak self] _ in self?.stepHour(delta) }, for: .touchUpInside)
        }
        clockButton.accessibilityLabel = "Time of day"
        clockButton.accessibilityIdentifier = "Time of day"
        clockButton.accessibilityHint = "Opens hours by time of day"
        clockButton.addAction(UIAction { [weak self] _ in self?.openHourPicker() }, for: .touchUpInside)
        clockBar.addArrangedSubview(prevHourButton)
        clockBar.addArrangedSubview(clockButton)
        clockBar.addArrangedSubview(nextHourButton)
        quickHourButtons.removeAll()
        for (hour, name) in [(6, "Dawn"), (12, "Noon"), (18, "Dusk"), (0, "Night")] {
            let pill = UIButton(type: .system)
            pill.accessibilityIdentifier = "QuickHour.\(hour)"
            pill.accessibilityLabel = "\(name), \(HourPeriod.format(hour))"
            pill.isHidden = true
            let minWidth = pill.widthAnchor.constraint(greaterThanOrEqualToConstant: 56)
            minWidth.priority = UILayoutPriority(999)
            minWidth.isActive = true
            pill.addAction(UIAction { [weak self] _ in self?.chooseHour(hour) }, for: .touchUpInside)
            quickHourButtons.append((hour, name, pill))
            clockBar.addArrangedSubview(pill)
        }
        view.addSubview(clockBar)
        titleView.text = "Preparing landscapes"
        titleView.accessibilityIdentifier = "preparing"
        stats.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        stats.accessibilityIdentifier = "metrics"
        cursor.frame.size = CGSize(width:20, height:20)
        cursor.layer.cornerRadius = 10
        cursor.layer.borderWidth = 2
        cursor.layer.borderColor = UIColor.white.cgColor
        cursor.backgroundColor = .systemTeal.withAlphaComponent(0.76)
        cursor.isUserInteractionEnabled = false
        cursor.isHidden = true
        actionMeter.isHidden = true
        actionMeter.textColor = .white
        actionMeter.font = .systemFont(ofSize:13,weight:.semibold)
        actionMeter.textAlignment = .center
        actionMeter.backgroundColor = UIColor(red:0.015,green:0.17,blue:0.19,alpha:0.94)
        actionMeter.layer.cornerRadius = 13
        actionMeter.layer.masksToBounds = true
        actionMeter.adjustsFontSizeToFitWidth = true
        view.addSubview(actionMeter)
        view.addSubview(cursor)
        view.addSubview(bar)
        if studio { makeDepthBar() }
        _ = button("Previous", "chevron.left") { $0.select(($0.index + 7) % 8) }
        _ = button("Replay", "arrow.counterclockwise") { $0.restartScene() }
        _ = button("Detail", "magnifyingglass") { $0.resetHands(); $0.inspect.toggle(); $0.updateButtons(); $0.control(); $0.audio(["focus": $0.inspect, "cue": "tap"]) }
        _ = button("Fold", "rectangle.split.1x2") { $0.viewChoices() }
        trackingButton = button("Tracking", "viewfinder") { root in
            if root.studio { root.openMenu(tab: .tracking) }
            else { root.toggleTracking() }
        }
        _ = button("Next", "chevron.right") { $0.select(($0.index + 1) % 8) }
        surface.addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(spin)))
        let pickReading = DepthPick(target: self, action: #selector(pick))
        pickReading.touching = { [weak self] down in self?.touchDepth(down) }
        pickReading.pressed = { [weak self] p, time in
            guard let self, !aligning else { return }
            send("press", ["x": p.x / surface.bounds.width, "y": p.y / surface.bounds.height, "id": point + 1, "pressedAt": time])
        }
        surface.addGestureRecognizer(pickReading)
        surface.addInteraction(UIHingeInteraction { [weak self] _, update in
            guard let self, let hinge = update.hinge, hinge.status != .unknown, hinge.angle.isFinite else { return }
            let angle = Double(hinge.angle) * 180 / .pi
            if abs(angle - detected) >= 0.08 {
                detected = angle
                tracker.updateHinge(effectiveAngle)
                if !tracking || CACurrentMediaTime() - lastFace > 0.25 { frameViewer() }
                if displayMode == "auto" || stage == "duo" { plan() }
            }
        })
        NotificationCenter.default.addObserver(self, selector: #selector(pause), name: UIApplication.willResignActiveNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(resume), name: UIApplication.didBecomeActiveNotification, object: nil)
        let url = Bundle.main.url(forResource: "tour", withExtension: "json")!
        let demo = try! JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! Message
        scenes = demo["samples"] as! [String:Message]
        updates = demo["updates"] as! [[String:Message]]
        let output = URL.documentsDirectory.appendingPathComponent("metrics.jsonl")
        if config["LANDSCAPE_RELAY"] == "1" {
            relay(output)
        }
        let earlier = URL.documentsDirectory.appendingPathComponent("metrics-previous.jsonl")
        try? FileManager.default.removeItem(at: earlier)
        try? FileManager.default.moveItem(at: output, to: earlier)
        try? Data().write(to: output)
        logFile = try? FileHandle(forWritingTo: output)
        watchDeviceCondition()
        displayMode = config["LANDSCAPE_LAYOUT"] ?? "auto"
        let keys = LandscapeLooks.keys(config)
        looks = LandscapeLooks.folded(keys)
        for key in keys {
            if key == "evenTravel" { evenTravel = true }
            if key == "freshPose" { freshPose = true }
            if key == "unpacedFrames" { unpacedFrames = true }
        }
        policy = policies.firstIndex(of: config["LANDSCAPE_POLICY"] ?? "auto") ?? 0
        suite = (config["LANDSCAPE_LIST"] ?? "").split(separator: ",").map(String.init)
        runLength = max(3, Double(config["LANDSCAPE_SECONDS"] ?? "10") ?? 10)
        if (!suite.isEmpty || (measuring && config["LANDSCAPE_PLATE"] != nil)) && studio { instrument = false }
        setupStudio()
        if studio { setupSight() }
        mountAudio()
        if measuring {
            survey.backgroundColor = .clear
            survey.isOpaque = false
            survey.contentMode = .redraw
            survey.isUserInteractionEnabled = false
            survey.edgesOnly = lens.count >= 3
            view.addSubview(survey)
            for item in [titleView as UIView,stats,sceneButton,clockBar,lab,bar,scaleRail] { item.alpha = 0 }
        }
        NotificationCenter.default.addObserver(self, selector: #selector(motionSetting), name: UIAccessibility.reduceMotionStatusDidChangeNotification, object: nil)
        installImmersion()
        surface.emit = { [weak self] event in self?.received(event) }
    }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        surface.frame = view.bounds
        if fitting { layoutSight() }
        if measuring { survey.frame = view.bounds }
        let horizontalInset = max(12, max(view.safeAreaInsets.left, view.safeAreaInsets.right))
        let availableWidth = max(240, view.bounds.width - 2 * horizontalInset)
        let width = min(availableWidth, 612)
        let left = (view.bounds.width - width) / 2
        let top = max(8, view.safeAreaInsets.top + 4)
        let bottom = max(8, view.safeAreaInsets.bottom)
        let mixing = soundKit != nil && !aligning
        let reserve: CGFloat = mixing ? 130 : 0
        let showScenePicker = studio && !aligning && !measuring && suite.isEmpty
        let sceneSpace: CGFloat = showScenePicker ? 50 : 0
        let headerWidth = max(120, width - reserve - sceneSpace)
        let inset: CGFloat = (mixing || showScenePicker) ? 0 : 22
        titleView.isHidden = false
        stats.isHidden = false
        titleView.frame = CGRect(x: left + inset, y: top, width: max(80, headerWidth - 2 * inset), height: 28)
        stats.frame = CGRect(x: left, y: top + 31, width: headerWidth, height: 25)
        sceneButton.isHidden = !showScenePicker
        sceneButton.frame = CGRect(x: left + headerWidth + 6, y: top + 6, width: 44, height: 44)
        soundKit?.frame = CGRect(x: left + width - 124, y: top, width: 124, height: 56)
        let compare = testingDepth && canCompare
        let activeDepthCount = poseControl ? 10 : 9
        let compactDepth = width < CGFloat(activeDepthCount) * 48
        if studio { arrangeDepthBar(compact: compactDepth) }
        depthBar.isHidden = !compare
        depthBar.frame = CGRect(x: left, y: top + 62, width: width, height: compactDepth ? 96 : 52)
        let showClock = !hourChoices.isEmpty && drawing == "heat" && !aligning && !compare
        clockBar.isHidden = !showClock
        let showQuickHours = showClock && width >= 480
        for entry in quickHourButtons { entry.button.isHidden = !showQuickHours }
        let clockWidth = showQuickHours ? min(width, 520) : min(width, 240)
        clockBar.frame = CGRect(x: left + (width - clockWidth) / 2, y: top + 62, width: clockWidth, height: 44)
        bar.place(left: left, bottom: view.bounds.height - bottom - 2, width: width)
        actionMeter.frame = CGRect(x:view.bounds.midX-104,y:bar.frame.minY-33,width:208,height:27)
        let compactLab = width < 440
        if studio { arrangeLab(compact: compactLab) }
        let labWidth = compactLab ? width : min(width, 560)
        let labHeight: CGFloat = compactLab ? 94 : 54
        lab.frame = CGRect(x: (view.bounds.width - labWidth) / 2, y: view.bounds.height - bottom - labHeight - 2, width: labWidth, height: labHeight)
        scaleRail.frame = CGRect(x: left + width * 0.18, y: stats.frame.maxY + 10, width: width * 0.64, height: 3)
        tick.frame = CGRect(x: scaleRail.bounds.midX - 0.5, y: -5, width: 1, height: 13)
        if indicator.bounds.width == 0 || indicator.center.x > scaleRail.bounds.width {
            indicator.bounds.size = CGSize(width: 11, height: 11)
            indicator.center = CGPoint(x: scaleRail.bounds.midX, y: 1.5)
        }
        if !tracking { placeManualIndicator() }
        if setup && layout != makeLayout() { plan() }
    }
    func measureFormats() async {
        let devices = AVCaptureDevice.DiscoverySession(deviceTypes: [.builtInInnerUltraWideCamera,.builtInWideAngleCamera,.builtInUltraWideCamera], mediaType: .video, position: .front).devices
        for device in devices {
            var records = Set<String>()
            for format in device.formats {
                let size = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
                let hz = format.videoSupportedFrameRateRanges.map { Int($0.maxFrameRate) }.max() ?? 0
                records.insert(String(format:"%d×%d @%d  %.1f / %.1f", size.width, size.height, hz, format.videoFieldOfView, format.geometricDistortionCorrectedVideoFieldOfView))
            }
            log(["optics":device.deviceType.rawValue, "formats":records.sorted()])
        }
        let formats = ARFaceTrackingConfiguration.supportedVideoFormats
        log(["arCount":formats.count])
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else { return }
        let ar = ARSession()
        ar.viewLayer = surface.layer
        defer { ar.pause() }
        for (i,format) in formats.prefix(10).enumerated() {
            if Task.isCancelled || !active { return }
            let setup = ARFaceTrackingConfiguration()
            setup.videoFormat = format
            setup.isLightEstimationEnabled = false
            let now = CACurrentMediaTime()
            ar.run(setup,options:[.resetTracking,.removeExistingAnchors])
            for _ in 0..<14 {
                try? await Task.sleep(for: .milliseconds(125))
                if !active || Task.isCancelled { return }
                guard let f = ar.currentFrame, f.timestamp > now + 0.25 else { continue }
                let intrinsics = f.camera.intrinsics
                let v = f.camera.imageResolution
                let values = [intrinsics[0].x,intrinsics[1].y,intrinsics[2].x,intrinsics[2].y]
                log(["arIndex":i, "rotation":ar.viewRotationAngle ?? -1, "resolution":[v.width,v.height], "intrinsics":values,"rate":format.framesPerSecond,"deviceType":format.captureDeviceType.rawValue])
                break
            }
        }
    }
    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        applyLabBrightness()
        guard !setup else { return }
        if config["LANDSCAPE_INNER"] == "1" {
            setup = true
            titleView.text = "Measuring the inside lens"
            operations = Task { [weak self] in
                defer { self?.restoreLabBrightness() }
                guard let self, AVCaptureDevice.authorizationStatus(for:.video) == .authorized else { return }
                for (width,height,rate) in [(1024,768,30),(640,480,30),(1920,1440,30),(1280,1280,30),(1920,1080,60)] {
                    guard active else { return }
                    do {
                        let record = try await Task.detached { try InsideReadout().measure(width:Int32(width), height:Int32(height), rate:Int32(rate)) }.value
                        log(["inside":record, "complete":"lens"])
                    } catch {
                        log(["inside":"unavailable", "complete":"lens"])
                    }
                }
                finishMetrics()
                titleView.text = "Lens measurements complete"
            }
            return
        }
        if config["LANDSCAPE_OPTICS"] == "1" {
            setup = true
            titleView.text = "Measuring the camera field of view"
            operations = Task { [weak self] in
                defer { self?.restoreLabBrightness() }
                guard let self else { return }
                await measureFormats()
                finishMetrics()
                titleView.text = "Finished measuring the lens"
                titleView.accessibilityIdentifier = "Camera optics"
            }
            return
        }
        if let length = config["LANDSCAPE_CAPACITY"].flatMap(Int.init) {
            setup = true
            titleView.text = "Measuring fresh frames offscreen"
            let names = suite.compactMap { name -> (String, String)? in
                guard let subject = scenes[name] else { return nil }
                return (name, json(subject))
            }
            let hz = Int(config["LANDSCAPE_HZ"] ?? "") ?? 150
            let scale = Double(config["LANDSCAPE_FIXED"] ?? "") ?? 0.6
            let depth = Int(config["LANDSCAPE_QUEUE"] ?? "") ?? 3
            let limit = Float(config["LANDSCAPE_LIMIT"] ?? "") ?? 2.5222
            operations = Task { [weak self] in
                do {
                    let result = try await Task.detached(priority:.userInitiated) {
                        try CapacityTrial.run(names, samples:length, hz:hz, ratio:scale, limit:limit, depth:depth)
                    }.value
                    guard let self else { exit(2) }
                    let file = URL.documentsDirectory.appendingPathComponent("capacity.jsonl")
                    try result.write(to:file, options:.atomic)
                    self.relay(file)
                } catch {
                    self?.restoreLabBrightness()
                    FileHandle.standardOutput.write(Data("DUO_CAPACITY error \(error)\n".utf8))
                    exit(2)
                }
            }
            return
        }
        if config["LANDSCAPE_RIM"] == "1" {
            setup = true
            titleView.text = "Measuring the instrument under a simulated lean"
            let sample = String(decoding:try! JSONSerialization.data(withJSONObject:scenes["skyline"]!),as:UTF8.self)
            operations = Task { [weak self] in
                defer { self?.restoreLabBrightness() }
                do {
                    let result = try await Task.detached {
                        let gpu = MTLCreateSystemDefaultDevice()!
                        return try RimGauge.run(sample, device:gpu, library:gpu.makeDefaultLibrary()!, resources:Bundle.main.resourceURL!)
                    }.value
                    guard let self else { return }
                    log(["rimTrace":result])
                    titleView.text = "Completed simulation"
                    titleView.accessibilityIdentifier = "Metal contact check"
                } catch { self?.fail("Capture failed \(error)") }
            }
            return
        }
        guard surface.supported else { fail("Metal 4 unavailable"); return }
        surface.setActive(true)
        send("open")
    }
    @objc func pause() {
        guard active else { return }
        active = false
        #if LANDSCAPE_LAB
        processCounters?.reset()
        #endif
        pendingDepthPick = nil
        touchingDepth = false
        if testingDepth { chooseDepth(0) }
        muteStudio()
        if tracking { stopTracker() }
        send("pause")
        surface.setActive(false)
        log(["paused": true])
    }
    @objc func resume() {
        guard !active else { return }
        active = true
        surface.setActive(true)
        syncMusic()
        plan()
        log(["resumed": true])
    }
    @objc func pick(_ gesture: UITapGestureRecognizer) {
        guard !aligning else { return }
        let capture = gesture as? DepthPick
        let p = capture?.origin ?? gesture.location(in: surface)
        point += 1
        if testingDepth && motion > 0 {
            pendingDepthPick = point
            control()
        }
        var fields: Message = ["x": p.x / surface.bounds.width, "y": p.y / surface.bounds.height, "id": point]
        if let time = capture?.started { fields["pressedAt"] = time }
        send("point", fields)
    }
    @objc func spin(_ gesture: UIPanGestureRecognizer) {
        if studio && aligning {
            if !tracking && !simulated {
                manualSide = true
                manualEye = Double(max(-70, min(70, (gesture.location(in: surface).x / surface.bounds.width - 0.5) * 176)))
                placeManualIndicator()
                plan()
            }
            return
        }
        draggingDepth = gesture.state == .began || gesture.state == .changed
        turn += gesture.translation(in: surface).x / max(1, view.bounds.width) * 4.8
        gesture.setTranslation(.zero, in: surface)
        control()
    }
    func stopTracker() {
        if fitting { endSight(nil) }
        parallaxGuard = ParallaxGuard()
        if tracking && studio && aligning { manualEye = latestEye }
        manualSide = false
        resetHands()
        tracker.stop()
        tracking = false
        deliveredPoseValid = false
        surface.pose(nil, capture: CACurrentMediaTime(), arrival: CACurrentMediaTime())
        trackingButton?.tintColor = .white
        cameraMode = ""
        updateStudio()
        plan()
    }
    func toggleTracking() {
        if config["LANDSCAPE_PROBE"] == "1" { return }
        if tracking { stopTracker(); return }
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else {
            Task { [weak self] in
                let granted = await AVCaptureDevice.requestAccess(for: .video)
                if granted, let self, active, !tracking { toggleTracking() }
            }
            return
        }
        guard ARFaceTrackingConfiguration.isSupported else { stats.text = "Tracking unavailable"; return }
        seatOrigin = nil
        lastAdjustment = 0
        tracking = true
        manualSide = false
        latestEye = manualEye
        surface.recenter()
        deliveredPoseValid = false
        manualEye = 0
        cameraMode = stage
        resetMeter()
        updateStudio()
        trackingButton?.tintColor = .systemTeal
        tracker.mount = cameraPlacement
        tracker.updateHinge(effectiveAngle)
        tracker.handSample = { [weak self] duration, recognized in
            guard let self, tracking else { return }
            handDelays.append(duration)
            shapes[recognized, default: 0] += 1
            if recognized != "absent" && recognized != "unknown" && recognized != "error" { recognitionCount += 1 }
            if recognized == "open" {
                recentPalm = CACurrentMediaTime()
                if recentPalm > noticeUntil { showHand("Palm found · Swipe left or right") }
            } else if recognized == "unknown" && CACurrentMediaTime() > max(recentPalm + 0.38, noticeUntil) {
                showHand("Show fingers and wrist")
            }
        }
        tracker.start(in: surface, gestures: allowHands, deliver: { [weak self] pose, capture in
            guard let self else { return }
            let arrival = CACurrentMediaTime()
            let age = max(0, arrival-capture) * 1000
            cameraFrames += 1
            if let previousSample, let pose, capture > previousTime, capture - previousTime <= 0.08 {
                let d = pose - previousSample
                cameraSteps.append((d.x*d.x + d.y*d.y + d.z*d.z).squareRoot())
            }
            previousSample = pose
            previousTime = capture
            if fitting {
                if !supportsSight { endSight(nil); return }
                let position = age < 190 ? pose.map { reversed ? -$0.x : $0.x } : nil
                lineFit.add(x:position,half:tracker.halfSpan,at:capture)
            }
            if testingDepth {
                if parallaxGuard.note(pose, at:capture), motion > 0 { guardTransitions += 1; control() }
            }
            meter(pose)
            if !simulated {
                if let displayEye = eyeForDisplay(pose) {
                    if surface.pose(displayEye, capture: capture, arrival: arrival) { deliveredPoseValid = true }
                } else if deliveredPoseValid, surface.pose(nil, capture: capture, arrival: arrival) {
                    deliveredPoseValid = false
                }
            } else if let cameraSeat {
                surface.pose(cameraSeat(capture), capture: capture, arrival: arrival)
            }
            traceHead(pose, capture: capture, arrival: arrival)
            if let pose {
                poseCount += 1
                poseAges.append(age)
                let location = EyePose.position(pose)
                if stage == "duo", simd_length_squared(location).isFinite {
                    trackedPositions.append(SIMD4(location, simd_length(location)))
                }
                lastFace = CACurrentMediaTime()
                consecutiveFaces += 1
                if aligning && direction != 0 {
                    guidedFrames += 1
                    if pose.x * Float(direction) >= 18 { targetHits += 1; census[direction > 0 ? "right" : "left", default: 0] += 1 }
                    if pose.x * Float(direction) <= -18 { census[direction > 0 ? "rightReversed" : "leftReversed", default: 0] += 1 }
                }
            } else { consecutiveFaces = 0 }
        }, handEvent: { [weak self] event, age, capture in self?.applyHand(event, age: age, capture: capture) }, failed: { [weak self] _ in
            self?.log(["trackingInterrupted": true])
            self?.stopTracker()
        })
        plan()
    }
    func traceHead(_ pose: SIMD3<Float>?, capture: Double, arrival: Double) {
        guard logFile != nil else { return }
        let place = pose.map { delta -> [Int] in
            let eye = EyePose.position(delta)
            guard simd_length_squared(eye).isFinite else { return [] }
            return [eye.x, eye.y, eye.z].map { Int(($0 * 100).rounded()) }
        }
        headTrace.append([Int((capture * 10000).rounded()), Int((arrival * 10000).rounded())] + (place ?? []))
    }
    private var measuredBounds = ""
    func measureGlass(_ size: Message) {
        guard let screen = surface.window?.windowScene?.screen, logFile != nil else { return }
        func values(_ rect: CGRect) -> [CGFloat] { [rect.minX, rect.minY, rect.width, rect.height] }
        func regions(_ kind: UIView.ReservedRegion.Kind) -> [Message] {
            surface.reservedRegions(kind: kind, options: .includeInactive).map { r in
                ["active": r.isActive, "points": values(r.frame), "core": values(r.frame.inset(by: r.margins))]
            }
        }
        let geometry: Message = ["surface":values(surface.bounds), "screen": values(screen.bounds),
                                 "view":values(surface.convert(surface.bounds, to:screen.coordinateSpace)),
                                 "division":regions(.division), "occlusion":regions(.occlusion)]
        let sample: Message = ["geometry": geometry, "sceneBounds": size]
        let key=json(sample)
        guard key != measuredBounds else { return }
        measuredBounds = key
        log(sample)
    }
    func makeLayout() -> String {
        let angle = effectiveAngle
        let bounds = surface.bounds
        let landscape = bounds.width > bounds.height
        let crease = DuoGlass(in: surface).map { $0.crease / max(bounds.height, 1) } ?? 0.5
        let size: Message = ["width": bounds.width, "height": bounds.height]
        measureGlass(size)
        let sight = lens.count >= 3 ? lens : [manualEye,260,350]
        var config: Message = ["mode": stage, "widthMm": landscape ? 157.72 : 110.93, "heightMm": landscape ? 110.93 : 157.72,
                               "auto": true, "bendRadius": sight.count >= 6 ? sight[5] : measuredMount ? DuoGlass.bendRadius(at: angle) : 0, "instrument": aligning, "manualSide": manualSide, "gauge": sight.count >= 5 && sight[4] > 0, "raise": aligning ? raiseCount : 0, "mirror": reversed, "tabletop": studio || self.config["LANDSCAPE_TABLE"] == "1", "grid": "lines",
                               "hinge": max(0.4, min(0.6, crease)), "stripMm": 0, "angle": sight.count >= 4 ? sight[3] : angle, "eyeX": sight[0], "eyeY": sight[1], "eyeZ": sight[2]]
        looks.apply(to: &config, share: travelSetting.share, even: evenTravel)
        if measuring {
            for (input,field) in [("FREEZE","motionSample"),("OFFSET","sightOffset"),("OFFSET_Y","sightHeight"),("OFFSET_Z","sightDistance"),("RELIEF","depthTest")] {
                if let value = Double(self.config["LANDSCAPE_" + input] ?? ""), value.isFinite { config[field] = value }
            }
        }
        return json(["size": size, "config": config])
    }
    @objc func motionSetting() {
        plan()
    }
    func plan() {
        guard setup, active, version > 0 else { return }
        if fitting && !supportsSight { endSight(nil) }
        if testingDepth && !canCompare { compareDepth(false) }
        if tracking && cameraMode != stage {
            cameraMode = stage
            seatOrigin = nil
            lastAdjustment = 0
            tracker.mount = cameraPlacement
            tracker.updateHinge(effectiveAngle)
            tracker.recenter(gestures: allowHands, registerHeight: true)
            surface.recenter()
            deliveredPoseValid = false
            resetMeter()
        }
        layout = makeLayout()
        let reduced = studio && UIAccessibility.isReduceMotionEnabled
        raiseButton.isHidden = reduced
        var data: Message = ["version": version, "resolution": policies[policy], "layout": layout, "replay": replay, "duration": 1500, "fast": !studio || !aligning || tracking || simulated,
                      "live": (!studio || !aligning) && !reduced, "intro": !reduced, "reduced": reduced, "effects": true, "cinematic": true, "hdr": true, "tracking": tracking || simulated,
                      "intensity": 0.8, "dark": true, "ambience": soundWorld, "epoch": soundEpoch]
        if let ceiling = Double(config["LANDSCAPE_HDR_CEILING"] ?? "") { data["hdrCeiling"] = ceiling }
        send("plan", data)
    }
    func control() {
        var data: Message = ["angle": turn + handTurn, "inspect": inspect, "lift": handLift, "spread": handSpread]
        if shapeChoice != 0 { data["stand"] = shapeChoice }
        if testingDepth && canCompare && motion > 0 {
            data["wave"] = motion
            data["travel"] = distances[travel]
            data["rate"] = frequencies[tempo]
            if motion == 4 { data["pulse"] = pulseStart }
            if (tracking && parallaxGuard.moving) || draggingDepth || !cursor.isHidden || handSpread > 0 || handLift > 0 { data["aiming"] = true }
        }
        if testingDepth && (touchingDepth || pendingDepthPick != nil) { data["holding"] = true }
        if !canCompare && studio { data["noMotion"] = true }
        send("control", data)
    }
    func displayClock(_ selected: String?) {
        guard studio && !aligning && drawing == "heat" && !measuring && suite.isEmpty,
              let selected, let chart = scenes[drawing]?["chart"] as? Message,
              let items = chart["items"] as? [Message],
              let current = items.first(where: { $0["id"] as? String == selected }),
              let row = current["row"] as? Int, let column = current["col"] as? Int else {
            hourChoices = []
            selectedHour = nil
            clockBar.isHidden = true
            view.setNeedsLayout()
            return
        }
        hourChoices = items.compactMap { item -> (Int, String)? in
            guard item["row"] as? Int == row, let col = item["col"] as? Int, let id = item["id"] as? String else { return nil }
            return (col, id)
        }.sorted { $0.0 < $1.0 }
        selectedHour = column
        let label = HourPeriod.format(column)
        let warm = UIColor(red: 1, green: 0.87, blue: 0.63, alpha: 1)
        var style = UIButton.Configuration.filled()
        style.title = label
        style.image = UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        style.imagePlacement = .trailing
        style.imagePadding = 6
        style.baseBackgroundColor = UIColor(white: 0.06, alpha: 0.88)
        style.baseForegroundColor = warm
        style.cornerStyle = .capsule
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
            var updated = incoming
            updated.font = .systemFont(ofSize: 14, weight: .semibold)
            return updated
        }
        clockButton.configuration = style
        clockButton.accessibilityValue = "\(label), \(HourPeriod.period(for: column).title)"
        for entry in quickHourButtons {
            let active = entry.hour == column
            var pillStyle = UIButton.Configuration.filled()
            pillStyle.title = entry.title
            pillStyle.cornerStyle = .capsule
            pillStyle.contentInsets = NSDirectionalEdgeInsets(top: 4, leading: 8, bottom: 4, trailing: 8)
            pillStyle.baseBackgroundColor = active ? warm : UIColor(white: 0.08, alpha: 0.86)
            pillStyle.baseForegroundColor = active ? .black : warm
            pillStyle.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in
                var updated = incoming
                updated.font = .systemFont(ofSize: 12, weight: .semibold)
                return updated
            }
            entry.button.configuration = pillStyle
            entry.button.accessibilityValue = active ? "Selected" : nil
            entry.button.accessibilityTraits = active ? [.button, .selected] : .button
        }
        titleView.text = titles[index]
        activeMenu?.refreshVisible()
        view.setNeedsLayout()
    }
    func chooseHour(_ col: Int) {
        guard drawing == "heat", !aligning,
              let match = hourChoices.first(where: { $0.col == col }),
              selectedReading[drawing] != match.id else { return }
        point += 1
        pendingDepthPick = nil
        chooseReading(match.id)
    }
    func stepHour(_ delta: Int) {
        guard !hourChoices.isEmpty else { return }
        let currentIndex = selectedHour.flatMap { current in hourChoices.firstIndex(where: { $0.col == current }) } ?? 0
        let count = hourChoices.count
        let target = hourChoices[((currentIndex + delta) % count + count) % count]
        chooseHour(target.col)
    }
    func chooseReading(_ id: String) {
        selectedReading[drawing] = id
        version += 1
        syncMusic("tap")
        send("set", ["selected": id, "reason": "selection", "direction": 1])
        if drawing == "heat" { displayClock(id) }
        plan()
        log(["pick": true])
    }
    func select(_ newIndex: Int) {
        guard setup else { return }
        let step = newIndex == (index + 7) % 8 ? -1 : 1
        resetHands()
        index = newIndex
        stance = 0
        turn = measuring ? Double(config["LANDSCAPE_SWIVEL"] ?? "") ?? 0 : 0
        inspect = (measuring || !suite.isEmpty) && config["LANDSCAPE_CLOSER"] == "1"
        replay += 1
        activation += 1
        pending = nil
        fpsCount = 0
        presentCount = 0
        began = CACurrentMediaTime()
        titleView.text = studio ? titles[index] : titles[index] + "  ·  Sample data"
        titleView.accessibilityIdentifier = "waiting"
        var model = scenes[drawing]!
        model["reason"] = version == 0 ? "entry" : guide && activation == 2 ? "filter" : "exhibit"
        if let initialSelected = model["selected"] as? String {
            selectedReading[drawing] = initialSelected
        }
        version += 1
        displayClock(model["selected"] as? String)
        if studio { updateStudio() }
        log(["requested": version])
        syncMusic("chart", direction: step)
        send("set", model)
        control()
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
            if suite.isEmpty {
                if measuring, let scene = config["LANDSCAPE_PLATE"] {
                    guard let n = sequence.firstIndex(of:scene) else { return fail("Unknown photo scene") }
                    select(n)
                } else { select(0) }
                if config["LANDSCAPE_SELFTEST"] == "1" { demonstrateControls() }
            } else { start() }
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
        if let id = fields["id"] as? Int, fields["point"] != nil, pendingDepthPick == id {
            pendingDepthPick = nil
            control()
        }
        if let raw = fields["point"] as? String, fields["id"] as? Int == point, let data = raw.data(using: .utf8),
           let result = try? JSONSerialization.jsonObject(with: data) as? Message, let id = result["id"] as? String {
            chooseReading(id)
            return
        }
        guard fields["version"] as? Int == version else { return }
        var info = fields
        if fields["presented"] as? Bool == true {
            presentCount += 1
            titleView.accessibilityIdentifier = studio && aligning ? "Instrument ready" : drawing
        }
        if let fps = fields["fps"] as? Double, fields["gpu"] as? Double != nil {
            let ratio = (fields["ratio"] as? Double ?? 1) * 100
            fpsCount += 1
            let room = view.window?.windowScene?.screen.displayHeadroom.current ?? 1
            let light = room > 1.01 ? String(format:"HDR %.1f×",room) : "SDR 1×"
            let scope = inspect ? "Close-up" : "Overview"
            let label = scope + " · " + String(format: "%.0f fps · %.0f%% · GPU %.1f ms · ", fps, ratio, fields["gpu"] as? Double ?? 0) + light + (reversed ? " · Reversed" : "") + (tracking && stage == "duo" && !aligning ? " · " + travelSetting.title : "")
            if studio { info["h34"] = studioAudio.metrics() }
            if soundOn { info["audioFrames"] = soundFrames }
            soundFrames = 0
            if let wideCost { info.merge(wideCost.report()) { _, right in right } }
            if testingDepth || travelSetting != .measured {
                info["comparison"] = depthMoves[motion]
                info["shape"] = shapeChoice
                info["sweepMM"] = distances[travel]
                info["sweepHz"] = frequencies[tempo]
            }
            info["poses"] = poseCount
            info["headTrace"] = headTrace
            headTrace.removeAll(keepingCapacity: true)
            if stage == "duo" { info["border"] = looks.glassLook.isEmpty ? LandscapeLooks.standardKey : looks.glassLook }
            info["handPolicy"] = handsOn
            if !handDelays.isEmpty {
                handDelays.sort()
                info["handMedian"] = handDelays[handDelays.count / 2]
            }
            if !poseAges.isEmpty {
                poseAges.sort()
                info["ageMedian"] = poseAges[poseAges.count / 2]
            }
            if !trackedPositions.isEmpty {
                var station = [String:Int]()
                for (index,axis) in ["side","up","forward","creaseCenter"].enumerated() {
                    let values = trackedPositions.map { $0[index] }.sorted()
                    station[axis] = Int(values[values.count / 2].rounded())
                }
                info["trackedMedianMM"] = station
                trackedPositions.removeAll(keepingCapacity:true)
            }
            if tracking || cameraFrames > 0 {
                info["cameraFrames"] = cameraFrames
                info["captureTiming"] = tracker.captureTiming()
                if !cameraSteps.isEmpty {
                    cameraSteps.sort()
                    info["step95"] = cameraSteps[cameraSteps.count * 95 / 100]
                    info["stepMax"] = cameraSteps[cameraSteps.count-1]
                    cameraSteps.removeAll(keepingCapacity: true)
                }
                info["guardChanges"] = guardTransitions
                guardTransitions = 0
                if !tracker.frameAge.isEmpty {
                    tracker.frameAge.sort()
                    info["frameDelay"] = tracker.frameAge[tracker.frameAge.count / 2]
                    info["frameDelay95"] = tracker.frameAge[tracker.frameAge.count * 95 / 100]
                    tracker.frameAge.removeAll(keepingCapacity: true)
                }
                info["sensorView"] = tracker.readout
                info["framing"] = framingCounts
                info["reversed"] = reversed
                framingCounts.removeAll(keepingCapacity:true)
                info["gates"] = tracker.diagnostics
                tracker.diagnostics.removeAll(keepingCapacity: true)
                info["inferences"] = handDelays.count
                info["hands"] = recognitionCount
                info["shapes"] = shapes
                shapes.removeAll(keepingCapacity: true)
                info["events"] = gestureCount
                info["handDeliveries"] = handDeliveries
                handDeliveries.removeAll(keepingCapacity:true)
                if !handDelays.isEmpty {
                    info["handMs"] = handDelays[handDelays.count * 95 / 100]
                }
                let feedback = poseCount > 0 ? (recognitionCount > 0 ? "Face + hand" : "Face tracked") : "Face the camera"
                if !(studio && aligning) { stats.text = (CACurrentMediaTime() < noticeUntil ? handNotice : feedback) + " · " + label }
                cameraFrames = 0
                gestureCount = 0
                recognitionCount = 0
            } else if !(studio && aligning) {
                stats.text = "\(policies[policy]) · \(stage) · \(label)"
            }
            handDelays.removeAll(keepingCapacity: true)
            if !poseAges.isEmpty { info["age"] = poseAges[poseAges.count*95/100] }
            poseCount = 0
            poseAges.removeAll(keepingCapacity: true)
        }
        log(info)
    }
    func demonstrateControls() {
        operations = Task { [weak self] in
            guard let self else { return }
            let board = URL.documentsDirectory.appendingPathComponent("metrics.jsonl")
            @MainActor func waitFrame() async {
                for _ in 0..<160 {
                    if soundReady && presentCount > 0 { return }
                    try? await Task.sleep(for:.milliseconds(50))
                }
            }
            await waitFrame()
            let initialDefaultsPreserved = travelSetting == .usual && looks.glassLook == LandscapeLooks.foldedGlass && looks.depthLooksOn.isEmpty && !evenTravel && !freshPose && !unpacedFrames
            let ready = !lab.isHidden && bar.isHidden && soundReady && presentCount > 0
            scenesButton.sendActions(for:.touchUpInside)
            await waitFrame()
            try? await Task.sleep(for:.milliseconds(1200))
            view.layoutIfNeeded()
            var results: Message = ["calibrated":ready,"sound":soundReady,"scenes":lab.isHidden && !bar.isHidden && presentCount>0]
            if wakeSurface.superview != nil && allowsQuiet {
                let state = (version, index, inspect, point, turn, tracking, soundOn)
                let middle = surface.center
                let target = view.hitTest(middle,with:nil)
                restControls()
                results["idleFade"] = bar.alpha == 0 && stats.alpha == 0 && titleView.alpha == 0 && soundKit?.alpha == 0 && surface.alpha == 1 && view.hitTest(middle,with:nil) === wakeSurface
                contactChanged(true)
                results["idleWake"] = bar.alpha == 1 && stats.alpha == 1 && titleView.alpha == 1 && soundKit?.alpha == 1 && view.hitTest(middle,with:nil) === wakeSurface && view.hitTest(bar.center,with:nil) === wakeSurface
                restControls()
                results["heldAwake"] = !controlsFaded && idleTimer == nil
                contactChanged(false)
                results["idleRelease"] = view.hitTest(middle,with:nil) === target && target != nil && wakeSurface.isHidden && state.0 == version && state.1 == index && state.2 == inspect && state.3 == point && state.4 == turn && state.5 == tracking && state.6 == soundOn
                menuPresented = true
                restControls()
                results["menuVisible"] = !controlsFaded && idleTimer == nil
                menuPresented = false
                results["idleRearmed"] = idleTimer != nil
            }
            results["labels"] = bar.subviews.compactMap { ($0 as? UIButton)?.configuration?.title }
            results["widths"] = bar.subviews.map { Int($0.bounds.width) }
            results["textFit"] = bar.textFit
            let restingFrames = bar.subviews.map { $0.frame }
            var layoutFailures = [[String: Any]]()
            @MainActor func checkLayout() -> [[Int]] {
                let saved = bar.frame
                defer { bar.place(left: saved.minX, bottom: saved.maxY, width: saved.width) }
                let widths: [CGFloat] = [296, 351, 366, 378, 406, 652, 820, 350 + 1 / 3, 372.5, 766 + 2 / 3]
                return widths.map { width in
                    bar.place(left: 0, bottom: saved.maxY, width: width)
                    for item in bar.subviews { item.layoutIfNeeded() }
                    let frames = bar.subviews.map { $0.frame }
                    guard frames.allSatisfy({ $0.width >= 44 && $0.height >= 44 && bar.bounds.contains($0) }),
                          frames.allSatisfy({ a in frames.filter({ a.intersects($0) }).count == 1 }),
                          bar.textFit.allSatisfy({ $0 }) else {
                        layoutFailures.append(["width": width, "bounds": [bar.bounds.width, bar.bounds.height],
                                               "frames": frames.map { [$0.minX, $0.minY, $0.width, $0.height, $0.maxX] },
                                               "fits": bar.textFit])
                        return []
                    }
                    let lines = Dictionary(grouping: frames, by: { $0.minY })
                    return lines.keys.sorted().compactMap { lines[$0]?.count }
                }
            }
            let rowCounts = checkLayout()
            results["buttonRows"] = rowCounts
            results["balancedRows"] = rowCounts.allSatisfy { counts in
                counts.reduce(0, +) == bar.subviews.count && (counts.max() ?? 0) - (counts.min() ?? 0) <= 1
            }
            if canCompare {
                let baseline = (version,index,replay,turn,tracking,inspect)
                let originalSetting = travelSetting
                compareDepth(true)
                view.layoutIfNeeded()
                results["quietStart"] = motion == 0 && distances[travel] == 0.5 && frequencies[tempo] == 0.5
                let keys = depthButtons.filter { !$0.isHidden }
                results["compareFit"] = !depthBar.isHidden && keys.count == (poseControl ? 10 : 9) && keys.allSatisfy {
                    $0.bounds.width >= 44 && $0.bounds.height >= 44 && $0.titleLabel?.isHidden == false
                }
                chooseDepth(4)
                let once = pulseStart
                try? await Task.sleep(for:.milliseconds(100))
                chooseDepth(4)
                let repeated = pulseStart > once && motion == 4
                try? await Task.sleep(for:.seconds(1 / frequencies[tempo] + 0.12))
                results["singlePulse"] = repeated && motion == 0 && testingDepth && pulseReturn == nil
                var retiming = true
                for change in [5,6,7] {
                    chooseDepth(4)
                    let pressed = pulseStart
                    chooseDepth(change)
                    retiming = retiming && motion == 0 && pulseStart == pressed && pulseReturn == nil
                }
                results["noRetrigger"] = retiming
                travelSetting = originalSetting
                travel = 0
                tempo = 0
                let expected = poseControl ? [0,1,2,3,4,0,0,0,0,0] : [0,1,2,3,4,0,0,0,0]
                var modes = [Int]()
                var comparisonShapes = [Int]()
                for _ in 0..<3 {
                    chooseDepth(8)
                    comparisonShapes.append(shapeChoice)
                }
                results["angles"] = comparisonShapes == (poseControl ? [2,3,0] : [0,0,0])
                for key in keys {
                    key.sendActions(for:.touchUpInside)
                    modes.append(motion)
                    try? await Task.sleep(for:.milliseconds(130))
                }
                results["comparison"] = modes == expected && stance == 0 && travelSetting == originalSetting && pulseReturn == nil && travel == 1 && tempo == 1 && !testingDepth &&
                    baseline == (version,index,replay,turn,tracking,inspect)
                travel = 0
                tempo = 0
            }
            actions["Detail"]?.sendActions(for:.touchUpInside)
            results["detail"] = inspect && actions["Detail"]?.configuration?.title == "Overview"
            view.layoutIfNeeded()
            results["detailTextFit"] = bar.textFit
            results["stableButtons"] = restingFrames == bar.subviews.map { $0.frame }
            results["stableRows"] = rowCounts == checkLayout()
            results["layoutFailures"] = layoutFailures
            actions["Detail"]?.sendActions(for:.touchUpInside)
            let first = index
            actions["Next"]?.sendActions(for:.touchUpInside)
            await waitFrame()
            results["forward"] = index == (first+1)%8 && presentCount>0
            actions["Previous"]?.sendActions(for:.touchUpInside)
            await waitFrame()
            results["back"] = index == first && presentCount>0
            try? await Task.sleep(for:.milliseconds(1260))
            tracking = true
            handsOn = true
            updateButtons()
            let image = FrontImage(display:.identity,width:1080,height:1440)!
            @MainActor func feed(_ kind:HandControl.Kind, _ x:Double, _ y:Double, _ span:Double? = nil) async {
                let input = HandControl(kind,at:SIMD2(x,y),image:image,span:span)
                applyHand(.control(input),age:90)
                try? await Task.sleep(for:.milliseconds(74))
            }
            await feed(.point,0.4,0.68)
            await feed(.point,0.4,0.68)
            results["pointer"] = !cursor.isHidden
            await feed(.pinch,0.4,0.65)
            for step in 1...5 { await feed(.pinch,0.4 + Double(step)*0.04,0.65 + Double(step)*0.06) }
            results["turn"] = handTurn
            results["lift"] = handLift
            applyHand(.gesture(.release),age:98)
            for step in 0...6 { await feed(.pair,0.5,0.68,0.28 + Double(step)*0.065) }
            results["spread"] = handSpread
            results["feedback"] = !actionMeter.isHidden
            travelSetting = .steady
            let evenBefore = evenTravel
            var steady = true
            for (even, expected) in [(false, SIMD3<Float>(60,63,-109)), (true, SIMD3<Float>(45,63,-109))] {
                evenTravel = even
                lastAdjustment = 0
                seatOrigin = nil
                let zero = eyeForDisplay(SIMD3(0,54,-127))
                steady = steady && zero == SIMD3(0,54,-127) && eyeForDisplay(SIMD3(100,74,-87)) == expected
            }
            evenTravel = evenBefore
            results["steady"] = steady
            travelSetting = .balanced
            lastAdjustment = 0
            results["balanced"] = eyeForDisplay(SIMD3(100,74,-87)) == SIMD3(80,70,-95)
            travelSetting = .measured
            lastAdjustment = 0
            results["measured"] = eyeForDisplay(SIMD3(100,74,-87)) == SIMD3(100,74,-87)
            travelSetting = .usual
            lastAdjustment = 0
            let old = handChannel
            applyHand(.gesture(.next),age:98)
            await waitFrame()
            results["swipe"] = index == (first+1)%8 && presentCount>0
            applyMotion(["angle":4.0,"lift":1.0,"spread":1.0],["version":version,"replay":replay,"channel":old])
            results["cleared"] = handChannel != old && handTurn==0 && handLift==0 && handSpread==0 && cursor.isHidden
            applyHand(.gesture(.previous),age:96)
            await waitFrame()
            results["previous"] = index == first && presentCount>0
            let count = replay
            applyHand(.gesture(.replay),age:98)
            results["replay"] = replay == count+1
            tracking = false
            let viewIds = viewMenuSections().flatMap { $0.items.map(\.id) }
            let viewTitles = viewMenuSections().flatMap { $0.items.map(\.title) }
            let everydayClean = !viewIds.contains(where: { $0.contains("lattice") || $0.contains("midGlass") || $0.contains("deepSpace") || $0.contains("FreshPose") || $0.contains("UnpacedFrames") }) &&
                viewTitles.first == "Gentle" &&
                viewMenuSections()[1].items.first?.title == "Dark margin" &&
                viewMenuSections().allSatisfy { $0.items.count <= 4 }
            let defaultsPreserved = initialDefaultsPreserved && travelSetting == .usual && looks.glassLook == LandscapeLooks.foldedGlass && looks.depthLooksOn.isEmpty && !evenTravel && !freshPose && !unpacedFrames
            let advancedIds = advancedMenuSections().flatMap { $0.items.map(\.id) }
            let legacyIds = legacyExperimentsSections().flatMap { $0.items.map(\.id) }
            let diagnosticsPreserved = advancedIds.contains("Diagnostics.FreshPose") && advancedIds.contains("Diagnostics.UnpacedFrames") &&
                advancedIds.contains("Diagnostics.EvenTravel") && legacyIds.contains("Legacy.lattice") && legacyIds.contains("Legacy.midGlass") &&
                legacyIds.contains("Legacy.deepSpace") && legacyIds.contains("Legacy.deepSpacePreview") && legacyIds.contains("Legacy.steady")
            let noopBefore = (version, replay, turn, inspect)
            selectScene(index)
            let noopScenePreserved = noopBefore == (version, replay, turn, inspect)
            let savedInspect = inspect
            let savedTurn = turn
            let savedIndex = index
            select(2)
            await waitFrame()
            inspect = true
            turn = 0.75
            let heatHourBefore = selectedHour
            stepHour(1)
            let steppedHour = selectedHour
            let replayBeforeCalibrate = replay
            useStudio(true)
            await waitFrame()
            useStudio(false)
            await waitFrame()
            let calibratePreserved = index == 2 && inspect && abs(turn - 0.75) < 0.001 && replay == replayBeforeCalibrate && selectedHour == steppedHour && steppedHour != heatHourBefore
            let periodsValid = HourPeriod.allCases.count == 4 && HourPeriod.allCases.allSatisfy { $0.hours.count == 6 } && hourChoices.count == 24
            let barTargetsFit = bar.subviews.allSatisfy { $0.bounds.width >= 44 && $0.bounds.height >= 44 && bar.bounds.contains($0.frame) }
            select(savedIndex)
            inspect = savedInspect
            turn = savedTurn
            results["menuChecks"] = [
                "everydayClean": everydayClean,
                "defaultsPreserved": defaultsPreserved,
                "diagnosticsPreserved": diagnosticsPreserved,
                "noopScenePreserved": noopScenePreserved,
                "calibratePreserved": calibratePreserved,
                "periodsValid": periodsValid,
                "barTargetsFit": barTargetsFit
            ]
            log(["controlsResult":results,"complete":"controls"])
            try? logFile?.synchronize()
            relay(board)
        }
    }
    func start() {
        operations = Task { [weak self] in
            guard let self else { return }
            UIApplication.shared.isIdleTimerDisabled = true
            defer {
                restoreLabBrightness()
                UIApplication.shared.isIdleTimerDisabled = false
                if tracking { stopTracker() }
                stopSimulatedView()
            }
            if let mode = Int(config["LANDSCAPE_WIDE"] ?? "") {
                guard config["LANDSCAPE_TRACK"] != "1", AVCaptureDevice.authorizationStatus(for:.video) == .authorized else { fail("No camera"); return }
                guard config["LANDSCAPE_WIDE_CAMERA"] != "primary" || (config["LANDSCAPE_ARMS"] ?? "").split(separator:",").allSatisfy({ $0 == "off" }) else { fail("Primary camera probe needs LANDSCAPE_ARMS off"); return }
                let feed = WideCost(mode)
                wideCost = feed
                feed.start(Int32(config["LANDSCAPE_PIXELS"] ?? "") ?? 1024, rate: Int32(config["LANDSCAPE_WIDE_RATE"] ?? "") ?? 30,
                           primary: config["LANDSCAPE_WIDE_CAMERA"] == "primary")
            }
            defer { wideCost?.stop() }
            let leanClock = config["LANDSCAPE_LEAN_CLOCK"]
            let path = LeanPath(config, origin: EyePose.reference)
            if leanClock == "reference" {
                guard !checking, path != nil else {
                    fail("Reference motion needs a finite lab path without live calibration")
                    return
                }
            }
            if checking {
                let granted = await AVCaptureDevice.requestAccess(for: .video)
                for _ in 0..<120 {
                    if active { break }
                    try? await Task.sleep(for: .milliseconds(50))
                }
                guard granted, active else { fail("Camera permission missing"); return }
                toggleTracking()
                log(["trackingStarted": tracking])
            }
            if let path {
                simulated = true
                surface.recenter()
                deliveredPoseValid = false
                plan()
                let start = CACurrentMediaTime()
                log(["synthetic": path.seat, "withHands": config["LANDSCAPE_VISION"] == "1"])
                if leanClock == "camera" {
                    cameraSeat = { capture in path.offset(Float(capture - start)) }
                } else if leanClock == "reference" {
                    referenceClock = ReferenceLeanClock(start: start)
                    surface.referencePose = { [weak self] now in
                        guard let capture = self?.referenceClock?.capture(at: now) else { return nil }
                        return (path.offset(Float(capture - start)), capture)
                    }
                } else {
                    pathSample = Task { [weak self] in
                        while !Task.isCancelled {
                            guard let self, simulated, active else { return }
                            surface.pose(path.offset(Float(CACurrentMediaTime() - start) - 0.072), capture: CACurrentMediaTime()-0.072, arrival: CACurrentMediaTime())
                            try? await Task.sleep(for: .microseconds(16500))
                        }
                    }
                }
            }
            let arms = (config["LANDSCAPE_ARMS"] ?? "").split(separator:",").map(String.init)
            for (runIndex,name) in suite.enumerated() {
                if !arms.isEmpty {
                    let arm = arms[runIndex % arms.count]
                    studyArm = arm
                    surface.measuredLatency(Float((config["LANDSCAPE_LEADS"] ?? "").split(separator:",").map(String.init).enumerated().first(where: { $0.offset == runIndex })?.element ?? "1") ?? 1)
                    handsOn = arm == "both"
                    if (arm == "off") == tracking { toggleTracking() }
                    if tracking { tracker.configureHands(handsOn) }
                }
                guard let next = sequence.firstIndex(of: name) else { fail("Unknown landscape"); return }
                select(next)
                for _ in 0..<400 {
                    if presentCount > 0 || Task.isCancelled { break }
                    try? await Task.sleep(for: .milliseconds(50))
                }
                guard presentCount > 0, !Task.isCancelled else { fail("Presentation timeout"); return }
                scheduleControls()
                if checking && aligning {
                    titleView.text = "Center your face about 40 cm from the fold"
                    try? await Task.sleep(for: .milliseconds(1200))
                    resetViewpoint()
                    for _ in 0..<1800 {
                        if consecutiveFaces >= 22 || Task.isCancelled || !tracking { break }
                        try? await Task.sleep(for: .milliseconds(50))
                    }
                    guard consecutiveFaces >= 22 else { fail("Waiting for a viewer timed out"); return }
                }
                let first = CACurrentMediaTime()
                var refreshed = false
                var last = -1.0
                var cachedTitleIndex = -1
                var cachedHint = ""
                var cachedTitle = ""
                while !Task.isCancelled {
                    let elapsed = CACurrentMediaTime() - first
                    let portion = elapsed / runLength
                    if checking && guide {
                        let hint: String
                        if CACurrentMediaTime() - lastFace > 0.55 {
                            direction = 0
                            hint = "Face the display to resume tracking"
                        } else if aligning {
                            let which = portion < 0.23 ? 0 : portion < 0.50 ? 1 : portion < 0.84 ? -1 : 0
                            if direction != which { targetHits = 0; direction = which }
                            if which == 0 { hint = portion < 0.23 ? "Close one eye and watch the brass base" : "Now look with both eyes" }
                            else {
                                let side = direction > 0 ? "right" : "left"
                                hint = targetHits > 4 ? "✓ " + side.capitalized + " lean detected · watch the rings" : "Slowly lean 5 cm to your " + side
                            }
                        } else if activation == suite.count {
                            direction = 0
                            if portion < 0.14 { hint = "Keep your face in view" }
                            else if portion < 0.76 {
                                hint = CACurrentMediaTime() - recentPalm < 0.45 ? "Palm found · sweep slowly across" : "Open palm next to cheek · include your wrist"
                            } else { hint = "Lower your hand and look around" }
                        } else {
                            direction = 0
                            let suffix = portion < 0.5 ? "  ·  Lean side to side" : "  ·  Try one eye"
                            if cachedTitleIndex != index || cachedHint != suffix {
                                cachedTitleIndex = index
                                cachedHint = suffix
                                cachedTitle = titles[index] + suffix
                            }
                            hint = cachedTitle
                        }
                        if titleView.text != hint { titleView.text = hint }
                    } else if endurance {
                        if cachedTitleIndex != index {
                            cachedTitleIndex = index
                            cachedTitle = titles[index] + "  ·  Thermal test · No action needed"
                        }
                        if titleView.text != cachedTitle { titleView.text = cachedTitle }
                    } else if checking {
                        let hint = tracker.diagnostics["anchor", default: 0] == 0 && cameraFrames > 16 ? "Face the front camera" : portion < 0.25 ? "Look at the display" : portion < 0.52 ? "Move your head slightly" : portion < 0.85 ? "Raise one open hand" : "Lower your hand"
                        if cachedTitleIndex != index || cachedHint != hint {
                            cachedTitleIndex = index
                            cachedHint = hint
                            cachedTitle = titles[index] + "  ·  " + hint
                        }
                        if titleView.text != cachedTitle { titleView.text = cachedTitle }
                    }
                    if portion >= 1 { break }
                    if (!checking || endurance) && config["LANDSCAPE_STILL"] != "1" && portion > 0.33 && portion < 0.64 && elapsed - last > 0.015 {
                        let phase = (portion - 0.33) / 0.31 * 2 * .pi
                        turn = config["LANDSCAPE_CIRCLE"] == "1" ? phase : sin(phase) * 0.65
                        last = elapsed
                        control()
                    } else if portion >= 0.64 && !refreshed {
                        turn = 0
                        control()
                        refreshed = true
                        if runLength >= 6 && config["LANDSCAPE_STILL"] != "1" {
                            pending = updates[activation % updates.count][name]
                            prepared += 1
                            refreshAt = CACurrentMediaTime()
                            log(["prepare": prepared])
                            send("prepare", pending)
                        }
                    }
                    try? await Task.sleep(for: .milliseconds(8))
                }
                guard !Task.isCancelled, fpsCount > 0 else { fail("No frame metrics"); return }
                if aligning { log(["alignment": census, "guided": guidedFrames]) }
                log(["complete": name, "presentations": presentCount, "samples": fpsCount])
            }
            finishMetrics()
            titleView.accessibilityIdentifier = "done"
            titleView.text = "Run complete · Sample data"
            tourFinished = true
        }
    }
}

struct RimGauge {
    static let codes: [Int] = (0...65535).map {
        let light = Float(Float16(bitPattern: UInt16($0)))
        guard light.isFinite, light > 0 else { return 0 }
        let display = light < 0.0031308 ? 12.92 * light : 1.055 * powf(light, 1/2.4) - 0.055
        return Int((min(display, 1) * 255).rounded())
    }

    static func run(_ sample: String, device: any MTLDevice, library: any MTLLibrary, resources: URL) throws -> String {
        let w = 1878, h = 2670
        let renderer = try LandscapeRenderer(device:device, library:library, resources:resources, samples:4)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat:.rgba16Float, width:w, height:h, mipmapped:false)
        descriptor.storageMode = .shared
        descriptor.usage = [.renderTarget, .shaderRead]
        let image = device.makeTexture(descriptor:descriptor)!
        var support = [[Int]](repeating:[],count:6)
        for y in 0..<h {
            let up = 78.86-(Double(y)+0.5)*157.72/Double(h)
            for x in 0..<w {
                let side = abs(((Double(x)+0.5)/Double(w)-0.5)*110.93)
                let row = abs(up-32.5)
                let edge = max(side-45,row-26,(side+row-65)*0.70710678)
                let i = (y*w+x)*4
                if abs(edge+0.22)<1.57 && up>50 && side<38 { support[0].append(i) }
                if abs(edge+0.22)<1.57 && up>16 && up<50 && side>40 { support[1].append(i) }
                if abs(edge+0.22)<1.57 && up>50 && side>=38 { support[2].append(i) }
                if abs(edge+0.22)<1.57 && up<10 && side>30 { support[3].append(i) }
                if up < -40 {
                    let radius = hypot(side,up+32)
                    if abs(radius-29.4)<1.6 { support[4].append(i) }
                    if abs(radius-21)<0.55 { support[5].append(i) }
                }
            }
        }
        func layout(_ x:Double,_ y:Double,_ z:Double,_ angle:Double,_ rise:Int = 0) -> String {
            """
            {"config":{"mode":"duo","auto":true,"halfBendMm":3.1,"instrument":true,"raise":\(rise),"tabletop":true,"widthMm":110.93,"heightMm":157.72,"hinge":0.5,"stripMm":0,"angle":\(angle),"grid":"lines",
            "eyeX":\(x),"eyeY":\(y),"eyeZ":\(z)},"size":{"width":669,"height":951,"top":60,"bottom":864}}
            """
        }
        try renderer.scene.configure(layout(0,260,230,111.13))
        try renderer.set(sample)
        try renderer.scene.control(#"{"inspect":false,"angle":0}"#)
        var frame = try LandscapeFrame(width:w,height:h,ratio:1,hinge:0.5)
        var raw = [UInt16](repeating:0,count:4*w*h)
        var results = [[String:Any]]()
        var old = [Int]()
        var next = [Int]()
        for index in 0..<384 {
            let j = index % 192
            let t = Double(j % 96)
            let x = t<12 ? 0.0 : 74.0*sin((t-12) * 0.030)
            let y = j<96 ? 240.0 : 315.0
            let z = j<96 ? 201.0 : 223.0
            let angle = j<96 ? 111.13 : 134.06
            let sway = t<12 ? 0.0 : sin(t*0.085)
            try renderer.scene.configure(layout(j<96 ? x : -x, y+sway*10, z+sway*6, angle, index<192 ? 0 : index))
            frame.effects = true
            frame.reset = j%96 == 0
            frame.now = Double(j)*1000/120
            frame.time = 10.24+Double(j)/120
            frame.delta = 1000/120
            frame.limit = 1.6
            frame.progress = 1
            guard try renderer.render(frame, into:image) != nil else { throw LandscapeFailure.invalidFrame }
            let wait = CACurrentMediaTime()+5
            while renderer.metrics.inFlight>0 && CACurrentMediaTime()<wait { Thread.sleep(forTimeInterval:0.00025) }
            guard renderer.metrics.inFlight==0 && renderer.metrics.failed==0 else { throw LandscapeFailure.invalidFrame }
            raw.withUnsafeMutableBytes { bytes in
                image.getBytes(bytes.baseAddress!, bytesPerRow:w*8, from:MTLRegionMake2D(0,0,w,h), mipmapLevel:0)
            }
            next.removeAll(keepingCapacity:true)
            for (n,strip) in support.enumerated() {
                var sum = 0, change = 0, few = 0, large = 0, peak = 0
                for p in strip {
                    let v = (3*codes[Int(raw[p])]+6*codes[Int(raw[p+1])]+codes[Int(raw[p+2])]+5)/10
                    if j%96>0 {
                        let d = abs(v-old[next.count])
                        change+=d
                        if d>8 { few+=1 }
                        if d>24 { large+=1 }
                        peak=max(peak,d)
                    }
                    sum+=v
                    next.append(v)
                }
                results.append(["i":index,"region":n,"samples":strip.count,"light":sum,"d":change,"m":few,"l":large,"p":peak])
            }
            swap(&old,&next)
        }
        return String(decoding:try JSONSerialization.data(withJSONObject:results),as:UTF8.self)
    }
}

struct CapacityTrial {
    struct Panel: Sendable {
        let width: Int
        let height: Int
        let layout: String
    }

    static func run(_ selection: [(String,String)], samples: Int, hz: Int, ratio: Double, limit: Float, depth: Int, panel: Panel? = nil) throws -> Data {
        guard let device = MTLCreateSystemDefaultDevice(), let library = device.makeDefaultLibrary(),
              !selection.isEmpty, (1...3).contains(depth), (90...3600).contains(samples),
              (60...240).contains(hz), (0.6...1).contains(ratio), (1...8).contains(limit) else { throw LandscapeFailure.invalidFrame }
        let width = panel?.width ?? 1878, height = panel?.height ?? 2670
        let poseHz = panel == nil ? 60 : 30
        var frame = try LandscapeFrame(width: width, height: height, ratio: ratio, hinge: panel == nil ? 0.5 : nil)
        let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false)
        desc.storageMode = .private
        desc.usage = [.renderTarget, .shaderRead]
        let targets = try (0..<depth).map { _ -> any MTLTexture in
            guard let texture = device.makeTexture(descriptor: desc) else { throw LandscapeFailure.unavailable }
            return texture
        }
        let slots = targets.map { _ in DispatchSemaphore(value: 1) }
        let renderer = try LandscapeRenderer(device: device, library: library, resources: Bundle.main.resourceURL!, samples: 4)
        if let layout = panel?.layout {
            try renderer.scene.configure(layout)
        } else {
            try renderer.scene.configure(#"{"config":{"mode":"duo","auto":true,"tabletop":true,"widthMm":110.93,"heightMm":157.72,"hinge":0.5,"stripMm":0,"angle":125.83,"eyeX":-4.915,"eyeY":228.352,"eyeZ":142.099,"halfBendMm":3.1,"instrument":false,"grid":"lines"},"size":{"width":626,"height":890,"top":54,"bottom":816}}"#)
        }
        frame.tracking = true
        frame.delta = 1000 / Double(hz)
        frame.limit = limit
        frame.effects = true
        frame.progress = 1
        var output = Data()
        var seq = 0
        func wait(_ slot: DispatchSemaphore) throws {
            guard slot.wait(timeout: .now()+5) == .success else { throw LandscapeFailure.invalidFrame }
        }
        for (site, selectionJSON) in selection {
            try renderer.set(selectionJSON)
            try renderer.scene.control(#"{"inspect":false,"angle":0}"#)
            try renderer.scene.recenter()
            var camera = 0
            let epoch = Double(seq) * frame.delta + 250
            let warm = 90
            for collecting in [false, true] {
                let length = collecting ? samples : warm
                let baseline = renderer.metrics
                let heat = ProcessInfo.processInfo.thermalState.rawValue
                var issued = baseline.gpuSamples
                var cpu = [Double](), gpu = [Double](), latency = [Double](), start = [Double](), submitted = [Double]()
                var draws = 0, triangles = 0, controlCount = 0, minimumDraws = Int.max
                let begin = CACurrentMediaTime()
                func update(_ value: MetalFlightSnapshot) {
                    for time in value.completions(after: issued) {
                        gpu.append(time.gpu)
                        latency.append(time.frame)
                        start.append(1000 * (time.gpuStart - begin))
                        submitted.append(1000 * (time.began - begin))
                    }
                    issued = value.gpuSamples
                }
                let fromCamera = camera
                for n in 0..<length {
                    if n % 30 == 0 {
                        guard ProcessInfo.processInfo.thermalState != .critical, !Task.isCancelled else { throw LandscapeFailure.invalidFrame }
                    }
                    let which = n % depth, permit = slots[which]
                    try wait(permit)
                    update(renderer.metrics)
                    let entry = CACurrentMediaTime()
                    try autoreleasepool {
                        let t = n + (collecting ? warm : 0)
                        frame.reset = t == 0
                        frame.time = 1.07 + Double(t)/Double(hz)
                        frame.now = epoch + Double(t) * frame.delta
                        while camera * hz <= t * poseHz {
                            let sample = epoch + Double(camera) * 1000 / Double(poseHz)
                            let phi = Double(camera * (60 / poseHz)) * .pi / 139
                            let offset = SIMD3<Double>(24*sin(phi), 6*cos(phi), 12*sin(0.77*phi))
                            try renderer.scene.pose(time: sample-24, offset: offset, valid: true, now: sample)
                            camera += 1
                        }
                        if n % 3 == 0 && collecting {
                            let heading = sin(Double(n)/Double(length) * 2 * .pi) * 0.65
                            try renderer.scene.control(#"{"inspect":false,"angle":\#(heading)}"#)
                            controlCount += 1
                        }
                        renderer.completionProbe = { _ in permit.signal() }
                        guard let result = try renderer.render(frame, into: targets[which], began: entry),
                              result.draws > 0, result.triangles > 0 else { throw LandscapeFailure.invalidFrame }
                        draws += result.draws
                        triangles += result.triangles
                        minimumDraws = min(minimumDraws, result.draws)
                    }
                    cpu.append((CACurrentMediaTime()-entry)*1000)
                    seq += 1
                }
                for permit in slots { try wait(permit); permit.signal() }
                let end = CACurrentMediaTime()
                let stop = renderer.metrics
                update(stop)
                renderer.completionProbe = nil
                guard stop.failed == 0, stop.busy == 0, stop.inFlight == 0,
                      stop.submitted-baseline.submitted == length, stop.completed-baseline.completed == length,
                      stop.peakInFlight <= depth, gpu.count == length, stop.gpuSamples-baseline.gpuSamples == length,
                      Set(submitted).count == length, minimumDraws > 0, camera > fromCamera else { throw LandscapeFailure.invalidFrame }
                if collecting {
                    let heatAfter = ProcessInfo.processInfo.thermalState.rawValue
                    let row: [String:Any] = ["name":site,"complete":site,"since":end-begin,"count":length,"poses":camera-fromCamera,
                        "fps":Double(length)/(end-begin),"submitted":stop.submitted-baseline.submitted,"completed":stop.completed-baseline.completed,
                        "layout":panel == nil ? "duo" : "window","regions":frame.regions.count,"poseHz":poseHz,
                        "outputWidth":frame.outputWidth,"outputHeight":frame.outputHeight,
                        "width":frame.width,"height":frame.height,"ratio":ratio,"simulatedHz":hz,"maxDepth":depth,"peakDepth":stop.peakInFlight,
                        "controls":controlCount,"thermalStart":heat,"thermalEnd":heatAfter,"limit":limit,"triangles":triangles,"draws":draws,
                        "cpuTrace":cpu,"gpuTrace":gpu,"start":start,"began":submitted,"renderTrace":latency]
                    output.append(try JSONSerialization.data(withJSONObject:row,options:[.sortedKeys]))
                    output.append(10)
                }
            }
        }
        return output
    }
}
