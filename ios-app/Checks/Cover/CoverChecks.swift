import QuartzCore
import UIKit
import WebKit

@main
@MainActor
enum CoverChecks {
    private static let folded = CGRect(x: 0, y: 0, width: 466, height: 678)
    private static let unfolded = CGRect(x: 0, y: 0, width: 669, height: 951)
    private static let surface = DashboardSurface(browser: WKWebView(frame: .zero), showsScenes: true)
    private static var session = 0
    private static var failures = [String]()

    private static func send(_ operation: String, _ payload: String = "") {
        if operation == "open" { session += 1 }
        let message = LandscapeMessage(["action": "metal", "generation": session, "operation": operation, "payload": payload])
        surface.display.receive(message!)
    }

    private static func expect(alone: Bool, _ moment: String) {
        surface.layoutIfNeeded()
        let pictures = (surface.display.layer.sublayers ?? []).compactMap { $0 as? CAMetalLayer }
        let inFront = surface.subviews.last === surface.display
        if pictures.count != 1 || inFront != alone || pictures[0].isOpaque != alone {
            failures.append("\(moment): \(pictures.count) pictures, scene in front \(inFront), opaque \(pictures.map(\.isOpaque)), alone \(alone)")
        }
    }

    static func main() {
        precondition(surface.display.supported, "This Mac cannot draw the scenes")
        surface.frame = folded
        send("open")
        expect(alone: false, "a new scene waits behind the dashboard")
        send("cover", "true")
        expect(alone: false, "the page's controls lie over the scene")
        send("cover", "alone")
        expect(alone: true, "the controls have faded")
        surface.frame = unfolded
        expect(alone: true, "the phone is unfolded while the scene stands alone")
        surface.display.setActive(false)
        surface.display.setActive(true)
        expect(alone: true, "the app returns from the background to a scene that stands alone")
        send("cover", "true")
        surface.frame = folded
        expect(alone: false, "the phone is folded while the controls come back")
        send("cover", "alone")
        send("cover", "false")
        expect(alone: false, "the dashboard returns from a scene that stood alone")
        send("cover", "alone")
        send("open")
        expect(alone: false, "the next scene opens over one that stood alone")
        send("cover", "alone")
        expect(alone: true, "the next scene stands alone")
        send("stop")
        expect(alone: false, "a scene that stood alone is closed")
        guard failures.isEmpty else { fatalError(failures.joined(separator: "\n")) }
        print("Cover checks passed")
    }
}
