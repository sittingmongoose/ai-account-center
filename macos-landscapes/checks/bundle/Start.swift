import AppKit

struct StartRow: Decodable {
    let fps: Double?
    let error: String?
}

@main
@MainActor
final class StartCheck {
    private let bundle: URL
    private let rows: FileHandle
    private var sources = [any DispatchSourceProtocol]()
    private var unread = Data()
    private var app: NSRunningApplication?
    private var exit: NSKeyValueObservation?
    private var closing = false
    private var problem: String?

    static func main() throws {
        let given = CommandLine.arguments
        guard given.count == 4, let seconds = Int(given[3]), seconds > 0 else {
            FileHandle.standardError.write(Data("Pass the app, an empty folder for its report, and the seconds it has to draw.\n".utf8))
            Darwin.exit(64)
        }
        let report = URL(fileURLWithPath: given[2])
        let check = try StartCheck(URL(fileURLWithPath: given[1]), report: report)
        check.open(report: report, seconds: seconds)
        withExtendedLifetime(check) { RunLoop.main.run() }
    }

    private init(_ bundle: URL, report: URL) throws {
        self.bundle = bundle
        let file = report.appendingPathComponent("metrics.jsonl")
        try Data().write(to: file)
        rows = try FileHandle(forReadingFrom: file)
        watch(DispatchSource.makeFileSystemObjectSource(fileDescriptor: rows.fileDescriptor, eventMask: .extend, queue: .main)) { self.read() }
        for number in [SIGHUP, SIGINT, SIGTERM] {
            signal(number, SIG_IGN)
            watch(DispatchSource.makeSignalSource(signal: number, queue: .main)) { self.close("the check was interrupted") }
        }
    }

    private var instances: [NSRunningApplication] {
        NSRunningApplication.runningApplications(withBundleIdentifier: Bundle(url: bundle)?.bundleIdentifier ?? "")
    }

    private func open(report: URL, seconds: Int) {
        if !instances.isEmpty {
            problem = "the app is already open"
            finish()
        }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        configuration.addsToRecentItems = false
        configuration.promptsUserIfNeeded = false
        configuration.environment = ["AAC_MAC_OUT": report.path]
        NSWorkspace.shared.openApplication(at: bundle, configuration: configuration) { app, error in
            Task { @MainActor in self.opened(app, error) }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(seconds)) { MainActor.assumeIsolated { self.late(seconds) } }
    }

    private func watch(_ source: some DispatchSourceProtocol, _ react: @escaping @MainActor () -> Void) {
        source.setEventHandler { MainActor.assumeIsolated { react() } }
        source.activate()
        sources.append(source)
    }

    private func opened(_ app: NSRunningApplication?, _ error: (any Error)?) {
        guard let app else {
            problem = problem ?? "macOS does not open the app. " + (error?.localizedDescription ?? "")
            finish()
        }
        if self.app == nil { follow(app) }
        if closing { app.forceTerminate() }
    }

    private func follow(_ app: NSRunningApplication) {
        self.app = app
        exit = app.observe(\.isTerminated, options: [.initial, .new]) { app, _ in
            MainActor.assumeIsolated { if app.isTerminated { self.ended() } }
        }
    }

    private func read() {
        unread.append((try? rows.readToEnd()) ?? Data())
        while let end = unread.firstIndex(of: UInt8(ascii: "\n")) {
            let row = try? JSONDecoder().decode(StartRow.self, from: unread[..<end])
            unread = Data(unread[unread.index(after: end)...])
            if let error = row?.error { close("the app reports \"\(error)\"") }
            if row?.fps ?? 0 > 0 { close(nil) }
        }
    }

    private func late(_ seconds: Int) {
        if !closing { close("the app drew nothing in \(seconds) seconds. The Mac's display has to be on and unlocked.") }
        if app == nil { finish() }
    }

    private func close(_ reason: String?) {
        problem = problem ?? reason
        closing = true
        if app == nil, let own = instances.first { follow(own) }
        app?.forceTerminate()
    }

    private func ended() {
        if !closing { problem = "the app ended before it drew anything" }
        finish()
    }

    private func finish() -> Never {
        print(problem.map { "FAIL start: " + $0 } ?? "PASS start and first pictures")
        Darwin.exit(problem == nil ? 0 : 1)
    }
}
