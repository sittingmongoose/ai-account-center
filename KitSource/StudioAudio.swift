import AVFoundation
import Foundation
import QuartzCore
import WebKit

@MainActor
final class StudioAudio {
    typealias Message = [String: Any]
    private weak var owner: DemoController?
    private let backend: String
    private let preset: String
    private let tracing: Bool
    private let cacheBudget: Int
    private let cacheRestore: Bool
    private let hint: String
    private var current: String
    private var player: NativeSound?
    private var settings = [String: Bool]()
    private var lastPlace = Message()
    private var revision = -1
    private var activations = 0
    private var webSends = 0
    private var webReplies = 0
    private var webFailures = 0
    private var webRoundTrip = 0.0
    private var webWorst = 0.0
    private var webLast = 0.0
    private var webSync = 0.0
    private var webTime = Message()

    init(_ owner: DemoController) {
        self.owner = owner
        let choice = owner.config["LANDSCAPE_AUDIO"] ?? "native"
        let mix = owner.config["LANDSCAPE_AUDIO_MIX"] ?? "full"
        backend = ["native", "reopen"].contains(choice) ? choice : "web"
        current = backend
        tracing = owner.config["LANDSCAPE_AUDIO_TRACE"] == "1"
        cacheBudget = max(0, min(180, Int(owner.config["LANDSCAPE_PCM_MB"] ?? "") ?? 0)) * 1024 * 1024
        cacheRestore = LandscapeK5.launch.enabled("WEBCACHE")
        let latency = owner.config["LANDSCAPE_AUDIO_HINT"] ?? "interactive"
        hint = ["balanced", "playback"].contains(latency) ? latency : "interactive"
        preset = ["suspended", "idle", "music", "ambience", "sounds", "full"].contains(mix) ? mix : "full"
    }

    func configure(_ configuration: WKWebViewConfiguration) {
        let script = "window.duoTrial={backend:'\(backend)',mix:'\(preset)',hint:'\(hint)',trace:\(tracing),limit:\(cacheBudget),cache:\(cacheRestore)};"
        configuration.userContentController.addUserScript(WKUserScript(source: script, injectionTime: .atDocumentStart,
                                                                       forMainFrameOnly: true))
    }

    func accept(_ event: Message) -> Bool {
        guard let owner else { return true }
        if let record = event["webSound"] as? Message {
            owner.log(["webSound": record])
            return true
        }
        if event["nativeCue"] != nil || event["cancelGestures"] != nil {
            guard owner.active, !owner.aligning, owner.soundOn, owner.soundReady,
                  event["channel"] as? Int == owner.handChannel, event["revision"] as? Int == revision,
                  event["version"] as? Int == owner.version, event["replay"] as? Int == owner.replay else { return true }
            if let name = event["nativeCue"] as? String {
                player?.send(["cue": name, "direction": event["direction"] as? Int ?? 1])
            } else { player?.send(["cancelGestures": true]) }
            return true
        }
        guard let path = event["backend"] as? String, let stamp = event["revision"] as? Int,
              let enabled = event["enabled"] as? Bool else { return false }
        guard stamp >= revision else { return true }
        if path == "web" {
            stop()
            current = "web"
            revision = stamp
            return false
        }
        guard path == backend, current == backend else { return true }
        if !enabled {
            revision = stamp
            stop()
            return false
        }
        guard owner.active, !owner.aligning, owner.soundReady, stamp > revision else { return false }
        revision = stamp
        settings = ["music": event["music"] as? Bool == true, "ambience": event["ambience"] as? Bool == true,
                    "sounds": event["taps"] as? Bool == true]
        guard settings.values.contains(true) || event["idle"] as? Bool == true else {
            stop()
            return false
        }
        if let player { player.send(["mix": settings]) }
        else { start(lastPlace) }
        return false
    }

    private func start(_ packet: Message) {
        guard let owner, owner.active, !owner.aligning else { return }
        let began = CACurrentMediaTime()
        do {
            let next = try NativeSound(report: { [weak self] data in
                self?.owner?.log(["nativeSound": data])
            }, failure: { [weak self] reason, channel in
                self?.failed(reason, channel)
            })
            player = next
            try next.start(config: owner.config, suspended: preset == "suspended" && !settings.values.contains(true))
            activations += 1
            owner.log(["nativeActivationMS": (CACurrentMediaTime() - began) * 1000, "backend": current])
            var initial = packet
            initial["mix"] = settings
            next.send(initial, triggered: began)
        } catch {
            owner.log(["nativeStartError": (error as NSError).code])
            failed("startup", nil)
        }
    }

    private func failed(_ reason: String, _ channel: String?) {
        guard let owner else { return }
        let retryNative = ["route", "interruption", "configuration", "reset", "lost"].contains(reason)
        var event: Message = ["revision": revision, "fallback": !retryNative, "reason": reason]
        if let channel {
            settings[channel] = false
            event["channel"] = channel
        }
        if channel != nil && settings.values.contains(true) {
            player?.send(["mix": settings])
        } else { stop() }
        owner.log(["nativeFailure": event])
        owner.soundKit?.callAsyncJavaScript("window.duoFailure(packet)", arguments: ["packet": event],
                                             in: nil, in: .page, completionHandler: nil)
    }

    private func stop() {
        player?.stop()
        player = nil
    }

    func reset() {
        stop()
        revision = -1
        current = backend
        lastPlace.removeAll()
    }

    func forward(_ packet: Message) -> Bool {
        if packet["pause"] as? Bool == true {
            stop()
            lastPlace.removeAll()
            return false
        }
        var triggered: Double?
        if let place = packet["place"] as? String {
            let change = lastPlace["place"] as? String != place
            lastPlace = packet
            lastPlace.removeValue(forKey: "cue")
            if current == "reopen", change, let player {
                let began = CACurrentMediaTime()
                triggered = began
                do {
                    try player.reopen()
                    activations += 1
                    owner?.log(["nativeReopenMS": (CACurrentMediaTime() - began) * 1000])
                } catch {
                    owner?.log(["nativeReopenError": (error as NSError).code])
                    failed("reopen", nil)
                    return false
                }
            }
        }
        if let focus = packet["focus"] as? Bool { lastPlace["inspect"] = focus }
        if packet["hand"] == nil && packet["resetHands"] == nil { player?.send(packet, triggered: triggered) }
        guard packet["audioClock"] != nil else { return false }
        if current != "web" { return true }
        guard tracing else { return false }
        guard let kit = owner?.soundKit else { return true }
        let began = CACurrentMediaTime()
        let stamp = packet["soundPresented"] as? Double ?? 0
        webSends += 1
        kit.callAsyncJavaScript("window.landscapeSound(packet); return window.duoTiming()", arguments: ["packet": packet],
                                in: nil, in: .page) { [weak self] result in
            guard let self else { return }
            guard case .success(let timing) = result else { self.webFailures += 1; return }
            self.webTime = timing as? Message ?? [:]
            let now = CACurrentMediaTime()
            let elapsed = (now - began) * 1000
            self.webRoundTrip += elapsed
            self.webWorst = max(self.webWorst, elapsed)
            self.webReplies += 1
            self.webLast = stamp
            self.webSync = stamp > 0 ? (now - stamp) * 1000 : 0
        }
        return true
    }

    func metrics() -> Message {
        var result: Message = ["backend": current, "requestedBackend": backend, "preset": preset,
                               "nativeActivations": activations, "trace": tracing, "webHint": hint,
                               "k5WebCache": cacheRestore]
        if let player { result["native"] = player.metrics() }
        if current == "web", owner?.soundOn == true {
            let session = AVAudioSession.sharedInstance()
            result["appSession"] = ["rate": session.sampleRate, "period": session.ioBufferDuration,
                                    "outputs": session.currentRoute.outputs.map { $0.portType.rawValue }]
            if tracing {
                result["webBridge"] = ["sent": webSends, "replies": webReplies, "failures": webFailures,
                                       "roundTripMS": webRoundTrip, "worstMS": webWorst,
                                       "lastPresented": webLast, "lastPresentToReplyMS": webSync, "outputClock": webTime]
            }
        }
        webSends = 0
        webReplies = 0
        webFailures = 0
        webRoundTrip = 0
        webWorst = 0
        return result
    }
}

extension StudioHandler: WKNavigationDelegate {
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard let owner, owner.soundKit === webView else { return }
        owner.soundReady = false
        owner.studioAudio.reset()
        owner.muteStudio()
        owner.plan()
        owner.log(["soundProcessEnded": true])
        _ = webView.load(URLRequest(url: RecordShelf.home))
    }
}
