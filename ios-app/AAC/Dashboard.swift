import SwiftUI
import WebKit
import ARKit
import AVFoundation
import Network

enum DashboardPrompt: Identifiable {
    case camera(TrackingRequest)
    case external(URL)
    case notice(String)

    var id: String {
        switch self {
        case .camera(let request): request.id.uuidString
        case .external: "external"
        case .notice: "notice"
        }
    }
}

struct DashboardWindow: Identifiable {
    let id = UUID()
    let address: URL
}

@MainActor
private final class CalibratedBrowser: WKWebView {
    var layoutChanged: (() -> Void)?
    private var previous: CGRect?
    private weak var previousScreen: UIScreen?

    override func didMoveToWindow() {
        super.didMoveToWindow()
        previous = nil
        layoutChanged?()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let screen = window?.windowScene?.screen else { return }
        let rectangle = convert(bounds, to: screen.coordinateSpace)
        if rectangle != previous || previousScreen !== screen {
            previousScreen = screen
            previous = rectangle
            layoutChanged?()
        }
    }
}

@MainActor
final class Dashboard: NSObject, ObservableObject {
    static let handler = "aacHologram"
    let origin: DashboardOrigin
    let opened: DashboardWindow?
    @Published var prompt: DashboardPrompt?
    @Published var window: DashboardWindow?
    @Published private(set) var loading = true
    @Published private(set) var failure: String?
    @Published private(set) var cameraOn = false {
        didSet { if cameraOn != oldValue { UIApplication.shared.isIdleTimerDisabled = cameraOn } }
    }
    @Published private(set) var sceneCovers = false
    @Published private(set) var layout = PageLayout.awaited

    private weak var browser: WKWebView?
    private weak var metal: DisplayView?
    private var noticeCompletion: (() -> Void)?
    private var committed = false
    private var active = false
    private var recovery = PageRecovery<NWPath>()
    private var displaySession = DisplaySession()
    private var display: HologramDisplay?
    private var session = TrackingSession()
    private var permissionPending: TrackingRequest?
    private var tracker: FaceTracker?
    private var hingeAngle: Double?
    private var measuredMount = false
    private var opticalAngle: Double? { measuredMount ? hingeAngle.map(DuoGlass.opticalOpening) : hingeAngle }
    private var frame: WKFrameInfo?
    private var pendingPose: UUID?
    private var poseFeedback = PoseFeedback()
    private var pendingControl = false
    private var cameraMount = CameraMount()
    private var gestures = false
    private var revision = 0
    private var visit = 0
    private let cameraAllowed: Binding<Bool>
    private let whenLeft: () -> Void

    init(origin: DashboardOrigin, opened: DashboardWindow?, cameraAllowed: Binding<Bool>, whenLeft: @escaping () -> Void) {
        self.origin = origin
        self.opened = opened
        self.cameraAllowed = cameraAllowed
        self.whenLeft = whenLeft
        super.init()
        for change in [UIAccessibility.voiceOverStatusDidChangeNotification, UIAccessibility.switchControlStatusDidChangeNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(assistanceChanged), name: change, object: nil)
        }
    }

    @objc private func assistanceChanged() {
        deliverHinge()
    }

    func makeBrowser() -> DashboardSurface {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = DashboardData.store(for: origin)
        if opened == nil { configuration.userContentController.add(self, name: Self.handler) }
        let view = CalibratedBrowser(frame: .zero, configuration: configuration)
        view.layoutChanged = { [weak self] in
            guard let self, self.active, self.trusted else { return }
            self.deliverHinge()
            self.display?.updateScreen()
        }
        view.navigationDelegate = self
        view.uiDelegate = self
        view.allowsBackForwardNavigationGestures = true
        view.scrollView.contentInsetAdjustmentBehavior = .never
        browser = view
        let surface = DashboardSurface(browser: view, showsScenes: opened == nil)
        metal = surface.display
        surface.display.emit = { [weak self] detail in
            guard let self, self.trusted, let browser = self.browser else { return }
            browser.callAsyncJavaScript("""
                if (window === window.top && location.origin === address && window.aacMetalSession === detail.generation) {
                    window.dispatchEvent(new CustomEvent('aac-metal', {detail}));
                }
                """, arguments: ["address": self.origin.address, "detail": detail],
                in: nil, in: .page, completionHandler: nil)
        }
        surface.sceneFillsTheGlass = { [weak self] in self?.sceneCovers = $0 }
        surface.display.setActive(active)
        view.addInteraction(UIHingeInteraction { [weak self] _, update in
            self?.hingeAngle = update.hinge.flatMap { hinge in
                guard hinge.status != .unknown, hinge.angle.isFinite else { return nil }
                return Double(hinge.angle) * 180 / .pi
            }
            self?.deliverHinge()
        })
        load(start)
        return surface
    }

    private var start: URL { opened?.address ?? origin.url }

    private func load(_ address: URL) {
        browser?.load(URLRequest(url: address))
    }

    func reload() {
        connect()
        load(start)
    }

    private func reopen() {
        connect()
        let page = browser?.backForwardList.currentItem?.url
        load(page.flatMap { origin.matches($0) ? $0 : nil } ?? start)
    }

    private func connect() {
        shutdown()
        failure = nil
        loading = true
    }

    func leave() {
        shutdown()
        whenLeft()
    }

    func finishNotice() {
        let completion = noticeCompletion
        noticeCompletion = nil
        completion?()
    }

    func shutdown() {
        committed = false
        metal?.shutdown()
        display?.pause()
        display = nil
        stopCamera()
        finishNotice()
        prompt = nil
    }

    func phaseChanged(_ phase: ScenePhase) {
        active = phase == .active
        metal?.setActive(active)
        if active { display?.resume() } else { display?.pause() }
        if active {
            if let request = permissionPending, AVCaptureDevice.authorizationStatus(for: .video) == .authorized {
                startIfReady(request)
            }
            deliverHinge()
        } else if phase == .background || permissionPending == nil {
            end(status: "suspended")
        }
        if recovery.reopensAfter(active: active) { reopen() }
    }

    func followNetwork() async {
        for await path in NWPathMonitor() where recovery.reopensAfter(network: path.status == .satisfied ? path : nil) {
            reopen()
        }
    }

    private var trusted: Bool {
        committed && failure == nil && origin.matches(browser?.url)
    }

    private func trustedFrame(_ source: WKFrameInfo) -> Bool {
        let security = source.securityOrigin
        return source.isMainFrame && source.webView === browser
            && origin.matches(scheme: security.protocol, host: security.host, port: security.port)
    }

    private func deliverHinge() {
        guard trusted, active, let view = browser, let screen = view.window?.windowScene?.screen else { return }
        let glass = hingeAngle == nil ? nil : DuoGlass(in: view)
        measuredMount = glass?.cameraOnTop == true
        let opening = opticalAngle
        tracker?.updateHinge(opening)
        var detail = screen.displayHeadroom.detail
        detail["angleDegrees"] = opening.map { $0 as Any } ?? NSNull()
        if measuredMount, let hingeAngle {
            detail["sensorDegrees"] = hingeAngle
            detail["halfBendMm"] = DuoGlass.halfBendMillimeters
        }
        detail["maximumFramesPerSecond"] = screen.maximumFramesPerSecond
        detail["nativeScale"] = screen.nativeScale
        detail["metal"] = metal?.supported == true ? 1 : 0
        detail["assistive"] = UIAccessibility.isVoiceOverRunning || UIAccessibility.isSwitchControlRunning
        if hingeAngle != nil {
            let full = screen.bounds
            let rect = view.convert(view.bounds, to: screen.coordinateSpace)
            if full.width < full.height, abs(rect.width - full.width) <= 1, rect.height > 0 {
                detail["heightFraction"] = rect.height / full.height
                detail["crease"] = ((glass?.crease ?? full.midY) - rect.minY) / rect.height
                detail["aspect"] = rect.width / rect.height
            }
        }
        view.callAsyncJavaScript("""
            if (window === window.top && location.origin === address) {
                window.aacNativeHinge = detail;
                window.dispatchEvent(new CustomEvent('aac-native-hinge', {detail}));
            }
            """, arguments: ["address": origin.address, "detail": detail],
            in: nil, in: .page, completionHandler: nil)
    }

    private func send(_ fields: [String: Any], pose: Bool = false, continuous: Bool = false) {
        guard trusted, let browser, let request = session.request, let frame else { return }
        if continuous {
            guard !pendingControl else { return }
            pendingControl = true
        }
        if pose {
            guard pendingPose == nil else { return }
            pendingPose = request.id
        }
        var detail = fields
        detail["generation"] = request.generation
        detail["revision"] = revision
        browser.callAsyncJavaScript("""
            if (window === window.top && location.origin === address) {
                window.dispatchEvent(new CustomEvent('aac-native-pose', {detail}));
            }
            """, arguments: ["address": origin.address, "detail": detail],
            in: frame, in: .page) { [weak self] result in
                guard let self else { return }
                if continuous { self.pendingControl = false }
                guard self.session.request == request else { return }
                if pose { self.pendingPose = nil }
                if case .failure = result { self.end() }
            }
    }

    func stopCamera() {
        end(status: "stopped")
    }

    private func end(status: String? = nil, error: String? = nil) {
        if let error { send(["error": error]) }
        else if let status { send(["status": status]) }
        metal?.recenter()
        session.stop()
        permissionPending = nil
        pendingPose = nil
        poseFeedback = PoseFeedback()
        gestures = false
        frame = nil
        if case .camera = prompt { prompt = nil }
        tracker?.stop()
        tracker = nil
        cameraOn = false
    }

    private func requestTracking(_ command: TrackingCommand, from source: WKFrameInfo) {
        let generation = command.generation
        if let current = session.request {
            guard current.generation < generation else { return }
            stopCamera()
        }
        guard let request = session.begin(generation) else { return }
        frame = source
        cameraMount = command.mount
        gestures = command.gestures
        revision = command.revision
        guard active else { return end(status: "suspended") }
        guard ARFaceTrackingConfiguration.isSupported else {
            return end(error: "Face tracking is unavailable on this device. Use manual controls.")
        }
        guard prompt == nil else { return end(error: "Close the open dialog and try again.") }
        send(["status": "starting"])
        if cameraAllowed.wrappedValue { allow(request) }
        else { prompt = .camera(request) }
    }

    func cancel(_ request: TrackingRequest) {
        guard session.request == request else { return }
        end(error: "Camera access canceled. You can still use manual controls.")
    }

    func allow(_ request: TrackingRequest) {
        guard session.request == request, active, trusted else { return }
        cameraAllowed.wrappedValue = true
        permissionPending = request
        Task { [weak self] in
            guard self?.permissionPending == request else { return }
            let granted = await AVCaptureDevice.requestAccess(for: .video)
            guard let self, self.permissionPending == request else { return }
            if granted {
                self.startIfReady(request)
            } else {
                self.end(error: "Allow camera access in Settings to enable face tracking.")
            }
        }
    }

    private func startIfReady(_ request: TrackingRequest) {
        guard permissionPending == request, session.request == request, active, trusted,
              let browser, browser.window != nil else { return }
        permissionPending = nil
        let tracker = FaceTracker()
        tracker.mount = cameraMount
        tracker.updateHinge(opticalAngle)
        self.tracker = tracker
        cameraOn = true
        tracker.start(in: browser, gestures: gestures) { [weak self] sample, capture in
            guard let self, self.session.request == request, self.active else { return }
            guard self.trusted, self.browser?.window != nil else { return self.end() }
            let arrival = CACurrentMediaTime()
            self.metal?.pose(sample, capture: capture, arrival: arrival)
            let milliseconds = max(0, arrival - capture) * 1000
            guard self.pendingPose == nil,
                  self.poseFeedback.shouldSend(valid: sample != nil, at: arrival, age: milliseconds,
                                               statusOnly: self.metal?.poseStatusOnly == true) else { return }
            let delta = sample ?? .zero
            self.send(["valid": sample != nil, "x": delta.x, "y": delta.y, "z": delta.z,
                       "ageMs": milliseconds, "sentAt": Date().timeIntervalSince1970 * 1000], pose: true)
        } handEvent: { [weak self] event, milliseconds, capture in
            guard let self, self.session.request == request, self.active, self.gestures else { return }
            guard self.trusted, self.browser?.window != nil else { return self.end() }
            var detail: [String: Any] = ["ageMs": milliseconds, "sentAt": Date().timeIntervalSince1970 * 1000, "capturedAt": capture * 1000]
            switch event {
            case .gesture(let action):
                detail["gesture"] = action.rawValue
            case .control(let sample):
                detail["gesture"] = sample.kind.rawValue
                detail["x"] = sample.position.x
                detail["y"] = sample.position.y
                if let span = sample.span { detail["span"] = span }
                return self.send(detail, continuous: sample.kind != .tap)
            case .unavailable:
                self.gestures = false
                detail["gestureError"] = "Hand gestures are unavailable. Use the touch controls or turn gestures on again."
            }
            self.send(detail)
        } failed: { [weak self] message in
            guard let self, self.session.request == request else { return }
            self.end(error: message)
        }
        send(["status": "centering"])
    }
}

extension Dashboard: WKScriptMessageHandler {
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.name == Self.handler, message.webView === browser, trusted, trustedFrame(message.frameInfo) else { return }
        if PageControl(message: message.body) == .address { return leave() }
        if let command = LandscapeMessage(message.body) {
            metal?.receive(command)
            return
        }
        if let command = DisplayCommand(message.body) {
            guard displaySession.accept(command) else { return }
            display?.pause()
            display = command.active
                ? HologramDisplay(command: command, frame: message.frameInfo, origin: origin)
                : nil
            if active { display?.resume() }
            return
        }
        guard let command = TrackingCommand(message.body) else { return }
        switch command.action {
        case .start:
            requestTracking(command, from: message.frameInfo)
        case .stop:
            if session.request?.generation == command.generation { stopCamera() }
        case .recenter:
            guard session.request?.generation == command.generation, command.revision > revision else { return }
            revision = command.revision
            poseFeedback = PoseFeedback()
            gestures = command.gestures
            if command.handsOnly {
                tracker?.configureHands(gestures)
                return
            }
            cameraMount = command.mount
            tracker?.mount = cameraMount
            if command.viewpointOnly { return }
            metal?.recenter()
            tracker?.recenter(gestures: gestures, registerHeight: cameraMount.measuredEye, centerSide: command.centerSide)
            send(["status": "centering"])
        }
    }
}

extension Dashboard: WKNavigationDelegate {
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let url = action.request.url else { return .cancel }
        if action.targetFrame != nil, origin.matches(url) { return .allow }
        if trusted, action.targetFrame == nil || action.navigationType == .linkActivated {
            openWindow(url, askedBy: action.sourceFrame)
        } else if action.targetFrame?.isMainFrame == true {
            fail("The server opened a different address. Check the dashboard address and any redirects.")
        }
        return .cancel
    }

    private func openWindow(_ url: URL, askedBy source: WKFrameInfo) {
        guard trusted, source.isMainFrame, source.webView === browser, prompt == nil, window == nil else { return }
        switch LinkDestination(url, from: origin) {
        case .dashboard: window = DashboardWindow(address: url)
        case .browser: prompt = .external(url)
        case .nowhere: prompt = .notice("The app can’t open this link: \(url.absoluteString)")
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        guard origin.matches(response.response.url) else {
            if response.isForMainFrame { fail("This address redirected outside your dashboard.") }
            return .cancel
        }
        return .allow
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        connect()
        recovery.started()
    }

    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        guard origin.matches(webView.url) else { return fail("Check the dashboard address.") }
        displaySession = DisplaySession()
        session = TrackingSession()
        committed = true
        deliverHinge()
        visit += 1
        askForLayout(visit: visit)
    }

    private func askForLayout(visit: Int) {
        browser?.callAsyncJavaScript(PageControl.question, in: nil, in: .defaultClient) { [weak self] answer in
            guard let self, self.visit == visit, self.failure == nil else { return }
            self.layout = PageLayout(offering: PageControl.offered(try? answer.get()))
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loading = false
        deliverHinge()
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        navigationFailed(error)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        navigationFailed(error)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard failure == nil else { return }
        follow(recovery.closed(), "The dashboard closed unexpectedly. Reload to reconnect.")
    }

    private func navigationFailed(_ error: Error) {
        guard failure == nil, (error as? URLError)?.code != .cancelled else { return }
        follow(recovery.unreachable(), error.localizedDescription)
    }

    private func follow(_ step: PageRecovery<NWPath>.Step, _ message: String) {
        switch step {
        case .wait: connect()
        case .reopen: reopen()
        case .show: show(message)
        }
    }

    private func fail(_ message: String) {
        recovery.refused()
        show(message)
    }

    private func show(_ message: String) {
        shutdown()
        loading = false
        failure = message
    }
}

extension Dashboard: WKUIDelegate {
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if let url = action.request.url { openWindow(url, askedBy: action.sourceFrame) }
        return nil
    }

    func webView(_ webView: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin,
                 initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision {
        .deny
    }

    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping @MainActor () -> Void) {
        guard trusted, trustedFrame(frame), prompt == nil else { return completionHandler() }
        noticeCompletion = completionHandler
        prompt = .notice(message)
    }
}
