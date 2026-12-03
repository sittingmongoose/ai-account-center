import Foundation
import SystemConfiguration


public struct DeviceSelf: Decodable, Sendable, Equatable {
  public let id: String
  public let name: String?
  public let platform: String?
  public let pairedAt: String?
  public let rotateAfter: String?
  public let idleExpiresAt: String?
}

public struct RotatedKey: Decodable, Sendable {
  public let token: String
  public let rotateAfter: String?
}

public struct PairedDevice: Decodable, Sendable {
  public let deviceId: String
  public let token: String
  public let name: String?
  public let platform: String?
  public let pairedAt: String?
  public let rotateAfter: String?
}

public struct AuthCheck: Decodable, Sendable, Equatable {
  public struct Connection: Decodable, Sendable, Equatable {
    public let peer: String?
    public let trusted: Bool?
  }
  public let accessMode: String?
  public let configured: Bool?
  public let setupCodeRequired: Bool?
  public let secureTransport: Bool?
  public let trustedLocalNetwork: Bool?
  public let connection: Connection?

  public var peer: String? {
    guard let value = connection?.peer, value != "unknown", value.count <= 64,
      value.range(of: "^[0-9A-Fa-f:.]+\\z", options: .regularExpression) != nil else { return nil }
    return value
  }

  public var pairingAllowed: Bool { secureTransport == true || connection?.trusted == true }
}

public enum LocalNetwork {
  public enum Verdict: Sendable, Equatable {
    case local
    case outside(String)
    case unresolved
  }

  public static func isLocal(address raw: String) -> Bool {
    var address = raw.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
    if let zone = address.firstIndex(of: "%") { address = String(address[..<zone]) }
    if let v4 = ipv4(address) { return isLocalV4(v4) }
    guard let v6 = ipv6(address) else { return false }
    if v6[0..<10].allSatisfy({ $0 == 0 }) && v6[10] == 0xFF && v6[11] == 0xFF {
      return isLocalV4(Array(v6[12..<16]))
    }
    if v6[0..<15].allSatisfy({ $0 == 0 }) && v6[15] == 1 { return true }
    return v6[0] & 0xFE == 0xFC
  }

  private static func isLocalV4(_ bytes: [UInt8]) -> Bool {
    let a = bytes[0], b = bytes[1]
    return a == 10 || a == 127 || (a == 172 && (16...31).contains(b)) || (a == 192 && b == 168)
  }

  static func ipv4(_ text: String) -> [UInt8]? {
    var value = in_addr()
    guard inet_pton(AF_INET, text, &value) == 1 else { return nil }
    return withUnsafeBytes(of: value.s_addr) { Array($0) }
  }

  static func ipv6(_ text: String) -> [UInt8]? {
    var value = in6_addr()
    guard inet_pton(AF_INET6, text, &value) == 1 else { return nil }
    return withUnsafeBytes(of: value) { Array($0) }
  }

  public static func resolve(_ host: String) -> [String] {
    var hints = addrinfo()
    hints.ai_family = AF_UNSPEC
    hints.ai_socktype = SOCK_STREAM
    var result: UnsafeMutablePointer<addrinfo>?
    guard getaddrinfo(host, nil, &hints, &result) == 0, let first = result else { return [] }
    defer { freeaddrinfo(first) }
    var addresses: [String] = []
    var cursor: UnsafeMutablePointer<addrinfo>? = first
    while let info = cursor {
      var buffer = [CChar](repeating: 0, count: Int(NI_MAXHOST))
      if getnameinfo(info.pointee.ai_addr, info.pointee.ai_addrlen, &buffer, socklen_t(buffer.count), nil, 0,
        NI_NUMERICHOST) == 0 {
        let text = String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
        if !addresses.contains(text) { addresses.append(text) }
      }
      cursor = info.pointee.ai_next
    }
    return addresses
  }

  public static func plainHTTPReaches(host: String) -> Bool {
    let bare = host.trimmingCharacters(in: CharacterSet(charactersIn: "[]")).lowercased()
    if ipv4(bare) != nil || ipv6(bare.split(separator: "%").first.map(String.init) ?? bare) != nil { return true }
    let name = bare.hasSuffix(".") ? String(bare.dropLast()) : bare
    return !name.contains(".") || name.hasSuffix(".local")
  }

  public static func requireLocalHTTP(_ url: URL, resolver: (String) -> [String] = resolve) throws {
    guard url.scheme?.lowercased() == "http", let host = url.host else { return }
    let bare = host.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
    if ipv4(bare) != nil || ipv6(bare.split(separator: "%").first.map(String.init) ?? bare) != nil { return }
    guard verdict(host: host, resolver: resolver) == .local else { throw TransportSafetyError.notLocal }
  }

  public static func verdict(host: String, resolver: (String) -> [String] = resolve) -> Verdict {
    let bare = host.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
    if ipv4(bare) != nil || ipv6(bare.split(separator: "%").first.map(String.init) ?? bare) != nil {
      return isLocal(address: bare) ? .local : .outside(bare)
    }
    let addresses = resolver(host)
    guard !addresses.isEmpty else { return .unresolved }
    if let outside = addresses.first(where: { !isLocal(address: $0) }) { return .outside(outside) }
    return .local
  }
}

public enum AddressCheck: Sendable, Equatable {
  case invalid
  case notLocal(URL, seenAs: String?)
  case pairingOff(URL)
  case unreachable(URL)
  case notDashboard(URL)
  case signInOff(URL)
  case insecureName(URL)
  case canonicalAddress(URL)
  case setup(URL, codeRequired: Bool)
  case ready(URL)

  public var url: URL? {
    switch self {
    case .invalid: return nil
    case .notLocal(let url, _), .pairingOff(let url), .unreachable(let url), .notDashboard(let url),
      .signInOff(let url), .insecureName(let url), .canonicalAddress(let url), .setup(let url, _), .ready(let url): return url
    }
  }
}

public enum PairOutcome: Sendable {
  case paired(BarConnection, DeviceSelf)
  case wrongPassword(triesLeft: Int?)
  case rateLimited(until: Date)
  case refused(AddressCheck)
  case unsupported
  case setupCode(triesLeft: Int?)
  case alreadyConfigured
  case failed(String, field: String?)
  case cancelled
}

public struct DashboardProbe: Sendable {
  public let baseURL: URL
  private let transport: BarHTTPTransport

  public init(baseURL: URL, transport: BarHTTPTransport = BarSessionTransport()) {
    self.baseURL = baseURL
    self.transport = transport
  }

  public static func deviceName(_ candidate: String? = nil) -> String {
    let computer = SCDynamicStoreCopyComputerName(nil, nil) as String?
    let raw = candidate ?? computer ?? ProcessInfo.processInfo.hostName
    let printable = raw.unicodeScalars.filter { $0.value >= 0x20 && $0.value != 0x7F }
    let trimmed = String(String.UnicodeScalarView(printable)).trimmingCharacters(in: .whitespaces)
    return trimmed.isEmpty ? "Mac" : String(trimmed.prefix(64))
  }

  public static func normalize(_ raw: String) -> URL? {
    var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty, text.count <= 255 else { return nil }
    if text.range(of: "^[A-Za-z][A-Za-z0-9+.-]*://", options: .regularExpression) == nil { text = "http://" + text }
    while text.hasSuffix("/") { text.removeLast() }
    guard let url = URL(string: text), let scheme = url.scheme?.lowercased(), ["http", "https"].contains(scheme),
      BarConnection.isDashboardURL(url), let host = url.host, !host.isEmpty else { return nil }
    return url
  }

  private func request(_ path: String, method: String = "GET", body: Data? = nil) -> URLRequest {
    var request = URLRequest(url: baseURL.appendingPathComponent(path))
    request.httpMethod = method
    request.httpBody = body
    request.setValue("application/json", forHTTPHeaderField: "Accept")
    if method != "GET" {
      request.setValue("application/json", forHTTPHeaderField: "Content-Type")
      request.setValue(baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")), forHTTPHeaderField: "Origin")
    }
    return request
  }

  public func check() async throws -> AuthCheck? {
    let (data, response) = try await transport.send(request("api/auth/check"))
    guard response.statusCode == 200, let value = try? JSONDecoder().decode(AuthCheck.self, from: data),
      let mode = value.accessMode, ["open", "login", "setup"].contains(mode) else { return nil }
    return value
  }

  public func setupInfo() async throws -> AuthCheck? {
    let (data, response) = try await transport.send(request("api/auth/setup"))
    guard response.statusCode == 200 else { return nil }
    return try? JSONDecoder().decode(AuthCheck.self, from: data)
  }

  public func checkAddress(resolver: @Sendable (String) -> [String] = { LocalNetwork.resolve($0) }) async -> AddressCheck {
    guard let host = baseURL.host else { return .invalid }
    let plain = baseURL.scheme?.lowercased() == "http"
    if plain, case .outside = LocalNetwork.verdict(host: host, resolver: resolver) {
      return .notLocal(baseURL, seenAs: nil)
    }
    if plain && !LocalNetwork.plainHTTPReaches(host: host) { return .insecureName(baseURL) }
    let answer: AuthCheck?
    do { answer = try await check() }
    catch {
      if let safety = error as? TransportSafetyError {
        return safety == .notLocal ? .notLocal(baseURL, seenAs: nil) : .canonicalAddress(baseURL)
      }
      if case BarClientError.nonHTTPResponse = error { return .notDashboard(baseURL) }
      if ConnectionCheckError.isInsecureAddressBlock(error) { return .insecureName(baseURL) }
      return .unreachable(baseURL)
    }
    guard let answer else { return .notDashboard(baseURL) }
    let setup: AuthCheck?
    do { setup = answer.accessMode == "setup" ? try await setupInfo() : nil }
    catch let safety as TransportSafetyError {
      return safety == .notLocal ? .notLocal(baseURL, seenAs: nil) : .canonicalAddress(baseURL)
    } catch { setup = nil }
    return classify(answer, setup: setup)
  }

  public func classify(_ answer: AuthCheck, setup: AuthCheck?) -> AddressCheck {
    if answer.accessMode == "open" { return .signInOff(baseURL) }
    let reports = answer.secureTransport != nil || answer.trustedLocalNetwork != nil || answer.connection != nil
    if reports && !answer.pairingAllowed {
      if answer.trustedLocalNetwork == true { return .notLocal(baseURL, seenAs: answer.peer) }
      return .pairingOff(baseURL)
    }
    if answer.accessMode == "setup" {
      return .setup(baseURL, codeRequired: setup?.setupCodeRequired ?? answer.setupCodeRequired ?? true)
    }
    return .ready(baseURL)
  }

  private func post(_ path: String, _ body: [String: Any]) async throws -> (Data, HTTPURLResponse) {
    try await transport.send(request(path, method: "POST", body: JSONSerialization.data(withJSONObject: body)))
  }

  private static func refusal(_ data: Data, _ response: HTTPURLResponse) -> PairRefusal {
    let object = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any]) ?? [:]
    let retry = (object["retryAfterSeconds"] as? NSNumber)?.doubleValue
      ?? response.value(forHTTPHeaderField: "Retry-After").flatMap { TimeInterval($0) }
    return PairRefusal(status: response.statusCode, code: object["code"] as? String,
      triesLeft: (object["triesLeft"] as? NSNumber)?.intValue, retryAfter: retry, reason: object["reason"] as? String)
  }

  public func pair(username: String, password: String, installId: String, deviceName: String,
    appVersion: String?) async throws -> Result<PairedDevice, PairRefusal> {
    var body: [String: Any] = ["username": username, "password": password, "deviceName": deviceName,
      "platform": "mac", "installId": installId]
    if let appVersion, !appVersion.isEmpty, appVersion.count <= 32, appVersion.allSatisfy(\.isASCII) {
      body["appVersion"] = appVersion
    }
    let (reply, response) = try await post("api/auth/devices/pair", body)
    if response.statusCode == 201, let device = try? JSONDecoder().decode(PairedDevice.self, from: reply),
      DeviceToken.isWellFormed(device.token), DeviceToken.isDeviceId(device.deviceId) {
      return .success(device)
    }
    return .failure(Self.refusal(reply, response))
  }

  public func setup(username: String, password: String, setupCode: String?) async throws -> PairRefusal? {
    var body: [String: Any] = ["username": username, "password": password]
    if let setupCode, !setupCode.isEmpty { body["setupCode"] = setupCode }
    let (reply, response) = try await post("api/auth/setup", body)
    return response.statusCode == 201 ? nil : Self.refusal(reply, response)
  }
}

public struct PairRefusal: Error, Sendable, Equatable {
  public let status: Int
  public let code: String?
  public let triesLeft: Int?
  public let retryAfter: TimeInterval?
  public let reason: String?

  public init(status: Int, code: String?, triesLeft: Int? = nil, retryAfter: TimeInterval? = nil, reason: String? = nil) {
    self.status = status
    self.code = code
    self.triesLeft = triesLeft
    self.retryAfter = retryAfter
    self.reason = reason
  }
}

public enum SignInCopy {
  public static let enterAddress = "Enter the dashboard address."
  public static let invalidAddress = "Enter an http address with a host and port, such as http://192.168.1.20:3000."
  public static let useNumericAddress = "This Mac only reaches a dashboard over plain HTTP by its numeric address or a .local name. Use the dashboard's numeric address, such as http://192.168.1.20:3000."
  public static let enterLogin = "Enter your dashboard username and password."
  public static let signInOff = "Sign-in is turned off on this dashboard, so there is nothing to pair with. Turn it on in the dashboard first."
  public static let tooManyDevices = "The dashboard already has 20 paired trays. Revoke one under Settings › Dashboard sign-in, then pair again."
  public static let storeUnavailable = "The dashboard cannot pair trays right now. Try again shortly."
  public static let notConfirmed = "The dashboard issued a key, but did not confirm it. Try again."
  public static let saveFailed = "The device key could not be saved privately on this Mac. Nothing was changed."
  public static let failed = "Pairing did not finish. Try again."
  public static let usernameRule = "Start the username with a letter; use 3 or more letters, numbers, - or _."
  public static let passwordShort = "Use at least 8 characters for the password."
  public static let passwordLong = "Keep the password within 72 bytes."
  public static let confirmMismatch = "The confirmation doesn't match the password."
  public static let enterCode = "Enter the setup code from the server's terminal."
  public static let wrongCode = "That setup code isn't right. It has 8 letters and digits."
  public static let alreadyConfigured = "This dashboard already has a sign-in. Pair with its username and password."
  public static let managedByEnv = "The dashboard's sign-in is set on the server by an environment variable."
}
