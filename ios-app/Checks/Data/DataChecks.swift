import WebKit

@MainActor
final class Visit: NSObject, WKNavigationDelegate {
    let origin: DashboardOrigin
    let browser: WKWebView
    private var loaded: CheckedContinuation<Void, any Error>?

    init(_ address: String) async throws {
        origin = try DashboardOrigin(address)
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = DashboardData.store(for: origin)
        browser = WKWebView(frame: .init(x: 0, y: 0, width: 40, height: 40), configuration: configuration)
        super.init()
        browser.navigationDelegate = self
        try await withCheckedThrowingContinuation {
            loaded = $0
            browser.loadHTMLString("<!doctype html>", baseURL: origin.url)
        }
    }

    func signIn() async throws {
        let session = HTTPCookie(properties: [
            .name: "connect.sid", .value: origin.address, .domain: "dashboard.example", .path: "/",
            .secure: "TRUE", .init("HttpOnly"): "TRUE", .expires: Date.now.addingTimeInterval(3600),
        ])!
        await browser.configuration.websiteDataStore.httpCookieStore.setCookie(session)
        _ = try await browser.callAsyncJavaScript("localStorage.setItem('mark', mark)",
            arguments: ["mark": origin.address], contentWorld: .page)
    }

    func expect(signedIn: Bool, _ meaning: String) async throws {
        let sessions = await browser.configuration.websiteDataStore.httpCookieStore.allCookies().map(\.value)
        let mark = try await browser.callAsyncJavaScript("return localStorage.getItem('mark') ?? ''", contentWorld: .page)
        let found = sessions + [mark as? String ?? ""].filter { !$0.isEmpty }
        precondition(found == (signedIn ? [origin.address, origin.address] : []), "\(meaning): \(found)")
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loaded?.resume()
        loaded = nil
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) {
        loaded?.resume(throwing: error)
        loaded = nil
    }
}

@main
@MainActor
struct DataChecks {
    static let first = "https://dashboard.example"
    static let second = "https://dashboard.example:8443"

    static func main() {
        let step = CommandLine.arguments.dropFirst().first
        Task {
            switch step {
            case "sign-in": try! await signIn()
            case "restart": try! await restart()
            case "after": try! await after()
            default: preconditionFailure("Choose sign-in, restart or after")
            }
            print("Dashboard data", step!, "passed")
            exit(0)
        }
        RunLoop.main.run()
    }

    static func signIn() async throws {
        await DashboardData.keepOnly(nil)
        let visit = try await Visit(first)
        try await visit.expect(signedIn: false, "A new address starts empty")
        try await visit.signIn()
        try await visit.expect(signedIn: true, "The sign-in is there")
    }

    static func restart() async throws {
        await DashboardData.keepOnly(try DashboardOrigin(first))
        let open = try await Visit(first)
        try await open.expect(signedIn: true, "A restart keeps the sign-in")

        let other = try await Visit(second)
        try await other.expect(signedIn: false, "Another address sees nothing of the first")
        try await other.signIn()

        await DashboardData.keepOnly(other.origin)
        try await other.expect(signedIn: true, "Forgetting one address leaves the saved one alone")
        try await open.expect(signedIn: false, "A page still open on a forgotten address loses its data")
        let returned = try await Visit(first)
        try await returned.expect(signedIn: false, "A forgotten address starts empty again")
    }

    static func after() async throws {
        let saved = try DashboardOrigin(second)
        await DashboardData.keepOnly(saved)
        let kept = await WKWebsiteDataStore.allDataStoreIdentifiers
        precondition(kept == [saved.dataID], "Only the saved address keeps a store: \(kept)")
        await DashboardData.keepOnly(nil)
        let left = await WKWebsiteDataStore.allDataStoreIdentifiers
        precondition(left.isEmpty, "Forgetting the saved address leaves no store: \(left)")
    }
}
