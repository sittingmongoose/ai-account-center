import CryptoKit
import Foundation

struct DashboardOrigin: Equatable {
    let address: String
    let url: URL
    private let scheme: String
    private let host: String
    private let port: Int

    enum Invalid: LocalizedError {
        case malformed, path, insecure

        var errorDescription: String? {
            switch self {
            case .malformed:
                "Enter a complete dashboard address, such as https://aac.example.com."
            case .path:
                "Use just the server address and optional port. Remove any login, path, query or fragment."
            case .insecure:
                "Use HTTPS with a certificate trusted by this device."
            }
        }
    }

    init(_ text: String) throws {
        let input = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard input.utf8.allSatisfy({ (33...126).contains($0) }),
              !input.contains("\\"), !input.contains("%"),
              var parts = URLComponents(string: input),
              let scheme = parts.scheme?.lowercased(), let host = parts.host?.lowercased(),
              !host.isEmpty, !host.hasSuffix("."), !host.contains("..")
        else { throw Invalid.malformed }
        guard parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil,
              parts.path == "" || parts.path == "/" else { throw Invalid.path }
        let base = "\(scheme)://\(host)"
        let address = input.lowercased().dropLast(parts.path.count)
        guard address.hasPrefix(base) else { throw Invalid.malformed }
        let suffix = address.dropFirst(base.count)
        guard suffix.isEmpty || (suffix.first == ":" && parts.port != nil) else {
            throw Invalid.malformed
        }
        let port = parts.port ?? Self.defaultPort(scheme)
        guard (1...65535).contains(port) else { throw Invalid.malformed }
        #if DEBUG && targetEnvironment(simulator)
        let debugLoopback = scheme == "http" && ["127.0.0.1", "localhost", "[::1]"].contains(host)
        #else
        let debugLoopback = false
        #endif
        guard scheme == "https" || debugLoopback else { throw Invalid.insecure }
        parts.scheme = scheme
        parts.host = host
        parts.path = ""
        parts.port = port == Self.defaultPort(scheme) ? nil : port
        guard let url = parts.url else { throw Invalid.malformed }
        self.address = url.absoluteString
        self.url = url
        self.scheme = scheme
        self.host = Self.unbracket(host)
        self.port = port
    }

    var dataID: UUID {
        var bytes = Array(SHA256.hash(data: Data(address.utf8)).prefix(16))
        bytes[6] = bytes[6] & 0x0f | 0x80
        bytes[8] = bytes[8] & 0x3f | 0x80
        return bytes.withUnsafeBytes { UUID(uuid: $0.loadUnaligned(as: uuid_t.self)) }
    }

    func matches(_ url: URL?) -> Bool {
        guard let url, url.user == nil, url.password == nil, let scheme = url.scheme?.lowercased(),
              let host = url.host?.lowercased(), url.port != 0 else { return false }
        return matches(scheme: scheme, host: host, port: url.port ?? Self.defaultPort(scheme))
    }

    func matches(scheme: String, host: String, port: Int) -> Bool {
        self.scheme == scheme.lowercased() && self.host == Self.unbracket(host.lowercased())
            && self.port == (port == 0 ? Self.defaultPort(self.scheme) : port)
    }

    private static func defaultPort(_ scheme: String) -> Int { scheme == "https" ? 443 : 80 }

    private static func unbracket(_ host: String) -> String {
        host.hasPrefix("[") && host.hasSuffix("]") ? String(host.dropFirst().dropLast()) : host
    }
}

enum LinkDestination {
    case dashboard, browser, nowhere

    init(_ url: URL, from origin: DashboardOrigin) {
        let isWeb = ["https", "http"].contains(url.scheme?.lowercased()) && url.host?.isEmpty == false
        self = origin.matches(url) ? .dashboard : isWeb && url.user == nil && url.password == nil ? .browser : .nowhere
    }
}
