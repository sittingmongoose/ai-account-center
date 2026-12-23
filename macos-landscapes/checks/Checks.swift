import CryptoKit
import Foundation
import Metal
import QuartzCore
import simd

@main
enum Checks {
    static func main() throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1])
        try resources(root)
        try geometry()
        surface()
        try commands()
        try MainActor.assumeIsolated {
            try credits(root)
            menu()
            audience()
        }
        submissionBudget()
        cameraFormats()
        builtInWebcam()
        try tracking()
        webcam()
        lostFace()
        motion()
        frameProcessor()
        takeDurations()
        try rigidMotion()
        print("PASS Mac resources, layout, refresh, HDR, input, camera and shared pose")
        try Render.verify(root)
    }

    static func resources(_ root: URL) throws {
        func bytes(_ name: String) throws -> Data {
            let data = try Data(contentsOf: root.appendingPathComponent(name), options: .mappedIfSafe)
            precondition(!data.isEmpty, name)
            return data
        }
        let tour = try JSONSerialization.jsonObject(with: bytes("tour.json")) as! [String: Any]
        let samples = tour["samples"] as! [String: [String: Any]]
        precondition(samples.count == MacScene.order.count && MacScene.names.count == samples.count)
        precondition((tour["seconds"] as! Double) > 0)
        let studio = String(decoding: try bytes("Studio.html"), as: UTF8.self)
        let audio = String(decoding: try bytes("DuoSound.jsbundle"), as: UTF8.self)
        for place in MacScene.order {
            precondition(samples[place]?["chart"] != nil)
        }
        for file in MacScene.order.flatMap({ ["score-\($0).mp3", "field-\($0).mp3"] }) + ["touch.mp3"] {
            let digest = SHA256.hash(data: try bytes(file)).prefix(6).map { String(format: "%02x", $0) }.joined()
            let reel = "pkg/\(digest)/\(file)"
            precondition(studio.contains(reel) && audio.contains(reel), file)
        }
        for file in ["default.metallib", "AACStyles.json", "AACScenery.bin", "AACScenes.jsbundle", "THIRD-PARTY-NOTICES.txt"] {
            _ = try bytes(file)
        }
        let maps = try FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent("AACMaps").path)
        precondition(!maps.isEmpty)
        for map in maps where map.hasSuffix(".webp") { _ = try bytes("AACMaps/" + map) }
    }

    static func surface() {
        let layer = DisplaySurface.composedByTheSystem(on: MTLCreateSystemDefaultDevice())
        precondition(!layer.isOpaque, "an opaque layer covering the display gets one refresh less for each picture")
        precondition(layer.maximumDrawableCount == 3 && layer.pixelFormat == .rgba16Float && layer.framebufferOnly)
    }

    static func geometry() throws {
        let selection = LandscapeLooks.keys(["LANDSCAPE_LOOKS": "rim,margin,contactShading,contactShading,paneShadows,mirror,angle,evenTravel"])
        let looks = LandscapeLooks(selection)
        var stage: [String: Any] = ["mode": "duo", "mirror": false, "angle": 125]
        looks.apply(to: &stage, share: 0.55, even: selection.contains("evenTravel"))
        precondition(stage["reference"] as? String == "margin")
        precondition(stage["contactShading"] as? Bool == true && stage["paneShadows"] as? Bool == true)
        precondition(stage["mirror"] as? Bool == false && stage["angle"] as? Int == 125)
        precondition(stage["evenTravel"] as? Bool == true && stage["viewResponse"] == nil)
        precondition(looks.depthLooksOn.count == 2)
        var defaults: [String: Any] = ["mode": "duo"]
        LandscapeLooks(LandscapeLooks.keys([:])).apply(to: &defaults, share: 0.55, even: false)
        precondition(defaults["reference"] == nil && defaults["contactShading"] == nil && defaults["paneShadows"] == nil)
        precondition(defaults["viewResponse"] as? String == "window")
        for key in LandscapeLooks.allGlassLookKeys where !key.isEmpty {
            var settings: [String: Any] = [:]
            LandscapeLooks([key]).apply(to: &settings, share: nil, even: false)
            precondition(settings["reference"] as? String == key)
        }
        for key in LandscapeLooks.allDepthLookKeys {
            var settings: [String: Any] = [:]
            LandscapeLooks([key]).apply(to: &settings, share: nil, even: false)
            precondition(settings[key] as? Bool == true && settings["reference"] == nil)
        }
        let view = MacViewport(points: CGSize(width: 1710, height: 1112), millimeters: CGSize(width: 290.53, height: 188.93))
        let config = view.layout()["config"] as! [String: Any]
        precondition(config["window"] as? Bool == true && config["mode"] as? String == "flat")
        precondition(config["tabletop"] as? Bool == true)
        precondition(config["evenTravel"] == nil && config["viewResponse"] == nil && config["gentle"] as? Bool == true)
        precondition(config["headShare"] as? Double == MacViewport.headShare && (0...1).contains(MacViewport.headShare))
        for stage in ["duo", "flat"] {
            for instrument in [true, false] {
                for even in [true, false] {
                    var settings: [String: Any] = ["mode": stage, "instrument": instrument]
                    CameraMount.setTravel(in: &settings, share: 0.55, even: even)
                    precondition(settings["gentle"] as? Bool == !instrument && settings["headShare"] as? Double == 0.55)
                    precondition((settings["viewResponse"] as? String == "window") == (stage == "duo" && (instrument || !even)))
                    precondition((settings["evenTravel"] as? Bool) == (even && !instrument ? true : nil))
                    CameraMount.setTravel(in: &settings, share: nil, even: !even)
                    precondition(settings["gentle"] as? Bool == false && settings["headShare"] == nil)
                    precondition((settings["viewResponse"] as? String == "window") == (stage == "duo" && (instrument || even)))
                    precondition((settings["evenTravel"] as? Bool) == (even || instrument ? nil : true))
                }
            }
        }
        precondition(config["widthMm"] as? CGFloat == 290.53 && config["heightMm"] as? CGFloat == 188.93)
        precondition(config["eyeX"] as? Int == 0 && config["eyeY"] as? Int == 0 && config["eyeZ"] as? Int == 550)
        let size = view.layout()["size"] as! [String: CGFloat]
        precondition(size["width"] == 1710 && size["height"] == 1112 && size["top"] == 0 && size["bottom"] == 1112)
        let frames = MacControlFrames(bounds: CGRect(origin: .zero, size: view.points), top: 38, bottom: 8)
        let showing = view.layout(controls: frames)["size"] as! [String: CGFloat]
        precondition(showing["top"] == frames.title.maxY && showing["bottom"] == frames.bar.minY)
        precondition(showing["width"] == size["width"] && showing["height"] == size["height"])
        for width in [910, 1280, 1470, 1710] {
            let points = CGSize(width: width, height: Int((Double(width) * 1664 / 2560).rounded()))
            let panel = MacViewport(points: points, millimeters: view.millimeters, safeTop: 32, safeBottom: 8)
            let bounds = CGRect(origin: .zero, size: points)
            let hidden = panel.layout()["size"] as! [String: CGFloat]
            precondition(hidden["top"] == panel.safeTop && hidden["bottom"] == points.height - panel.safeBottom)
            for open in [true, false] {
                let controls = MacControlFrames(bounds: bounds, top: panel.safeTop, bottom: panel.safeBottom, soundOpen: open)
                let layout = panel.layout(controls: controls)
                let visible = layout["size"] as! [String: CGFloat]
                let settings = layout["config"] as! [String: Any]
                precondition(settings["widthMm"] as? CGFloat == view.millimeters.width)
                precondition(!controls.mixer.intersects(controls.title))
                precondition(controls.mixer.width == (open ? 612 : 124))
                for frame in [controls.title, controls.mixer, controls.bar] { precondition(bounds.contains(frame)) }
                precondition(visible["top"]! >= controls.mixer.maxY && visible["top"]! >= controls.title.maxY)
                precondition(visible["bottom"] == controls.bar.minY && visible["bottom"]! > visible["top"]!)
            }
        }
        precondition(MacViewport.refresh(maximum: 60, mode: 59.94) == 60)
        precondition(MacViewport.refresh(maximum: 120, mode: 0) == 120)
        precondition(MacViewport.refresh(maximum: 120, mode: 48) == 48)
        for peak in [48, 60, 120] {
            precondition(MacViewport.cadence(peak: peak, fast: true, nativeRate: false) == min(peak, 60))
            precondition(MacViewport.cadence(peak: peak, fast: true, nativeRate: true) == peak)
            precondition(MacViewport.cadence(peak: peak, fast: false, nativeRate: false) == 30)
        }
        precondition(!MacViewport.useHDR(potential: 2, reference: 0))
        precondition(MacViewport.useHDR(potential: 8, reference: 5))
        precondition(!MacViewport.useHDR(potential: 1, reference: 5))
        let parsed = try plan(view.layout(), resolution: .auto)
        precondition(parsed.hinge == nil && parsed.gap == 0 && parsed.tracking && parsed.fast)
        var highlight = DisplayHighlightLimit()
        highlight.update(available: 2, plan: parsed, delta: 100)
        precondition(highlight.target == 1 && highlight.value == 1)
        let extended = try plan(view.layout(), resolution: .native, hdr: true)
        highlight.update(available: 2, plan: extended, delta: 100)
        precondition(highlight.target > 1 && highlight.value > 1 && highlight.value <= 2)
        highlight.update(available: 1, plan: extended, delta: 100)
        precondition(highlight.target == 1 && highlight.value == 1)
    }

    static func plan(_ layout: [String: Any], resolution: DisplayPlan.Resolution, hdr: Bool = false) throws -> DisplayPlan {
        let text = String(decoding: try JSONSerialization.data(withJSONObject: layout), as: UTF8.self)
        let plan: [String: Any] = ["layout": text, "version": 1, "resolution": resolution.rawValue, "duration": 1500, "replay": 1,
                                  "fast": true, "live": true, "intro": true, "reduced": false, "effects": true,
                                  "cinematic": true, "hdr": hdr, "tracking": true, "intensity": 0.8, "dark": true]
        let data = try JSONSerialization.data(withJSONObject: plan)
        let message = LandscapeMessage(["action": "metal", "generation": 1, "operation": "plan",
                                        "payload": String(decoding: data, as: UTF8.self)])!
        precondition(message.plan?.layout == text && message.plan?.resolution == resolution)
        return message.plan!
    }

    static func commands() throws {
        precondition(!MacLaunch.benchmark([:]))
        precondition(!MacLaunch.benchmark(["LANDSCAPE_LIST": ""]))
        precondition(MacLaunch.benchmark(["LANDSCAPE_LIST": "ribbon,deck"]))
        precondition(MacLaunch.benchmark(["LANDSCAPE_CHECK_SONGS": "1"]))
        precondition(!MacLaunch.benchmark(["AAC_MAC_OUT": "metrics"]))
        precondition(MacLaunch.resolution([:]) == .auto)
        precondition(MacLaunch.resolution(["LANDSCAPE_POLICY": "native"]) == .native)
        precondition(MacLaunch.resolution(["LANDSCAPE_LAYOUT": "window"]) == .auto)
        precondition(MacLaunch.resolution(["LANDSCAPE_POLICY": "adaptiveTemporal"]) == .adaptiveTemporal)
        precondition(MacLaunch.resolution(["LANDSCAPE_POLICY": "auto"]) == .auto)
        precondition(MacLaunch.resolution(["LANDSCAPE_LIST": "ribbon,deck"]) == .auto)
        precondition(MacLaunch.resolution(["LANDSCAPE_LIST": "ribbon", "LANDSCAPE_POLICY": "native"]) == .native)
        let window = ["LANDSCAPE_LIST": "skyline,columns", "LANDSCAPE_LAYOUT": "window"]
        let reference = ["LANDSCAPE_LIST": "skyline,columns", "LANDSCAPE_LAYOUT": "duo"]
        precondition(MacLaunch.resolution(window) == .native && MacLaunch.benchmark(window))
        precondition(MacLaunch.usesPanel(window) && MacLaunch.usesPanel([:]))
        precondition(!MacLaunch.usesPanel(reference) && MacLaunch.resolution(reference) == .auto)
        let capacity = ["LANDSCAPE_LIST": "skyline", "LANDSCAPE_CAPACITY": "900"]
        precondition(MacLaunch.usesPanel(capacity) && MacLaunch.resolution(capacity) == .native)
        for layout in ["window", "duo"] {
            let selected = capacity.merging(["LANDSCAPE_LAYOUT": layout]) { _, value in value }
            precondition(MacLaunch.usesPanel(selected) == (layout == "window"))
        }
        precondition(MacLaunch.hdr(window, supported: true) && !MacLaunch.hdr(window, supported: false))
        precondition(MacLaunch.hdr(reference, supported: false) && !MacLaunch.hdr([:], supported: false))
        precondition(MacLaunch.closeUps([:], visits: 2) == [false, false])
        precondition(MacLaunch.closeUps(["LANDSCAPE_CLOSER": "1"], visits: 2) == [true, true])
        precondition(MacLaunch.closeUps(["LANDSCAPE_CLOSER": "1"], visits: 0) == [])
        precondition(MacLaunch.closeUps(["LANDSCAPE_CLOSER": "1,0,0,1"], visits: 4) == [true, false, false, true])
        for invalid in ["1,0", "1,0,0,1,0", "1,0,,1", "1,0,0,", "0,0,3,1"] {
            precondition(MacLaunch.closeUps(["LANDSCAPE_CLOSER": invalid], visits: 4) == nil)
        }
        for i in MacScene.order.indices { precondition(MacAction.key(String(i + 1)) == .scene(i)) }
        precondition(MacAction.key("9") == nil && MacAction.key("0") == nil)
        precondition(MacAction.key("q") == nil && MacAction.key("w") == nil)
        precondition(MacAction.key("F") == .camera && MacAction.key("F", repeating: true) == nil)
        precondition(MacAction.key("d", repeating: true) == .rotate(0.08))
        precondition(MacAction.key("h") == .controls && MacAction.key("\u{1b}") == .quit)
        precondition(MacAction.key(" ") == .detail && MacAction.key("t") == .tour)
        precondition(MacAction.key("\r") == .detail && MacAction.key("\r", mixerFocused: true) == nil)
        precondition(MacAction.key(" ", mixerFocused: true) == nil && MacAction.key("h", mixerFocused: true) == .controls)
        precondition(MacScene.step(from: 0, by: -1) == 7 && MacScene.step(from: 7, by: 1) == 0)
        let pane = CGRect(x: 20, y: 10, width: 400, height: 200)
        precondition(MacViewport.pane(in: pane, emulating: nil) == pane)
        let portrait = MacViewport.pane(in: pane, emulating: CGSize(width: 600, height: 1200))
        precondition(portrait == CGRect(x: 170, y: 10, width: 100, height: 200))
        precondition(MacViewport.normalized(CGPoint(x: 19, y: 10), in: pane) == nil)
        precondition(MacViewport.normalized(CGPoint(x: 20, y: 10), in: pane) == .zero)
        precondition(MacViewport.normalized(.zero, in: .zero) == nil)
        var press = MacPress(origin: CGPoint(x: 220, y: 60), time: 15, id: 1)
        precondition(press.turn(to: CGPoint(x: 223, y: 60), width: 400) == nil)
        let data = try JSONSerialization.data(withJSONObject: press.payload(in: pane)!)
        for operation in ["press", "point"] {
            let command = LandscapeMessage(["action": "metal", "generation": 1, "operation": operation,
                                            "payload": String(decoding: data, as: UTF8.self)])!
            precondition(command.point?.x == 0.5 && command.point?.y == 0.25 && command.point?.pressedAt == 15)
        }
        precondition(press.turn(to: CGPoint(x: 320, y: 60), width: 400) == 1.2)
        precondition(press.payload(in: pane) == nil)
    }

    static func tracking() throws {
        var camera = CameraIntent()
        let stale = camera.request()
        camera.cancel()
        let current = camera.request()
        precondition(!camera.answer(stale, allowed: true) && !camera.granted)
        precondition(camera.answer(current, allowed: false) && !camera.granted)
        let accepted = camera.request()
        precondition(camera.answer(accepted, allowed: true) && camera.granted)
        precondition(!camera.shouldStart(active: false, tracking: false))
        precondition(camera.shouldStart(active: true, tracking: false))
        precondition(!camera.shouldStart(active: true, tracking: true))
        precondition(!camera.answer(accepted, allowed: false) && camera.granted)
        precondition(!camera.shouldStart(active: false, tracking: true))
        precondition(camera.shouldStart(active: true, tracking: false))
        let renewed = camera.request()
        precondition(!camera.shouldStart(active: true, tracking: false))
        precondition(camera.answer(renewed, allowed: true))
        precondition(!camera.shouldStart(active: false, tracking: false))
        precondition(camera.shouldStart(active: true, tracking: false))
        camera.cancel()
        precondition(!camera.granted)
        precondition(!camera.shouldStart(active: true, tracking: false))
        let canceled = camera.request()
        precondition(camera.answer(canceled, allowed: true))
        precondition(!camera.shouldStart(active: false, tracking: false))
        camera.cancel()
        precondition(!camera.answer(canceled, allowed: true))
        precondition(!camera.shouldStart(active: true, tracking: false))
        var pose = EyePose()
        let mount = CameraMount(["mode": "flat", "auto": true])
        func face(_ x: Double, _ y: Double, _ span: Double) -> MacFace {
            MacFace(CGPoint(x: x - span / 2, y: y), CGPoint(x: x + span / 2, y: y), width: 1280, height: 720)!
        }
        precondition(MacFace(.zero, .zero, width: 1280, height: 720) == nil)
        let seated = face(640, 360, 100)
        precondition(seated.delta(&pose, mount: mount, time: 1) == nil)
        for i in 1...30 { _ = seated.delta(&pose, mount: mount, time: 1 + Double(i) / 30) }
        let neutral = seated.delta(&pose, mount: mount, time: 2.1)!
        precondition(simd_length(neutral) < 0.01)
        let right = face(590, 390, 100).delta(&pose, mount: mount, time: 2.2)!
        precondition(abs(right.x - 31.5) < 0.01 && abs(right.y - 18.9) < 0.01 && abs(right.z) < 0.01)
        let near = face(640, 360, 120).delta(&pose, mount: mount, time: 2.3)!
        let far = face(640, 360, 80).delta(&pose, mount: mount, time: 2.4)!
        precondition(near.z < 0 && far.z > 0)
        let left = face(690, 330, 100).delta(&pose, mount: mount, time: 2.5)!
        precondition(simd_length(right + left) < 0.01)
        let rotated = MacFace(CGPoint(x: 680, y: 390), CGPoint(x: 600, y: 330), width: 1280, height: 720)!
        precondition(simd_length(rotated.delta(&pose, mount: mount, time: 2.6)!) < 0.01)
        for yaw: Float in [-.pi / 6, .pi / 6] {
            let projected = CGFloat(cos(yaw)) * 50
            let turned = MacFace(CGPoint(x: 640 + projected, y: 360), CGPoint(x: 640 - projected, y: 360),
                                 width: 1280, height: 720, yaw: yaw)!
            precondition(simd_length(turned.delta(&pose, mount: mount, time: 2.7)!) < 0.01)
        }
        precondition(MacFace(CGPoint(x: 100, y: 200), CGPoint(x: 200, y: 200), width: 1280, height: 720, yaw: .nan) == nil)
        let second = face(380, 320, 120)
        precondition(MacFace.viewer(in: [], following: seated) == nil)
        for people in [[seated, second], [second, seated]] {
            precondition(MacFace.viewer(in: people, following: nil)?.center == second.center)
            precondition(MacFace.viewer(in: people, following: seated)?.center == seated.center)
        }
        pose = EyePose()
        precondition(second.delta(&pose, mount: mount, time: 3) == nil)
        for i in 1...30 { _ = second.delta(&pose, mount: mount, time: 3 + Double(i) / 30) }
        precondition(simd_length(second.delta(&pose, mount: mount, time: 4.1)!) < 0.01)
        let returned = seated.delta(&pose, mount: mount, time: 4.2)!
        precondition(returned.x < 0 && returned.y > 0 && returned.z > 0)
    }
}
