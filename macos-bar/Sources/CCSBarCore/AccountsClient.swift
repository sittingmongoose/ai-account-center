import Foundation

public protocol BarHTTPTransport: Sendable {
  func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse)
}

public final class BarSessionTransport: BarHTTPTransport, @unchecked Sendable {
  private let session: URLSession
  private let resolver: @Sendable (String) -> [String]

  public init(resolver: @escaping @Sendable (String) -> [String] = { LocalNetwork.resolve($0) }) {
    self.resolver = resolver
    let config = URLSessionConfiguration.ephemeral
    config.httpShouldSetCookies = true
    config.timeoutIntervalForRequest = 90
    session = URLSession(configuration: config, delegate: NoRedirects(), delegateQueue: nil)
  }

  public static func requireCanonicalResponse(_ response: HTTPURLResponse) throws {
    if (300..<400).contains(response.statusCode) { throw TransportSafetyError.redirect }
  }

  public func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
    if let url = request.url {
      let resolver = self.resolver
      try await Task.detached { try LocalNetwork.requireLocalHTTP(url, resolver: resolver) }.value
    }
    try Task.checkCancellation()
    let (data, response) = try await session.data(for: request)
    guard let http = response as? HTTPURLResponse else { throw BarClientError.nonHTTPResponse }
    try Self.requireCanonicalResponse(http)
    return (data, http)
  }
}

private final class NoRedirects: NSObject, URLSessionTaskDelegate {
  func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
    completionHandler(nil)
  }
}

public enum TransportSafetyError: LocalizedError, Equatable, Sendable {
  case notLocal, redirect
  public var errorDescription: String? {
    switch self {
    case .notLocal: return "This address isn't on your local network. Use the dashboard's local address."
    case .redirect: return "Use the dashboard's canonical address. Redirects are not followed."
    }
  }
}

public actor AccountsClient {
  public let connection: BarConnection
  private let transport: BarHTTPTransport
  private var authenticated = false
  private var loginTask: Task<Void, Error>?
  private var loginBlockedUntil: Date?
  private var deviceToken: String?

  public init(connection: BarConnection, transport: BarHTTPTransport = BarSessionTransport()) {
    self.connection = connection
    self.transport = transport
    deviceToken = connection.deviceToken
  }

  public var usesDeviceKey: Bool { deviceToken != nil }

  public func adopt(token: String) {
    guard DeviceToken.isWellFormed(token) else { return }
    deviceToken = token
  }

  private func login() async throws {
    if authenticated { return }
    guard connection.hasPassword, let password = connection.password else { throw BarClientError.authentication }
    if let block = loginBlockedUntil, block > Date() { throw BarClientError.rateLimited }
    if let task = loginTask { return try await task.value }
    let task = Task {
      let body = try JSONSerialization.data(withJSONObject: [
        "username": connection.username, "password": password,
      ])
      let (_, response) = try await transport.send(makeRequest("api/auth/login", method: "POST", body: body))
      switch response.statusCode {
      case 200: return
      case 429: throw BarClientError.rateLimited
      case 401: throw BarClientError.authentication
      default: throw BarClientError.status(response.statusCode, nil)
      }
    }
    loginTask = task
    do {
      try await task.value
      authenticated = true
      loginTask = nil
    } catch {
      loginTask = nil
      loginBlockedUntil = Date().addingTimeInterval(15 * 60)
      throw error
    }
  }

  public func verify() async throws {
    guard let password = connection.password, !password.isEmpty else { throw ConnectionCheckError.invalidDetails }
    let body = try JSONSerialization.data(withJSONObject: ["username": connection.username, "password": password])
    let (_, login) = try await transport.send(makeRequest("api/auth/login", method: "POST", body: body))
    guard (200..<300).contains(login.statusCode) else { throw ConnectionCheckError.login(status: login.statusCode) }
    let (data, read) = try await transport.send(makeRequest("api/accounts/settings"))
    if read.statusCode == 401 { throw ConnectionCheckError.sessionDropped }
    guard (200..<300).contains(read.statusCode),
      let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
      object["refreshIntervalSeconds"] is NSNumber
    else { throw ConnectionCheckError.notDashboard }
    authenticated = true
    loginBlockedUntil = nil
  }

  private func makeRequest(_ path: String, method: String = "GET", body: Data? = nil,
    headers: [String: String] = [:]) -> URLRequest {
    let parts = path.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
    var components = URLComponents(url: connection.baseURL.appendingPathComponent(String(parts[0])), resolvingAgainstBaseURL: false)!
    if parts.count == 2 { components.percentEncodedQuery = String(parts[1]) }
    var request = URLRequest(url: components.url!)
    request.httpMethod = method
    if parts[0] == "api/status/cards" { request.timeoutInterval = 10 }
    request.httpBody = body
    request.setValue("application/json", forHTTPHeaderField: "Accept")
    if method != "GET" {
      request.setValue("application/json", forHTTPHeaderField: "Content-Type")
      request.setValue(connection.baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")), forHTTPHeaderField: "Origin")
    }
    for (field, value) in headers { request.setValue(value, forHTTPHeaderField: field) }
    return request
  }

  private func request(_ path: String, method: String = "GET", body: Data? = nil,
    retryUnauthorized: Bool = true, headers: [String: String] = [:]) async throws -> Data {
    try await exchange(path, method: method, body: body, retryUnauthorized: retryUnauthorized, headers: headers).data
  }

  private func exchange(_ path: String, method: String = "GET", body: Data? = nil, retryUnauthorized: Bool = true,
    headers: [String: String] = [:]) async throws -> (data: Data, status: Int) {
    var data: Data
    var response: HTTPURLResponse
    if let token = deviceToken {
      (data, response) = try await transport.send(bearer(makeRequest(path, method: method, body: body, headers: headers), token))
      if response.statusCode == 401, let current = deviceToken, current != token {
        (data, response) = try await transport.send(bearer(makeRequest(path, method: method, body: body, headers: headers), current))
      }
      if response.statusCode == 401 {
        if let note = Self.signedOutNote(data) { throw BarClientError.signedOut(note) }
        throw BarClientError.status(401, "The dashboard did not accept this tray's device key. Pair it again in Settings.")
      }
    } else {
      try await login()
      (data, response) = try await transport.send(makeRequest(path, method: method, body: body, headers: headers))
      if response.statusCode == 401 {
        authenticated = false
        if retryUnauthorized {
          try await login()
          (data, response) = try await transport.send(makeRequest(path, method: method, body: body, headers: headers))
        }
      }
    }
    guard (200..<300).contains(response.statusCode) else {
      let publicCode = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])
      throw BarClientError.status(response.statusCode, Self.publicError(status: response.statusCode, path: path,
        code: publicCode?["code"] as? String))
    }
    return (data, response.statusCode)
  }

  private static func publicError(status: Int, path: String, code: String?) -> String {
    if path.hasPrefix("api/claude/desktop-profiles/") && path.hasSuffix("/open") {
      if status == 409 && code == "history_unconfirmed" { return ClaudeOpenFlow.historyUnconfirmed }
      if [502, 503].contains(status) { return "Claude could not be opened on the selected computer. Check its profile setup and connection." }
      if status == 404 { return "The selected Claude profile is not available on that computer." }
    }
    if status == 503 && code == "auth_store_unavailable" {
      return "The dashboard cannot check paired trays right now. Try again shortly."
    }
    switch status {
    case 401: return "Your dashboard session expired. Check the login in Settings."
    case 403: return "AI Account Center rejected the request. Check the dashboard address in Settings."
    case 404: return "The requested account operation is unavailable."
    case 429: return "AI Account Center is busy. Wait before trying again."
    case 408, 504: return "AI Account Center request timed out. Try again."
    case 502, 503: return "AI Account Center is temporarily unavailable. Try again."
    case 400, 415, 422: return "AI Account Center rejected this request. Refresh and try again."
    default: return path.hasPrefix("api/accounts/dashboard") ? "Usage could not be refreshed. Try Refresh." : "AI Account Center request failed. Try again."
    }
  }

  public func get<T: Decodable>(_ path: String, as type: T.Type) async throws -> T {
    let data = try await request(path)
    do { return try JSONDecoder().decode(type, from: data) }
    catch { throw BarClientError.decoding }
  }

  public func trayCards() async throws -> [TrayCard] {
    try await get("api/status/cards", as: TrayCards.self).cards
  }

  public func dashboard(refresh: Bool = false) async throws -> AccountDashboard {
    try await get("api/accounts/dashboard?platform=mac&refresh=\(refresh ? "true" : "false")", as: AccountDashboard.self)
  }

  @discardableResult
  public func openClaude(profile: String, platform: String = "mac") async throws -> ClaudeOpenStart {
    guard isProfileIdentifier(profile), ["mac", "windows"].contains(platform)
    else { throw BarClientError.invalidConnection }
    let (data, status) = try await exchange("api/claude/desktop-profiles/\(profile)/open", method: "POST",
      body: JSONSerialization.data(withJSONObject: ["platform": platform]), retryUnauthorized: false,
      headers: ["Prefer": "respond-async"])
    guard status == 202 else { return .opened }
    let accepted = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    return .accepted(operationId: accepted?["operationId"] as? String ?? "", state: accepted?["state"] as? String ?? "checking")
  }

  public func claudeDesktopProfiles() async throws -> [ClaudeDesktopProfile] {
    try await get("api/claude/desktop-profiles", as: ClaudeDesktopProfileList.self).profiles
  }


  public func deviceSelf() async throws -> DeviceSelf {
    guard deviceToken != nil else { throw BarClientError.missingConnection }
    let data = try await request("api/auth/devices/me", retryUnauthorized: false)
    guard let value = try? JSONDecoder().decode(DeviceSelf.self, from: data) else { throw BarClientError.decoding }
    return value
  }

  public func rotateKey() async throws -> RotatedKey {
    guard deviceToken != nil else { throw BarClientError.missingConnection }
    let data = try await request("api/auth/devices/me/rotate", method: "POST",
      body: Data("{}".utf8), retryUnauthorized: false)
    guard let value = try? JSONDecoder().decode(RotatedKey.self, from: data), DeviceToken.isWellFormed(value.token)
    else { throw BarClientError.decoding }
    return value
  }

  public func disconnectDevice() async throws {
    guard deviceToken != nil else { throw BarClientError.missingConnection }
    _ = try await request("api/auth/devices/me", method: "DELETE", body: Data("{}".utf8), retryUnauthorized: false)
  }

  private func bearer(_ request: URLRequest, _ token: String) -> URLRequest {
    var request = request
    request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
    return request
  }

  static func signedOutNote(_ data: Data, now: Date = Date()) -> SignedOutNote? {
    guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
      let code = object["code"] as? String, ["device_revoked", "device_expired", "invalid_token"].contains(code)
    else { return nil }
    func text(_ key: String, limit: Int) -> String? {
      guard let value = object[key] as? String, !value.isEmpty, value.count <= limit,
        value.rangeOfCharacter(from: .newlines) == nil else { return nil }
      return value
    }
    let at = text("revokedAt", limit: 40).flatMap { AccountFormatting.date($0) != nil ? $0 : nil }
      ?? ISO8601DateFormatter().string(from: now)
    let by = text("revokedBy", limit: 64).flatMap {
      $0.range(of: "^[A-Za-z][A-Za-z0-9_-]{2,63}\\z", options: .regularExpression) != nil ? $0 : nil
    }
    let reason = text("revokedReason", limit: 32).flatMap {
      $0.range(of: "^[a-z_-]{1,32}\\z", options: .regularExpression) != nil ? $0 : nil
    }
    return SignedOutNote(reason: code, at: at, revokedReason: reason, revokedBy: by)
  }

  private func isProfileIdentifier(_ value: String) -> Bool {
    value.range(of: "^[A-Za-z0-9][A-Za-z0-9_-]{0,63}\\z", options: .regularExpression) != nil
  }

  @discardableResult
  public func write(_ path: String, method: String = "POST", body: [String: String] = [:]) async throws -> Data {
    try await request(path, method: method, body: JSONSerialization.data(withJSONObject: body))
  }
}
