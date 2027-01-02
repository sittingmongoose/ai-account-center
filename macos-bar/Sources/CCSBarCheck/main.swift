import Foundation
import CCSBarCore

private struct CheckFailure: Error, CustomStringConvertible {
  let description: String
}

private func expect(_ condition: @autoclosure () -> Bool, _ description: String) throws {
  guard condition() else { throw CheckFailure(description: description) }
}

private enum ExpectedError {
  case authentication, rateLimited, invalidConnection, privateConfigRequired, decoding
  case status(Int)

  func matches(_ error: Error) -> Bool {
    guard let clientError = error as? BarClientError else { return false }
    switch (self, clientError) {
    case (.authentication, .authentication), (.rateLimited, .rateLimited),
      (.invalidConnection, .invalidConnection), (.privateConfigRequired, .privateConfigRequired),
      (.decoding, .decoding): return true
    case (.status(let expected), .status(let actual, _)): return expected == actual
    default: return false
    }
  }
}

private func expectError(
  _ expected: ExpectedError, _ description: String,
  operation: () async throws -> Void
) async throws {
  do {
    try await operation()
  } catch {
    try expect(expected.matches(error), "\(description): unexpected error type")
    return
  }
  throw CheckFailure(description: "\(description): operation unexpectedly succeeded")
}

private let dashboardJSON = Data("""
{
  "schemaVersion": 1,
  "updatedAt": "2026-10-01T02:13:45.466Z",
  "settings": {"refreshIntervalSeconds": 120},
  "accounts": [
    {
      "id": "qwen-token-plan", "provider": "qwen", "providerLabel": "Qwen",
      "label": "Token plan", "email": null, "plan": "Token plan", "platform": "mac",
      "source": "Fixture", "status": "unavailable", "message": null,
      "fetchedAt": null, "sampledAt": null, "isActive": false,
      "windows": [
        {"key":"unknown","label":"Weekly","usedPercent":null,"remainingPercent":null,"resetAt":null,"windowMinutes":null,"used":null,"limit":null,"unit":null},
        {"key":"zero","label":"Five-hour","usedPercent":0,"remainingPercent":100,"resetAt":"2026-10-01T03:14:15.250Z","windowMinutes":300,"used":0,"limit":100,"unit":"requests"},
        {"key":"full","label":"Full","usedPercent":100,"remainingPercent":0,"resetAt":"2026-10-01T03:14:15Z","windowMinutes":300,"used":100,"limit":100,"unit":"requests"},
        {"key":"negative","label":"Bad negative","usedPercent":-1,"remainingPercent":101,"resetAt":null,"windowMinutes":null,"used":null,"limit":null,"unit":null},
        {"key":"over","label":"Over quota","usedPercent":101,"remainingPercent":-1,"resetAt":null,"windowMinutes":null,"used":null,"limit":null,"unit":null},
        {"key":"balance","label":"Credits","usedPercent":null,"remainingPercent":null,"resetAt":"2026-10-02T03:14:15Z","windowMinutes":null,"used":9.75,"limit":50,"unit":"credits","kind":"balance","remaining":40.25,"expiresAt":"2026-12-31T23:59:59.250Z","unlimited":false,"enabled":true},
        {"key":"extra","label":"Extra usage","usedPercent":null,"remainingPercent":null,"resetAt":null,"windowMinutes":null,"used":7.5,"limit":null,"unit":"USD","kind":"extra_usage","remaining":0,"expiresAt":"2026-10-03T01:02:03Z","unlimited":true,"enabled":false},
        {"key":"spend","label":"Monthly spend","usedPercent":12.5,"remainingPercent":87.5,"resetAt":"2026-11-01T00:00:00Z","windowMinutes":null,"used":12.5,"limit":100,"unit":"USD","kind":"spend","remaining":null,"expiresAt":null,"unlimited":false,"enabled":true},
        {"key":"over120","label":"Over quota usage","usedPercent":120,"remainingPercent":0,"resetAt":null,"windowMinutes":null,"used":120,"limit":100,"unit":"requests"}
      ],
      "capabilities": {"codexProfile":"gmail","claudeProfileId":"gmail","claudePlatforms":["mac"]}
    }
  ]
}
""".utf8)

private struct MockReply: Sendable {
  let status: Int
  let data: Data
  let delayNanoseconds: UInt64
  let headers: [String: String]?

  init(_ status: Int, _ data: Data = Data("{}".utf8), delayNanoseconds: UInt64 = 0, headers: [String: String]? = nil) {
    self.status = status
    self.data = data
    self.delayNanoseconds = delayNanoseconds
    self.headers = headers
  }
}

private struct RecordedRequest: Sendable {
  let url: URL
  let method: String
  let headers: [String: String]
  let body: Data?

  init(_ request: URLRequest) {
    url = request.url!
    method = request.httpMethod ?? "GET"
    headers = Dictionary(uniqueKeysWithValues: (request.allHTTPHeaderFields ?? [:]).map {
      ($0.key.lowercased(), $0.value)
    })
    body = request.httpBody
  }

  func jsonBody() throws -> [String: Any] {
    guard let body,
      let object = try JSONSerialization.jsonObject(with: body) as? [String: Any]
    else { throw CheckFailure(description: "Request body must be a JSON object") }
    return object
  }
}

private actor MockTransport: BarHTTPTransport {
  private var calls: [RecordedRequest] = []
  private var replies: [String: [MockReply]]
  private let loginDelay: UInt64

  init(replies: [String: [MockReply]] = [:], loginDelay: UInt64 = 0) {
    self.replies = replies
    self.loginDelay = loginDelay
  }

  func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
    let record = RecordedRequest(request)
    calls.append(record)
    let key = "\(record.method) \(record.url.path)"
    let reply: MockReply
    if var pending = replies[key], !pending.isEmpty {
      reply = pending.removeFirst()
      replies[key] = pending
    } else if record.url.path == "/api/accounts/dashboard" {
      reply = MockReply(200, dashboardJSON)
    } else if record.url.path == "/api/auth/login" {
      reply = MockReply(200, delayNanoseconds: loginDelay)
    } else {
      reply = MockReply(200)
    }
    if reply.delayNanoseconds > 0 { try await Task.sleep(nanoseconds: reply.delayNanoseconds) }
    let response = HTTPURLResponse(url: record.url, statusCode: reply.status,
      httpVersion: "HTTP/1.1", headerFields: reply.headers)!
    return (reply.data, response)
  }

  func recorded() -> [RecordedRequest] { calls }
}

private func testConnection() -> BarConnection {
  BarConnection(baseURL: URL(string: "http://ccs.invalid:3000")!,
    username: "offline-test", password: "not-a-real-credential")
}

private func checkSessionAndQueries() async throws {
  let transport = MockTransport(loginDelay: 50_000_000)
  let client = AccountsClient(connection: testConnection(), transport: transport)
  let settings = try JSONDecoder().decode(AccountDashboard.self, from: dashboardJSON).settings
  try expect(settings?.validatedInterval == 120, "Saved usage refresh interval was not decoded")
  let invalid = try JSONDecoder().decode(AccountRefreshSettings.self, from: Data("{\"refreshIntervalSeconds\":1}".utf8))
  try expect(invalid.validatedInterval == 60, "Invalid refresh interval must retain default")
  async let cached = client.dashboard()
  async let refreshed = client.dashboard(refresh: true)
  let (cachedDashboard, freshDashboard) = try await (cached, refreshed)
  try expect(cachedDashboard.schemaVersion == 1 && freshDashboard.schemaVersion == 1,
    "Concurrent dashboard requests must decode the contract")
  _ = try await client.dashboard()
  let calls = await transport.recorded()
  let loginCalls = calls.filter { $0.url.path == "/api/auth/login" }
  try expect(loginCalls.count == 1, "Concurrent requests and later polling must share one login")
  let login = loginCalls[0]
  try expect(login.method == "POST", "Login must use POST")
  try expect(login.headers["origin"] == "http://ccs.invalid:3000", "Login must send same-origin header")
  try expect(login.headers["content-type"] == "application/json", "Login must send JSON content type")
  let loginBody = try login.jsonBody()
  try expect(Set(loginBody.keys) == Set(["username", "password"]), "Login must send only credential fields")
  try expect(loginBody["username"] as? String == "offline-test", "Login username must come from private connection")
  try expect(loginBody["password"] as? String == "not-a-real-credential", "Login password must come from private connection")
  let reads = calls.filter { $0.url.path == "/api/accounts/dashboard" }
  try expect(reads.count == 3, "Every dashboard request must use account endpoint")
  var refreshFlags: [String] = []
  for read in reads {
    try expect(read.method == "GET" && read.body == nil, "Dashboard must use body-free GET")
    try expect(read.headers["accept"] == "application/json", "Dashboard must accept JSON")
    try expect(read.url.host == "ccs.invalid", "Requests must remain on configured CCS host")
    let items = URLComponents(url: read.url, resolvingAgainstBaseURL: false)!.queryItems ?? []
    try expect(items.count == 2, "Dashboard query must have exactly platform and refresh")
    try expect(items.filter { $0.name == "platform" }.map(\.value) == ["mac"], "Mac tray must request Mac usage")
    let values = items.filter { $0.name == "refresh" }.compactMap(\.value)
    try expect(values.count == 1, "Each dashboard request must explicitly select refresh")
    refreshFlags.append(values[0])
  }
  try expect(refreshFlags.sorted() == ["false", "false", "true"], "Only requested refresh may ask for live data")
}

private func checkWrites() async throws {
  let transport = MockTransport()
  let client = AccountsClient(connection: testConnection(), transport: transport)
  for profile in ["alpha", "gmail", "work-2", "me"] { try await client.openClaude(profile: profile) }
  try await client.openClaude(profile: "gmail", platform: "windows")
  let allCalls = await transport.recorded()
  let calls = allCalls.filter { $0.url.path != "/api/auth/login" }
  try expect(calls.count == 5, "Controls must make one request each")
  for call in calls {
    try expect(call.url.host == "ccs.invalid", "Controls must never contact a provider directly")
    try expect(call.headers["origin"] == "http://ccs.invalid:3000", "All writes require exact configured Origin")
    try expect(call.headers["content-type"] == "application/json", "All writes require JSON content type")
    try expect(call.headers["accept"] == "application/json", "All writes require JSON response type")
    try expect(call.url.query == nil, "Controls must not pass paths or credentials in query strings")
  }
  for (offset, profile) in ["alpha", "gmail", "work-2", "me"].enumerated() {
    let call = calls[offset]
    try expect(call.url.path == "/api/claude/desktop-profiles/\(profile)/open" && call.method == "POST",
      "Claude launcher must select an allowlisted profile through server endpoint")
    let body = try call.jsonBody()
    try expect(Set(body.keys) == Set(["platform"]) && body["platform"] as? String == "mac",
      "Mac launcher body must only select Mac platform")
  }
  let windowsBody = try calls[4].jsonBody()
  try expect(calls[4].url.path == "/api/claude/desktop-profiles/gmail/open" && calls[4].method == "POST",
    "Windows glyph must use the guarded server launcher rather than a local Mac URI")
  try expect(Set(windowsBody.keys) == Set(["platform"]) && windowsBody["platform"] as? String == "windows",
    "Windows launch must select only the allowlisted Windows platform")
}

private func checkRejectedProfileIdentifiers() async throws {
  let transport = MockTransport()
  let client = AccountsClient(connection: testConnection(), transport: transport)
  for profile in ["", ".", "../gmail", "gmail/open", "gmail\n", "gmail?platform=windows", "gmail#x", "-gmail",
    "gmail%2Fopen", " gmail", String(repeating: "a", count: 65)] {
    try await expectError(.invalidConnection, "Claude profile id must be a plain identifier before it enters the path") {
      try await client.openClaude(profile: profile)
    }
  }
  for platform in ["ubuntu", "Windows", "../windows", "windows\n", ""] {
    try await expectError(.invalidConnection, "Claude launch must reject arbitrary platform input") {
      try await client.openClaude(profile: "gmail", platform: platform)
    }
  }
  let calls = await transport.recorded()
  try expect(calls.isEmpty, "Invalid profile input must fail before login or any network request")
}

private func checkExpiredSession() async throws {
  let transport = MockTransport(replies: ["GET /api/accounts/dashboard": [MockReply(401), MockReply(200, dashboardJSON)]])
  let client = AccountsClient(connection: testConnection(), transport: transport)
  _ = try await client.dashboard(refresh: true)
  let calls = await transport.recorded()
  try expect(calls.filter { $0.url.path == "/api/auth/login" }.count == 2, "An expired session must reauthenticate once")
  let reads = calls.filter { $0.url.path == "/api/accounts/dashboard" }
  try expect(reads.count == 2 && reads[0].url == reads[1].url, "Session retry must preserve original GET query")
  let deniedTransport = MockTransport(replies: ["GET /api/accounts/dashboard": [MockReply(401), MockReply(401)]])
  let deniedClient = AccountsClient(connection: testConnection(), transport: deniedTransport)
  try await expectError(.status(401), "Repeated authorization failure must not loop") {
    _ = try await deniedClient.dashboard()
  }
  let deniedCalls = await deniedTransport.recorded()
  try expect(deniedCalls.count == 4, "A request may make only one session-expiry retry")
}

private func checkSafeHTTPFailures() async throws {
  enum Context: CaseIterable {
    case refresh, claudeOpen

    var requestKey: String {
      switch self {
      case .refresh: return "GET /api/accounts/dashboard"
      case .claudeOpen: return "POST /api/claude/desktop-profiles/gmail/open"
      }
    }
  }
  let canary = "FIXTURE_ONLY_PRIVATE_ERROR_CANARY fixture-token /fixture/private/profile"
  let canaryJSON = try JSONSerialization.data(withJSONObject: [
    "error": canary, "message": canary, "reason": canary,
    "code": "unknown-fixture-code", "context": "codex-activate",
  ])

  func failure(_ context: Context, _ status: Int, _ data: Data) async throws -> String {
    let replies = Array(repeating: MockReply(status, data), count: status == 401 && context != .claudeOpen ? 2 : 1)
    let transport = MockTransport(replies: [context.requestKey: replies])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    do {
      switch context {
      case .refresh: _ = try await client.dashboard(refresh: true)
      case .claudeOpen: try await client.openClaude(profile: "gmail")
      }
    } catch BarClientError.status(let actual, let message) {
      try expect(actual == status && message?.isEmpty == false,
        "HTTP failure must retain its status and useful public guidance")
      let visible = BarClientError.status(actual, message).localizedDescription
      try expect(!visible.contains("FIXTURE_ONLY_PRIVATE_ERROR_CANARY") &&
        !visible.contains("fixture-token") && !visible.contains("/fixture/private/profile"),
        "Raw private server error text must never reach the UI")
      let calls = await transport.recorded()
      try expect(calls.allSatisfy { $0.url.host == "ccs.invalid" } &&
        calls.filter { "\($0.method) \($0.url.path)" == context.requestKey }.count == replies.count,
        "Sanitization must preserve the bounded request/authentication flow")
      return visible
    } catch {
      throw CheckFailure(description: "HTTP failure changed its public error type")
    }
    throw CheckFailure(description: "An HTTP error unexpectedly succeeded")
  }

  let statuses = [400, 401, 403, 404, 408, 409, 415, 422, 429, 500, 502, 503, 504]
  for context in Context.allCases {
    for status in statuses {
      let baseline = try await failure(context, status, Data("{}".utf8))
      let polluted = try await failure(context, status, canaryJSON)
      try expect(baseline == polluted, "Unknown server strings must not change public guidance")
    }
  }

  for data in [
    Data("{malformed \(canary)".utf8),
    Data("<html>\(canary)</html>".utf8),
    try JSONSerialization.data(withJSONObject: ["error": canary + String(repeating: "x", count: 256 * 1024)]),
  ] {
    let actual = try await failure(.refresh, 500, data)
    try expect(actual == "Usage could not be refreshed. Try Refresh.",
      "Malformed, HTML, and large server failures must use fixed refresh guidance")
  }

  let spoofed = try JSONSerialization.data(withJSONObject: [
    "error": canary, "message": canary, "code": "auth_write_failed", "context": "codex-activate",
  ])
  for context in [Context.refresh, .claudeOpen] {
    let baseline = try await failure(context, 500, Data("{}".utf8))
    let actual = try await failure(context, 500, spoofed)
    try expect(actual == baseline, "The server cannot select a different local action's error mapping")
  }
}

private func checkLoginBackoffAndBadPayload() async throws {
  for (status, error) in [(401, ExpectedError.authentication), (429, .rateLimited), (503, .status(503))] {
    let transport = MockTransport(replies: ["POST /api/auth/login": [MockReply(status)]])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    try await expectError(error, "Login failure must preserve useful error type") {
      _ = try await client.dashboard()
    }
    try await expectError(.rateLimited, "Repeated polling must not consume failed login attempts") {
      _ = try await client.dashboard(refresh: true)
    }
    let calls = await transport.recorded()
    try expect(calls.count == 1, "Failed login must suppress repeated automatic login attempts")
  }
  let malformed = MockTransport(replies: ["GET /api/accounts/dashboard": [MockReply(200, Data("{broken".utf8))]])
  let client = AccountsClient(connection: testConnection(), transport: malformed)
  try await expectError(.decoding, "Malformed dashboard JSON must produce a safe decoding error") {
    _ = try await client.dashboard()
  }
}

private func checkUnknownQuotaAndExactReset() throws {
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: dashboardJSON)
  let account = dashboard.accounts[0]
  let windows = account.windows
  try expect(windows[0].usedPercent == nil && windows[0].remainingPercent == nil,
    "Unknown quota must remain unknown rather than zero")
  try expect(windows[0].clampedUsedPercent == nil, "Unknown quota must not draw an empty usage bar")
  try expect(windows[1].clampedUsedPercent == 0 && windows[2].clampedUsedPercent == 100,
    "Known zero and full usage must retain real values")
  try expect(windows[3].clampedUsedPercent == nil,
    "Negative usage must remain unavailable rather than clamp into a plausible zero")
  try expect(windows[4].clampedUsedPercent == 101 && windows[8].clampedUsedPercent == 120,
    "Finite over-quota usage must preserve actual percentages instead of hiding or clipping them")
  try expect(windows[1].clampedRemainingPercent == 100 && windows[2].clampedRemainingPercent == 0 &&
    windows[8].clampedRemainingPercent == 0,
    "Valid remaining percentages, including real zero, must keep their independent values")
  try expect(windows[3].clampedRemainingPercent == nil && windows[4].clampedRemainingPercent == nil,
    "Out-of-range remaining percentages must remain unavailable independently of actual used usage")
  let nonfiniteDecoder = JSONDecoder()
  nonfiniteDecoder.nonConformingFloatDecodingStrategy = .convertFromString(
    positiveInfinity: "Infinity", negativeInfinity: "-Infinity", nan: "NaN")
  for value in ["NaN", "Infinity", "-Infinity"] {
    let data = Data("""
    {"key":"invalid","label":"Invalid usage","usedPercent":"\(value)","remainingPercent":"\(value)"}
    """.utf8)
    let window = try nonfiniteDecoder.decode(AccountQuotaWindow.self, from: data)
    try expect(window.clampedUsedPercent == nil && window.clampedRemainingPercent == nil,
      "Nonfinite usage and remaining values must never be displayed or used for bar geometry")
  }
  try expect(!account.canOpenOnMac,
    "Usage-only providers must not expose Open even if a payload contains capabilities")
  try expect(windows[0].resetAt == nil && AccountFormatting.date(nil) == nil,
    "Unknown reset must not be inferred from usage or window length")
  try expect(AccountFormatting.reset(nil) == "Reset time unavailable", "Unknown reset must be labelled unavailable")
  let fractional = AccountFormatting.date(windows[1].resetAt)
  let whole = AccountFormatting.date(windows[2].resetAt)
  try expect(fractional != nil && whole != nil, "ISO UTC reset timestamps must parse with and without fractional seconds")
  if let fractional, let whole {
    try expect(abs(fractional.timeIntervalSince(whole) - 0.250) < 0.00001,
      "Reset parser must preserve server-provided fractional seconds")
    let offset = AccountFormatting.date("2026-09-30T23:14:15.250-04:00")
    try expect(offset == fractional, "Reset parser must respect timezone offsets")
    try expect(AccountFormatting.reset(windows[1].resetAt, now: fractional.addingTimeInterval(-90)).hasSuffix(" · 2m"),
      "Reset countdown must round upward from exact reset rather than infer a new period")
    try expect(AccountFormatting.reset(windows[1].resetAt, now: fractional.addingTimeInterval(90)).hasPrefix("Reset "),
      "Past server reset must not be rolled forward into a fictional future window")
  }
  try expect(AccountFormatting.date("not-a-date") == nil, "Invalid reset timestamp must remain unavailable")
}

private func checkPrivateConnectionFile() async throws {
  let directory = FileManager.default.temporaryDirectory.appendingPathComponent("ccs-bar-core-check-\(UUID().uuidString)")
  try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
    attributes: [.posixPermissions: 0o700])
  defer { try? FileManager.default.removeItem(at: directory) }
  let file = directory.appendingPathComponent("connection.json")
  let data = try JSONEncoder().encode(testConnection())
  try data.write(to: file, options: .atomic)
  try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
  let loaded = try BarConnection.load(from: file)
  try expect(loaded.baseURL == testConnection().baseURL && loaded.username == "offline-test",
    "Private connection file must load configured endpoint")
  for mode in [0o644, 0o640, 0o604, 0o620, 0o666] {
    try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: file.path)
    try await expectError(.privateConfigRequired, "Connection file must forbid group/other access") {
      _ = try BarConnection.load(from: file)
    }
  }
  try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
  for base in ["ftp://ccs.invalid", "file:///tmp/ccs", "http://user:password@ccs.invalid",
    "http://ccs.invalid?query=true", "http://ccs.invalid#fragment", "http://ccs.invalid/provider/path"] {
    let object = ["baseURL": base, "username": "offline-test", "password": "not-a-real-credential"]
    try JSONSerialization.data(withJSONObject: object).write(to: file)
    try await expectError(.invalidConnection, "Connection endpoint must be a plain HTTP origin") {
      _ = try BarConnection.load(from: file)
    }
  }
  for field in ["username", "password"] {
    var object = ["baseURL": "https://ccs.invalid", "username": "offline-test", "password": "not-a-real-credential"]
    object[field] = ""
    try JSONSerialization.data(withJSONObject: object).write(to: file)
    try await expectError(.invalidConnection, "Connection credentials must not be empty") {
      _ = try BarConnection.load(from: file)
    }
  }
}

private func checkUsageMetadata() throws {
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: dashboardJSON)
  let windows = dashboard.accounts[0].windows
  let legacy = windows[0]
  try expect(legacy.kind == nil && legacy.remaining == nil && legacy.expiresAt == nil,
    "Old responses without optional usage metadata must still decode")
  try expect(legacy.unlimited == nil && legacy.enabled == nil,
    "Missing optional flags must remain unknown rather than false")
  let balance = windows[5]
  try expect(balance.kind == "balance" && balance.unit == "credits",
    "Provider balance kind and unit must retain their exact meaning")
  try expect(balance.used == 9.75 && balance.limit == 50 && balance.remaining == 40.25,
    "Numeric balances must preserve fractional precision independently of percentages")
  try expect(balance.usedPercent == nil && balance.remainingPercent == nil,
    "Numeric balances must not invent a quota percentage")
  try expect(balance.unlimited == false && balance.enabled == true,
    "Explicit limited and enabled flags must survive decoding")
  try expect(balance.resetAt == "2026-10-02T03:14:15Z" && balance.expiresAt == "2026-12-31T23:59:59.250Z",
    "Quota reset and credit expiration must remain separate exact server timestamps")
  try expect(AccountFormatting.date(balance.resetAt) != AccountFormatting.date(balance.expiresAt),
    "Expiration must never be substituted for an earlier quota reset")
  let expirationLabel = AccountFormatting.expiration(balance.expiresAt)
  try expect(expirationLabel.hasPrefix("Expires ") && !expirationLabel.contains("Reset"),
    "Expiration display must identify entitlement expiration rather than quota reset")
  let extra = windows[6]
  try expect(extra.kind == "extra_usage" && extra.used == 7.5 && extra.limit == nil && extra.remaining == 0,
    "Extra usage must distinguish real zero remaining from unknown limit")
  try expect(extra.unlimited == true && extra.enabled == false,
    "Unlimited and disabled flags must be preserved independently")
  try expect(extra.resetAt == nil && extra.expiresAt == "2026-10-03T01:02:03Z",
    "An expiration-only balance must retain an unknown quota reset")
  try expect(AccountFormatting.reset(extra.resetAt) == "Reset time unavailable",
    "Expiration-only balance must not display its expiration as a reset")
  let spend = windows[7]
  try expect(spend.kind == "spend" && spend.unit == "USD" && spend.used == 12.5 && spend.limit == 100,
    "Spend must retain provider-supplied counters and currency")
  try expect(spend.remaining == nil && spend.expiresAt == nil && spend.resetAt != nil,
    "Missing spend balance or expiration must not be inferred from a reported reset")
  try expect(AccountFormatting.expiration(spend.expiresAt) == "Expiration unavailable",
    "Unknown expiration must be labelled unavailable independently of known reset")
  try expect(AccountFormatting.expiration("not-a-date") == "Expiration unavailable",
    "Malformed expiration must not create a plausible expiration date")
}

private func safeLiveError(_ error: Error) -> String {
  guard let clientError = error as? BarClientError else {
    return "The AI Account Center connection or account request could not be completed."
  }
  switch clientError {
  case .status(let status, _): return "AI Account Center returned HTTP \(status)."
  default: return clientError.errorDescription ?? "The AI Account Center account request could not be completed."
  }
}

private func checkCachedWindowProvenance() throws {
  let legacy = try JSONDecoder().decode(AccountDashboard.self, from: dashboardJSON)
  try expect(legacy.accounts[0].windows.allSatisfy { $0.status == nil && $0.sampledAt == nil },
    "Older quota responses must decode missing per-window provenance as unknown")
  var object = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  var account = (object["accounts"] as! [[String: Any]])[0]
  let originalWindows = account["windows"] as! [[String: Any]]
  let originalSample = "2026-09-30T13:20:06.123Z"
  var retained = originalWindows[5]
  retained["status"] = "cached"
  retained["sampledAt"] = originalSample
  account["provider"] = "claude"
  account["status"] = "ok"
  account["fetchedAt"] = "2026-10-01T17:00:00Z"
  account["sampledAt"] = "2026-10-01T17:00:00Z"
  account["windows"] = [originalWindows[1], retained]
  object["accounts"] = [account]
  let decoded = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  let fresh = decoded.accounts[0].windows[0], cached = decoded.accounts[0].windows[1]
  try expect(fresh.status == nil && fresh.sampledAt == nil && fresh.usedPercent == 0,
    "Fresh core quota must not inherit cached optional-window metadata")
  try expect(cached.status == "cached" && cached.sampledAt == originalSample && cached.remaining == 40.25 && cached.used == 9.75,
    "Retained extras must preserve the original sample and actual fractional values")
  try expect(cached.resetAt == legacy.accounts[0].windows[5].resetAt && cached.expiresAt == legacy.accounts[0].windows[5].expiresAt,
    "Cached provenance must not change actual reset or expiration timestamps")
  let label = AccountFormatting.cachedSample(status: cached.status, sampledAt: cached.sampledAt)
  try expect(label?.hasPrefix("Cached · Sampled ") == true &&
    label != AccountFormatting.cachedSample(status: "cached", sampledAt: decoded.accounts[0].fetchedAt),
    "Cached Details must use the original window sample rather than the fresh account fetch")
  try expect(AccountFormatting.cachedSample(status: nil, sampledAt: originalSample) == nil &&
    AccountFormatting.cachedSample(status: "ok", sampledAt: originalSample) == nil,
    "Only explicit per-window cached status may display a Cached label")
  try expect(AccountFormatting.cachedSample(status: "cached", sampledAt: nil) == "Cached · Sample time unavailable" &&
    AccountFormatting.cachedSample(status: "cached", sampledAt: "invalid-date") == "Cached · Sample time unavailable",
    "Missing or malformed original samples must remain unavailable, without a fresh-date fallback")
}

private func checkProviderGrouping() throws {
  var object = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (object["accounts"] as! [[String: Any]])[0]
  func account(_ id: String, _ provider: String, _ status: String, _ date: String?, active: Bool = false) -> [String: Any] {
    var value = prototype
    value["id"] = id
    value["provider"] = provider
    value["status"] = status
    value["sampledAt"] = "invalid-date"
    value["fetchedAt"] = date.map { $0 as Any } ?? NSNull()
    value["isActive"] = active
    return value
  }
  let accounts = [
    account("qwen", "qwen", "cached", nil),
    account("codex-inactive", "codex", "ok", "2026-12-01T00:00:00Z"),
    account("claude-old-live", "claude", "ok", "2026-01-01T00:00:00Z"),
    account("claude-cached", "claude", "cached", "2027-01-01T00:00:00Z"),
    account("claude-signin", "claude", "needs_sign_in", nil),
    account("claude-current-live", "claude", "ok", "2026-09-01T00:00:00Z"),
    account("codex-active", "codex", "cached", "2026-01-01T00:00:00Z", active: true),
    account("future", "future-provider", "unavailable", nil),
  ]
  object["accounts"] = accounts
  let decoded = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  let groups = decoded.providerGroups
  try expect(groups.map(\.id) == ["claude", "codex", "qwen", "future-provider"],
    "Provider grouping must order only real groups without inventing absent providers")
  try expect(groups[0].accounts.count == 4 && groups[0].representative.id == "claude-current-live",
    "Claude grouping must preserve four accounts and prefer the freshest live sample over a newer cache")
  try expect(groups[1].representative.id == "codex-active",
    "Codex glance must represent the actually active runtime even when another account has newer quota")
  try expect(groups.flatMap(\.accounts).count == accounts.count,
    "Grouping must preserve every original account")
  try expect(groups[0].primaryWindows.map(\.key) == ["unknown", "zero", "full"],
    "Primary glance must preserve actual server window order and cap only the glance")
  try expect(groups[0].supplementaryWindows.map(\.key) == ["balance", "extra"],
    "Balances and extra usage must remain available separately")
  try expect(groups[0].representative.windows.count == 9,
    "Collapsed provider selection must not drop detail windows")
  try expect(groups[1].statusLabel == "Cached" && groups[0].statusLabel == "Live",
    "Provider status must describe the selected sample rather than claim every account is online")
}

private func checkVisibleUsageWindows() throws {
  let original = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (original["accounts"] as! [[String: Any]])[0]
  func window(_ key: String, _ label: String, _ values: [String: Any] = [:]) -> [String: Any] {
    var result: [String: Any] = [
      "key": key, "label": label,
      "usedPercent": NSNull(), "remainingPercent": NSNull(), "resetAt": NSNull(),
      "windowMinutes": NSNull(), "used": NSNull(), "limit": NSNull(), "unit": NSNull(),
    ]
    for (key, value) in values { result[key] = value }
    return result
  }
  func accountObject(_ id: String, _ provider: String, _ windows: [[String: Any]], plan: String? = nil) -> [String: Any] {
    var result = prototype
    result["id"] = id
    result["provider"] = provider
    result["plan"] = plan.map { $0 as Any } ?? NSNull()
    result["windows"] = windows
    return result
  }
  func decodeAccount(_ object: [String: Any]) throws -> DashboardAccount {
    try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let common = [
    window("chat_pass", "Quota", ["usedPercent": 20]),
    window("label-matched", "Chat Pass", ["usedPercent": 30]),
    window("five_hour", "5-hour", ["windowMinutes": 300]),
    window("weekly", "Weekly", ["windowMinutes": 10080]),
    window("plan_subscription", "Subscription"),
    window("subscription", "Entitlement"),
    window("plan-label-matched", "Plan subscription"),
    window("reset-packs-5h", "Five-hour reset packs", ["remaining": 0, "unit": "packs"]),
    window("reset-packs-weekly", "Weekly reset packs", ["remaining": 0, "unit": "packs"]),
  ]
  let rawKeys = common.map { $0["key"] as! String }
  let pro = try decodeAccount(accountObject("codex-pro", "codex", common, plan: "ChatGPT Pro"))
  try expect(pro.visibleWindows.map(\.key) == rawKeys.filter { !["chat_pass", "label-matched", "five_hour"].contains($0) },
    "Codex Pro presentation must hide ChatPass and an unsupplied five-hour window while keeping other data")
  try expect(pro.windows.map(\.key) == rawKeys && pro.windows[0].usedPercent == 20,
    "Presentation filtering must preserve every raw Codex window and actual percentage")
  let zeroFiveHour = window("five_hour", "5-hour", ["windowMinutes": 300, "usedPercent": 0, "remainingPercent": 100])
  for plan in ["Plus", "Pro"] {
    let actual = try decodeAccount(accountObject("codex-\(plan)", "codex", [zeroFiveHour], plan: plan))
    try expect(actual.visibleWindows.count == 1 && actual.visibleWindows[0].usedPercent == 0 &&
      actual.visibleWindows[0].remainingPercent == 100,
      "A real zero-used five-hour quota must remain visible for Plus and Pro")
  }
  let plusUnknown = try decodeAccount(accountObject("codex-plus-unknown", "codex", [common[2]], plan: "Plus"))
  try expect(plusUnknown.visibleWindows.count == 1,
    "The empty-five-hour suppression must be scoped to Pro rather than remove Plus data")
  let qwen = try decodeAccount(accountObject("qwen", "qwen", common))
  try expect(qwen.visibleWindows.map(\.key) == rawKeys.filter { !["plan_subscription", "subscription", "plan-label-matched"].contains($0) },
    "Qwen must suppress subscription metadata by actual subscription key or plan-subscription label")
  try expect(qwen.windows.map(\.key) == rawKeys,
    "Qwen presentation must preserve original subscription fields for raw data consumers")

  let packs = [
    window("reset-packs-5h", "Five-hour reset packs", ["remaining": 0, "unit": "packs"]),
    window("reset-packs-weekly", "Weekly reset packs", ["remaining": 0, "unit": "packs"]),
    window("reset-packs-empty", "Reset packs"),
    window("five-hour", "Five-hour", ["usedPercent": 0, "remainingPercent": 100]),
    window("weekly", "Weekly", ["usedPercent": 5]),
    window("reset-packs-5h-positive", "Reset packs", ["remaining": 2, "unit": "packs"]),
    window("pack-individual", "Individual reset pack", ["remaining": 0, "expiresAt": "2026-12-31T23:59:59Z", "unit": "packs"]),
  ]
  let zai = try decodeAccount(accountObject("zai", "zai", packs))
  try expect(zai.visibleWindows.map(\.key) == ["five-hour", "weekly", "reset-packs-5h-positive", "pack-individual"],
    "Z.ai must hide zero reset-pack summaries and retain real usage and individual pack details")
  try expect(zai.windows.count == packs.count && zai.windows[0].remaining == 0 &&
    zai.windows[6].expiresAt == "2026-12-31T23:59:59Z",
    "Z.ai filtering must preserve zero summary counts and exact individual expiration in raw data")
  let positiveSummary = try decodeAccount(accountObject("zai-positive", "zai", [
    window("reset-packs-5h", "Five-hour reset packs", ["remaining": 2, "unit": "packs"]),
    window("reset-packs-weekly", "Weekly reset packs", ["remaining": 1, "unit": "packs"]),
  ]))
  try expect(positiveSummary.visibleWindows.map(\.remaining) == [2, 1],
    "Positive Z.ai reset-pack summary counts must remain visible with actual values")
  let timedSummary = try decodeAccount(accountObject("zai-timed", "zai", [
    window("reset-packs-5h", "Five-hour reset packs", ["remaining": 0, "resetAt": "2026-12-31T01:02:03Z"]),
  ]))
  try expect(timedSummary.visibleWindows.count == 1 && timedSummary.visibleWindows[0].resetAt == "2026-12-31T01:02:03Z",
    "A reset-pack summary with actual timing detail must not be hidden solely because its count is zero")
  let usedUp = try decodeAccount(accountObject("zai-used-up", "zai", [
    window("reset-packs-5h", "5-hour reset packs", ["remaining": 0, "used": 5, "limit": 5, "unit": "packs"]),
    window("reset-packs-weekly", "Weekly reset packs", ["remaining": 0, "used": 0, "limit": 0, "unit": "packs"]),
  ]))
  try expect(usedUp.visibleWindows.map(\.key) == ["reset-packs-5h"],
    "A Z.ai reset-pack roll-up whose packs were all used stays visible; one with no packs at all hides")
  for provider in ["claude", "cursor", "muse", "kimi-code", "opencode-go"] {
    let untouched = try decodeAccount(accountObject(provider, provider, common, plan: "Pro"))
    try expect(untouched.visibleWindows.map(\.key) == rawKeys && untouched.windows.count == common.count,
      "Codex, Qwen, and Z.ai presentation rules must not filter other providers with similarly named windows")
  }
  let claudeModelWindows = [
    window("five_hour", "Five-hour usage", ["usedPercent": 12]),
    window("seven_day", "Weekly usage", ["usedPercent": 34]),
    window("seven_day_opus", "Weekly Opus usage", ["usedPercent": 56]),
    window("seven_day_fable", "Weekly Fable usage", ["usedPercent": 0, "resetAt": "2026-10-08T12:00:00Z"]),
  ]
  let maxClaude = try decodeAccount(accountObject("claude-max", "claude", claudeModelWindows, plan: "Max"))
  try expect(maxClaude.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_fable"] &&
    maxClaude.compactWindows.last?.usedPercent == 0 && maxClaude.compactWindows.last?.resetAt == "2026-10-08T12:00:00Z",
    "Claude Max must display the real Fable quota, exact zero usage/reset, without aliasing Opus")
  let maxWithoutFable = try decodeAccount(accountObject("claude-max-no-fable", "claude", Array(claudeModelWindows.prefix(3)), plan: "Max"))
  try expect(!maxWithoutFable.compactWindows.contains { $0.key == "seven_day_fable" },
    "No Claude Fable quota may be manufactured when absent")
  let proClaude = try decodeAccount(accountObject("claude-pro", "claude", claudeModelWindows, plan: "Pro"))
  try expect(proClaude.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_fable"],
    "A reported Fable window keeps its compact slot on a Pro row too; scoped spill stays in details")
  let goOne = accountObject("go-account-one", "opencode-go", [
    window("go-first-hourly", "Hourly", ["usedPercent": 10, "remainingPercent": 90, "resetAt": "2026-12-31T01:00:00Z"]),
  ])
  let goTwo = accountObject("go-account-two", "opencode-go", [
    window("go-second-weekly", "Weekly", ["usedPercent": 80, "remainingPercent": 20, "resetAt": "2027-01-07T02:00:00Z"]),
  ])
  var goDashboardObject = original
  goDashboardObject["accounts"] = [goOne, goTwo]
  let goDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject))
  let groups = goDashboard.providerGroups
  try expect(groups.count == 1 && groups[0].accounts.map(\.id) == ["go-account-one", "go-account-two"],
    "Provider grouping must preserve distinct OpenCode Go accounts")
  try expect(groups[0].accounts[0].visibleWindows[0].key == "go-first-hourly" &&
    groups[0].accounts[0].visibleWindows[0].usedPercent == 10 &&
    groups[0].accounts[1].visibleWindows[0].key == "go-second-weekly" &&
    groups[0].accounts[1].visibleWindows[0].usedPercent == 80 &&
    groups[0].accounts[1].visibleWindows[0].resetAt == "2027-01-07T02:00:00Z",
    "OpenCode Go accounts must retain their own windows, usage, and exact reset data after grouping")
  var goOneNamed = goOne
  goOneNamed["label"] = "Account 2"; goOneNamed["email"] = NSNull(); goOneNamed["plan"] = "go"
  goOneNamed["status"] = "ok"; goOneNamed["sampledAt"] = "2026-12-31T00:00:00Z"
  var goTwoNamed = goTwo
  goTwoNamed["label"] = "Account 3"; goTwoNamed["email"] = NSNull(); goTwoNamed["plan"] = "go"
  goTwoNamed["status"] = "cached"; goTwoNamed["sampledAt"] = "2026-12-30T23:58:00Z"
  var goUnavailable = accountObject("go-account-off", "opencode-go", [])
  goUnavailable["label"] = "Account 4"; goUnavailable["email"] = NSNull(); goUnavailable["status"] = "unavailable"
  goDashboardObject["accounts"] = [goOneNamed, goTwoNamed, goUnavailable]
  let rowsDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject))
  let goRows = rowsDashboard.providerGroups.flatMap(\.trayRows)
  try expect(goRows.map(\.id) == ["opencode-go|go-account-one", "opencode-go|go-account-two", "opencode-go|go-account-off"]
    && goRows.allSatisfy { $0.isAccountRow && $0.provider == "opencode-go" && $0.accounts.count == 1 },
    "Every OpenCode Go account must be its own tray row")
  try expect(goRows[0].representative.glanceWindows.map(\.key) == ["go-first-hourly"]
    && goRows[1].representative.glanceWindows.map(\.key) == ["go-second-weekly"]
    && goRows[1].representative.glanceWindows[0].resetAt == "2027-01-07T02:00:00Z",
    "Each OpenCode Go row must show its own meters and exact reset")
  let at = AccountFormatting.date("2026-12-31T00:01:00Z")!
  try expect(goRows[0].meta(now: at) == "Account 2 · Live 1m ago"
    && goRows[1].meta(now: at) == "Account 3 · Cached 3m ago"
    && goRows[2].meta(now: at) == "Account 4 · Unavailable"
    && goRows[0].accountHelp.hasPrefix("OpenCode Go Account 2 (Go) usage details"),
    "An OpenCode Go row must name its account, plan and own status, never \"1 of N\": \(goRows.map { $0.meta(now: at) })")
  let goOnlyVisible = goOneNamed
  var goHiddenNamed = goTwoNamed
  goHiddenNamed["trayHidden"] = true
  var goHiddenUnavailable = goUnavailable
  goHiddenUnavailable["trayHidden"] = true
  goDashboardObject["accounts"] = [goOnlyVisible, goHiddenNamed, goHiddenUnavailable]
  let singleGoDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject))
  let singleGoRows = singleGoDashboard.providerGroups.flatMap(\.trayRows)
  try expect(singleGoRows.map(\.id) == ["opencode-go|go-account-one"]
    && singleGoRows[0].isAccountRow
    && singleGoRows[0].accounts.map(\.id) == ["go-account-one"]
    && singleGoRows[0].meta(now: at) == "Account 2 · Live 1m ago",
    "One OpenCode Go account left after tray hides keeps its account row id and label: \(singleGoRows.map { $0.id }) \(singleGoRows.map { $0.meta(now: at) })")
  var keyRow = goOneNamed
  keyRow["id"] = "opencode-go:usage:beadcafe"; keyRow["label"] = "OpenCode Go beadcafe"
  var named = goTwoNamed
  named["label"] = "Key beadcafe"
  goDashboardObject["accounts"] = [keyRow, named]
  let keyRows = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject)).providerGroups.flatMap(\.trayRows)
  try expect(keyRows.map { $0.accountMeta(now: at)?.who } == ["beadcafe", "beadcafe"]
    && keyRows[1].accountHelp.hasPrefix("OpenCode Go Key beadcafe"),
    "A per-key row's line keeps the digest and never repeats the title: \(keyRows.map { $0.accountMeta(now: at)?.who ?? "" })")
  goDashboardObject["accounts"] = [goOneNamed, goTwoNamed, goUnavailable]
  try expect(!goRows.contains { $0.meta(now: at).contains(" of ") },
    "No OpenCode Go row may collapse the other accounts into \"1 of N\"")
  try expect(rowsDashboard.providerGroups.map(\.id) == ["opencode-go"],
    "The provider list (menu-bar picker, hiding) still names OpenCode Go once")
  var kimiOne = accountObject("kimi-one", "kimi-code", []), kimiTwo = accountObject("kimi-two", "kimi-code", [])
  kimiOne["status"] = "ok"; kimiTwo["status"] = "ok"
  goDashboardObject["accounts"] = [kimiOne, kimiTwo]
  let kimi = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: goDashboardObject))
  try expect(kimi.providerGroups.flatMap(\.trayRows).map(\.id) == ["kimi-code"]
    && kimi.providerGroups[0].trayRows[0].accounts.count == 2,
    "Providers not listed account by account keep one representative row")
  var mistralOne = accountObject("mistral:acct:first", "mistral", [
    ["key": "vibe-monthly", "label": "Vibe monthly", "kind": "rate_limit", "usedPercent": 0.01, "used": 0.02, "limit": 299.8, "unit": "USD", "resetAt": "2027-01-28T00:00:00Z"],
    ["key": "api-monthly", "label": "API monthly", "kind": "spend", "usedPercent": 0.0, "used": 0.0, "limit": 30.0, "unit": "USD", "resetAt": "2027-01-28T00:00:00Z"],
  ])
  mistralOne["providerLabel"] = "Mistral Vibe"; mistralOne["label"] = "first@example.com"; mistralOne["email"] = NSNull()
  mistralOne["plan"] = "Individual"; mistralOne["status"] = "ok"; mistralOne["sampledAt"] = "2026-12-31T00:00:00Z"
  var mistralTwo = accountObject("mistral:acct:second", "mistral", [
    ["key": "vibe-monthly", "label": "Vibe monthly", "kind": "rate_limit", "usedPercent": 0.37, "used": 1.11, "limit": 299.8, "unit": "USD", "resetAt": "2027-01-31T00:00:00Z"],
    ["key": "api-monthly", "label": "API monthly", "kind": "spend", "usedPercent": 0.0, "used": 0.0, "limit": 14.99, "unit": "USD", "resetAt": "2027-01-31T00:00:00Z"],
  ])
  mistralTwo["providerLabel"] = "Mistral Vibe"; mistralTwo["label"] = "second@example.com"; mistralTwo["email"] = NSNull()
  mistralTwo["plan"] = "Individual"; mistralTwo["status"] = "cached"; mistralTwo["sampledAt"] = "2026-12-30T23:58:00Z"
  goDashboardObject["accounts"] = [mistralOne, mistralTwo]
  let mistralDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject))
  let mistralRows = mistralDashboard.providerGroups.flatMap(\.trayRows)
  try expect(mistralRows.map(\.id) == ["mistral|mistral:acct:first", "mistral|mistral:acct:second"]
    && mistralRows.allSatisfy { $0.isAccountRow && $0.provider == "mistral" && $0.accounts.count == 1 },
    "Every Mistral Vibe account must be its own tray row")
  try expect(mistralRows[0].representative.glanceWindows.map(\.key) == ["vibe-monthly"]
    && mistralRows[1].representative.glanceWindows.map(\.key) == ["vibe-monthly"]
    && mistralRows[1].representative.glanceWindows[0].resetAt == "2027-01-31T00:00:00Z",
    "Each Mistral Vibe row must show its own Vibe monthly meter and reset")
  try expect(mistralRows[0].meta(now: at) == "first · Live 1m ago"
    && mistralRows[1].meta(now: at) == "second · Cached 3m ago"
    && mistralRows[0].accountHelp.hasPrefix("Mistral Vibe first@example.com (Individual) usage details")
    && !mistralRows.contains { $0.meta(now: at).contains(" of ") },
    "A Mistral Vibe row must name its account, plan and status, never \"1 of N\": \(mistralRows.map { $0.meta(now: at) })")
  try expect(mistralDashboard.providerGroups.map(\.id) == ["mistral"],
    "The provider list still names Mistral Vibe once")
  var mistralSecondHidden = mistralTwo
  mistralSecondHidden["trayHidden"] = true
  goDashboardObject["accounts"] = [mistralOne, mistralSecondHidden]
  let singleMistralRows = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject)).providerGroups.flatMap(\.trayRows)
  try expect(singleMistralRows.map(\.id) == ["mistral|mistral:acct:first"]
    && singleMistralRows[0].isAccountRow
    && singleMistralRows[0].accounts.map(\.id) == ["mistral:acct:first"]
    && singleMistralRows[0].meta(now: at) == "first · Live 1m ago",
    "One Mistral Vibe account left after tray hides keeps its account row id and label")

  var nexusHealthy = accountObject("nexus:acct:home", "nexus", [
    ["key": "5h", "label": "5 hours", "kind": "rate_limit", "usedPercent": 12.5, "remainingPercent": 87.5, "windowMinutes": 300.0, "resetAt": "2027-01-02T22:00:00Z"],
    ["key": "monthly", "label": "Monthly", "kind": "rate_limit", "usedPercent": 3.25, "remainingPercent": 96.75, "resetAt": "2027-02-02T17:00:00Z"],
  ])
  nexusHealthy["providerLabel"] = "Nexus"; nexusHealthy["label"] = "Home"; nexusHealthy["email"] = "home@example.com"
  nexusHealthy["plan"] = "pro"; nexusHealthy["status"] = "ok"; nexusHealthy["sampledAt"] = "2026-12-31T00:00:00Z"
  var nexusAtLimit = accountObject("nexus:acct:work", "nexus", [
    ["key": "5h", "label": "5 hours", "kind": "rate_limit", "usedPercent": 100.0, "remainingPercent": 0.0, "windowMinutes": 300.0, "resetAt": "2027-01-02T22:00:00Z"],
    ["key": "monthly", "label": "Monthly", "kind": "rate_limit", "usedPercent": 62.0, "remainingPercent": 38.0, "resetAt": "2027-02-02T17:00:00Z"],
  ])
  nexusAtLimit["providerLabel"] = "Nexus"; nexusAtLimit["label"] = "Work"; nexusAtLimit["email"] = "work@example.com"
  nexusAtLimit["plan"] = "pro"; nexusAtLimit["status"] = "ok"; nexusAtLimit["sampledAt"] = "2026-12-30T23:59:00Z"
  var nexusUnavailable = accountObject("nexus:acct:backup", "nexus", [])
  nexusUnavailable["providerLabel"] = "Nexus"; nexusUnavailable["label"] = "Backup"; nexusUnavailable["email"] = NSNull()
  nexusUnavailable["plan"] = NSNull(); nexusUnavailable["status"] = "unavailable"; nexusUnavailable["sampledAt"] = NSNull()
  goDashboardObject["accounts"] = [nexusHealthy, nexusAtLimit, nexusUnavailable]
  let nexusDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: goDashboardObject))
  let nexusRows = nexusDashboard.providerGroups.flatMap(\.trayRows)
  try expect(nexusRows.map(\.id) == ["nexus|nexus:acct:home", "nexus|nexus:acct:work", "nexus|nexus:acct:backup"]
    && nexusRows.allSatisfy { $0.isAccountRow && $0.provider == "nexus" && $0.accounts.count == 1 },
    "Every Nexus account must be its own tray row")
  try expect(nexusRows[0].representative.glanceWindows.map(\.key) == ["5h", "monthly"]
    && nexusRows[1].representative.glanceWindows.first?.usedPercent == 100.0
    && nexusRows[2].representative.glanceWindows.isEmpty,
    "Nexus rows must carry healthy, at-limit, and unavailable states")
  try expect(nexusRows[0].meta(now: at) == "home · Live 1m ago"
    && nexusRows[2].meta(now: at) == "Backup · Unavailable",
    "Nexus row metadata mismatch: \(nexusRows.map { $0.meta(now: at) })")
}

private func checkCodexCompactFullDashboardDTO() throws {
  let sourceRoot = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
  let packageRoot = URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true)
  let candidates = [sourceRoot, packageRoot].map {
    $0.appendingPathComponent("Tests/Fixtures/codex-compact-full-dto.json")
  }
  guard let fixtureURL = candidates.first(where: { FileManager.default.fileExists(atPath: $0.path) }) else {
    throw CheckFailure(description: "Full Codex DTO fixture is missing from the source checkout or package root")
  }
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: Data(contentsOf: fixtureURL))
  try expect(dashboard.schemaVersion == 1 && dashboard.accounts.count == 11 &&
    dashboard.updatedAt == "2026-10-01T10:00:00.123Z" && dashboard.settings?.validatedInterval == 120,
    "The complete offline dashboard DTO must retain its accounts, schema, update time, and refresh settings")
  try expect(dashboard.accounts.allSatisfy { $0.identity.hasSuffix("@example.invalid") },
    "The full-dashboard fixture must contain only synthetic account identities")
  func account(_ id: String) throws -> DashboardAccount {
    guard let value = dashboard.accounts.first(where: { $0.id == id }) else {
      throw CheckFailure(description: "Full dashboard fixture is missing account \(id)")
    }
    return value
  }

  let plus = try account("codex-plus-core")
  let rawKeys = ["additional_requests", "seven_day", "chat_pass_additional", "five_hour",
    "weekly", "additional_credits", "label_only_additional"]
  try expect(plus.windows.map(\.key) == rawKeys && plus.isActive &&
    plus.capabilities.codexProfile == "codex-plus-core",
    "Full DTO decoding must preserve source order, active identity, capabilities, and all raw additional windows")
  try expect(plus.visibleWindows.map(\.key) == ["additional_requests", "seven_day", "five_hour", "weekly", "additional_credits"],
    "Details must retain generic and supplementary Codex windows while hiding ChatPass by key and label")
  let compact = plus.compactWindows
  try expect(compact.map(\.key) == ["five_hour", "seven_day"],
    "Codex compact bars must order exact five_hour then seven_day even when a generic 300-minute extra precedes reversed core windows")
  try expect(compact[0].usedPercent == 0 && compact[0].remainingPercent == 100 &&
    compact[0].used == 0 && compact[0].limit == 100 && compact[0].resetAt == "2026-10-01T15:00:00.789Z" &&
    compact[1].usedPercent == 24 && compact[1].resetAt == "2026-10-08T10:00:00.123Z",
    "Compact Codex bars must retain exact reported zero usage, counters, percentages, and each canonical reset")
  let rawExtra = plus.windows[0], visibleExtra = plus.visibleWindows[0]
  try expect(rawExtra.key == "additional_requests" && visibleExtra.key == rawExtra.key &&
    rawExtra.windowMinutes == 300 && rawExtra.usedPercent == 0 && rawExtra.used == 0 &&
    rawExtra.resetAt == "2026-10-01T14:31:00.125Z" && visibleExtra.usedPercent == 0 && visibleExtra.remainingPercent == 100 &&
    visibleExtra.used == 0 && visibleExtra.limit == 100 && visibleExtra.remaining == 100 &&
    visibleExtra.kind == "usage" && visibleExtra.enabled == true && visibleExtra.unit == "requests" &&
    visibleExtra.resetAt == "2026-10-01T14:31:00.125Z" && visibleExtra.status == "cached" &&
    visibleExtra.sampledAt == "2026-09-30T23:59:00.456Z",
    "The generic 300-minute extra must keep its actual values and cached provenance in raw and visible Details")
  try expect(plus.windows[2].usedPercent == 41 && plus.windows[6].usedPercent == 52 &&
    !compact.contains { $0.key == "chat_pass_additional" || $0.key == "label_only_additional" },
    "ChatPass extras must remain raw evidence without becoming visible compact bars")
  try expect(plus.visibleWindows.last?.remaining == 8.75 &&
    plus.visibleWindows.last?.expiresAt == "2026-12-31T23:59:59Z",
    "Codex credits must retain independent balance and expiration in Details")

  let unknownPro = try account("codex-pro-unknown")
  try expect(unknownPro.windows.map(\.key) == ["additional_requests", "five_hour", "seven_day", "chat_pass_additional"] &&
    unknownPro.windows[1].usedPercent == nil && unknownPro.windows[1].remainingPercent == nil &&
    unknownPro.windows[1].resetAt == "2026-10-01T15:00:00Z" &&
    unknownPro.visibleWindows.map(\.key) == ["additional_requests", "seven_day"] &&
    unknownPro.compactWindows.map(\.key) == ["seven_day"],
    "Pro must filter a genuinely unknown five_hour value even when it has timing, without borrowing a populated 300-minute extra")
  let absentPro = try account("codex-pro-absent")
  try expect(absentPro.visibleWindows.map(\.key) == ["additional_requests", "weekly", "seven_day"] &&
    absentPro.compactWindows.map(\.key) == ["seven_day"],
    "A missing Pro five_hour core must remain missing while generic and weekly-alias windows stay in Details")
  let missingWeekly = try account("codex-missing-weekly")
  try expect(missingWeekly.visibleWindows.map(\.key) == ["weekly", "additional_requests", "five_hour"] &&
    missingWeekly.compactWindows.map(\.key) == ["five_hour"],
    "A missing seven_day core must not fall back to a weekly alias or another duration")
  let aliases = try account("codex-aliases-only")
  let aliasKeys = ["additional_requests", "five-hour", "Five_Hour", "5h", "weekly", "Seven_Day",
    "duration_only_week", "label_only_core", "label_only_week", "seven-day"]
  try expect(aliases.windows.map(\.key) == aliasKeys && aliases.visibleWindows.map(\.key) == aliasKeys &&
    aliases.compactWindows.isEmpty,
    "With neither exact core key, Codex compact bars must stay empty; duration, labels, case, punctuation, 5h, and weekly aliases are Details only")
  let hiddenCore = try account("codex-hidden-core")
  try expect(hiddenCore.windows.map(\.key) == ["additional_requests", "five_hour", "seven_day"] &&
    hiddenCore.visibleWindows.map(\.key) == ["additional_requests"] && hiddenCore.compactWindows.isEmpty,
    "Canonical key matching must use visibleWindows so ChatPass-labelled core windows remain hidden with no extra-window fallback")
  let unknownPlus = try account("codex-plus-unknown")
  try expect(unknownPlus.visibleWindows.map(\.key) == ["additional_requests", "seven_day", "five_hour"] &&
    unknownPlus.compactWindows.map(\.key) == ["five_hour", "seven_day"] &&
    unknownPlus.compactWindows[0].usedPercent == nil && unknownPlus.compactWindows[0].remainingPercent == nil,
    "Plus must retain its genuinely unknown exact five_hour core without inventing usage or substituting generic values")

  let claude = try account("claude-max-fable")
  try expect(claude.windows.map(\.key) == ["five_hour", "seven_day", "seven_day_opus", "seven_day_fable"] &&
    claude.visibleWindows.count == 4 && claude.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_fable"] &&
    claude.compactWindows.last?.usedPercent == 0 && claude.compactWindows.last?.resetAt == "2026-10-08T12:00:00Z",
    "The Codex compact selection must preserve Claude Max's genuine zero-used Fable preference and complete model details")
  let cursor = try account("cursor-unaffected")
  try expect(cursor.visibleWindows.map(\.key) == cursor.windows.map(\.key) &&
    cursor.compactWindows.map(\.key) == ["additional_requests", "seven_day", "five_hour"] &&
    cursor.visibleWindows.contains { $0.key == "chat_pass_additional" } &&
    cursor.visibleWindows.contains { $0.key == "label_only_additional" },
    "Other-provider compact ordering and ChatPass-named Details must remain unaffected by Codex rules")
  let qwen = try account("qwen-subscription")
  try expect(qwen.windows.count == 3 && qwen.visibleWindows.map(\.key) == ["five_hour", "seven_day"] &&
    qwen.compactWindows.map(\.key) == ["five_hour", "seven_day"] && qwen.compactWindows[0].usedPercent == 0,
    "Qwen must preserve raw subscription metadata while keeping its own visibility rule and genuine zero usage")
  let zai = try account("zai-reset-packs")
  try expect(zai.windows.count == 5 && zai.visibleWindows.map(\.key) == ["five-hour", "weekly", "pack-individual"] &&
    zai.compactWindows.map(\.key) == ["five-hour", "weekly", "pack-individual"] &&
    zai.visibleWindows.last?.remaining == 0 && zai.visibleWindows.last?.expiresAt == "2026-12-31T23:59:59Z",
    "Z.ai must retain its own zero-summary filtering, alias-key compact windows, and real individual-pack expiration")
  let codexGroup = dashboard.providerGroups.first(where: { $0.id == "codex" })
  try expect(dashboard.providerGroups.flatMap(\.accounts).count == dashboard.accounts.count &&
    codexGroup?.representative.id == plus.id &&
    codexGroup?.representative.compactWindows.map(\.key) == ["five_hour", "seven_day"],
    "Provider grouping must preserve every account, the active Codex identity, and its exact account compact cores")
}


private func checkClaudeSignInNeeded() throws {
  var object = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (object["accounts"] as! [[String: Any]])[0]
  func claude(_ id: String, _ signIn: Any?, platforms: [String] = ["mac", "windows"]) -> [String: Any] {
    var value = prototype
    value["id"] = "claude:\(id)"
    value["provider"] = "claude"
    value["email"] = "\(id)@example.com"
    var caps = prototype["capabilities"] as! [String: Any]
    caps["claudeProfileId"] = id
    caps["claudePlatforms"] = platforms
    value["capabilities"] = caps
    if let signIn { value["signInNeeded"] = signIn } else { value.removeValue(forKey: "signInNeeded") }
    return value
  }
  object["accounts"] = [
    claude("fake-a", ["windows"]), claude("fake-b", ["windows", "mac", 7, "ubuntu"]), claude("fake-c", "windows"),
    claude("fake-d", ["windows"], platforms: ["mac"]), claude("fake-e", nil), claude("fake-f", NSNull()),
  ]
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  let byID = Dictionary(uniqueKeysWithValues: dashboard.accounts.map { ($0.id, $0) })
  try expect(byID["claude:fake-a"]?.signInNeededText == "Sign-in needed on Windows"
    && byID["claude:fake-b"]?.signInNeededText == "Sign-in needed on Mac and Windows",
    "A Claude row names each computer that needs a sign-in, Mac first")
  try expect(byID["claude:fake-c"]?.signInNeededText == nil && byID["claude:fake-d"]?.signInNeededText == nil
    && byID["claude:fake-e"]?.signInNeededText == nil && byID["claude:fake-f"]?.signInNeededText == nil,
    "A malformed, missing or null signInNeeded, or a computer the profile cannot open on, names nothing")
  try expect(byID["claude:fake-a"]!.claudeOpenHelp("windows")
    .hasPrefix("Claude Desktop needs a sign-in on Windows. Open shows the Claude Desktop sign-in window")
    && byID["claude:fake-a"]!.claudeOpenHelp("windows").hasSuffix("Claude Code sign-ins are checked separately.")
    && byID["claude:fake-a"]!.claudeOpenHelp("mac") == "Open fake-a@example.com in Claude on Mac",
    "The Open tip says what Open will show on the computer that needs a sign-in")
}

private func checkDashboardAdditions() throws {
  var object = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (object["accounts"] as! [[String: Any]])[0]
  func account(_ id: String, _ provider: String, active: Bool = false, capabilities: [String: Any] = [:]) -> [String: Any] {
    var value = prototype
    value["id"] = id
    value["provider"] = provider
    value["isActive"] = active
    var caps = prototype["capabilities"] as! [String: Any]
    for (key, item) in capabilities { caps[key] = item }
    value["capabilities"] = caps
    return value
  }
  object["accounts"] = [
    account("claude-a", "claude"), account("codex-a", "codex", active: true),
    account("agy-a", "antigravity", active: true, capabilities: ["antigravityProfileId": "agy-a", "antigravityHostIds": ["ubuntu"]]),
    account("agy-b", "antigravity", capabilities: ["antigravityProfileId": "agy-b", "antigravityHostIds": ["ubuntu"]]),
    account("agy-c", "antigravity", capabilities: ["antigravityProfileId": "../c", "antigravityHostIds": ["ubuntu"]]),
    account("agy-d", "antigravity", capabilities: ["antigravityProfileId": "agy-d", "antigravityHostIds": ["mac"]]),
    account("kimi-a", "kimi-code"), account("cursor-a", "cursor"),
  ]
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  try expect(dashboard.hiddenProviders.isEmpty && dashboard.visibleAccounts.count == 8,
    "Without hidden providers in the DTO, every provider stays visible")
  try expect(dashboard.providerGroups.map(\.id) == ["claude", "codex", "antigravity", "cursor", "kimi-code"],
    "Tray order must place Antigravity after Codex, then the other providers")
  var oneHiddenAgy = object
  oneHiddenAgy["accounts"] = (object["accounts"] as! [[String: Any]]).filter { ["agy-a", "agy-b"].contains($0["id"] as! String) }
    .map { row -> [String: Any] in
      var row = row
      if row["id"] as? String == "agy-a" { row["trayHidden"] = true }
      return row
    }
  let oneHidden = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: oneHiddenAgy))
  try expect(oneHidden.visibleAccounts.filter { $0.provider == "antigravity" }.map(\.id) == ["agy-b"]
    && oneHidden.accounts.filter { $0.provider == "antigravity" }.count == 2,
    "Hiding one of two Antigravity accounts in the tray lists only the other")

  var hidden = object
  hidden["hiddenProviders"] = ["kimi-code"]
  let topLevel = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: hidden))
  try expect(topLevel.hiddenProviders == ["kimi-code"] && topLevel.visibleAccounts.contains { $0.provider == "kimi-code" }
    && topLevel.providerGroups.contains { $0.id == "kimi-code" } && topLevel.accounts.count == 8,
    "A provider hidden only on the dashboard stays in the tray")
  var inSettings = object
  inSettings["settings"] = ["refreshIntervalSeconds": 60, "hiddenProviders": ["cursor"], "trayHiddenProviders": ["kimi-code"]]
  let fromSettings = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: inSettings))
  try expect(fromSettings.hiddenProviders == ["cursor"] && fromSettings.trayHiddenProviders == ["kimi-code"]
    && fromSettings.settings?.validatedInterval == 60
    && !fromSettings.visibleAccounts.contains { $0.provider == "kimi-code" }
    && fromSettings.visibleAccounts.contains { $0.provider == "cursor" }
    && !fromSettings.providerGroups.contains { $0.id == "kimi-code" } && fromSettings.accounts.count == 8,
    "settings.trayHiddenProviders closes the provider up in the tray; the dashboard list does not, and raw accounts stay")
  var flagged = object
  flagged["providers"] = [["id": "cursor", "label": "Cursor", "order": 3, "visible": false, "trayVisible": false],
    ["id": "kimi-code", "visible": false], ["id": 7, "trayVisible": "no"], "junk"]
  let fromProviders = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: flagged))
  try expect(fromProviders.trayHiddenProviders == ["cursor"] && fromProviders.providers.count == 2
    && !fromProviders.visibleAccounts.contains { $0.provider == "cursor" }
    && fromProviders.visibleAccounts.contains { $0.provider == "kimi-code" },
    "providers[].trayVisible false hides in the tray; a missing trayVisible is visible; malformed entries are skipped")
  let base = object["accounts"] as! [[String: Any]]
  let ids = base.prefix(4).map { $0["id"] as! String }
  let combos: [(Bool, Bool)] = [(false, false), (true, false), (false, true), (true, true)]
  var fourWays = object
  fourWays["accounts"] = base.enumerated().map { index, account -> [String: Any] in
    var row = account
    if index < combos.count { row["hidden"] = combos[index].0; row["trayHidden"] = combos[index].1 }
    return row
  }
  let perAccount = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: fourWays))
  let shown = Set(perAccount.visibleAccounts.map(\.id))
  try expect(shown.contains(ids[0]) && shown.contains(ids[1]) && !shown.contains(ids[2]) && !shown.contains(ids[3])
    && perAccount.visibleAccounts.count == 6 && perAccount.accounts.count == 8
    && perAccount.trayHiddenAccounts.map(\.id) == [ids[2], ids[3]],
    "Each account follows only its own Show in tray: shown in both and dashboard-hidden stay, tray-hidden and both-hidden go")
  var dashboardHidden = object
  dashboardHidden["accounts"] = base.map { account -> [String: Any] in var row = account; row["hidden"] = true; return row }
  let onlyDashboard = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: dashboardHidden))
  try expect(onlyDashboard.visibleAccounts.count == 8 && onlyDashboard.trayHiddenAccounts.isEmpty,
    "accounts[].hidden (the dashboard switch) never leaves an account out of the tray")
  var providerOff = fourWays
  let firstProvider = base[0]["provider"] as! String
  providerOff["providers"] = [["id": firstProvider, "visible": true, "trayVisible": false]]
  let offProvider = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: providerOff))
  try expect(!offProvider.visibleAccounts.contains { $0.provider == firstProvider }
    && offProvider.accounts.count == 8,
    "providers[].trayVisible false hides every account of that provider in the tray")
  inSettings["settings"] = ["refreshIntervalSeconds": 60, "hiddenProviders": "cursor", "trayHiddenProviders": "kimi-code"]
  let badHidden = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: inSettings))
  try expect(badHidden.hiddenProviders.isEmpty && badHidden.trayHiddenProviders.isEmpty && badHidden.visibleAccounts.count == 8,
    "A malformed hidden-provider list must be a no-op")
}


private func checkTrayPresentation() throws {
  try expect(TrayFormat.planLabel("plus", provider: "cursor") == "X Plus"
    && TrayFormat.planLabel("plus", provider: "codex") == "Plus",
    "Cursor X plan names must not rename another provider's plan")
  try expect(TrayFormat.planLabel("unified_ultra", provider: "cursor") == "X Ultra"
    && TrayFormat.planLabel("ultra", provider: "cursor") == "Cursor Ultra"
    && TrayFormat.planLabel("ultra", provider: "codex") == "Ultra",
    "New and legacy Cursor Ultra subscriptions must remain distinct")
  try expect(TrayFormat.planLabel("pro_plus", provider: "cursor") == "Pro+"
    && TrayFormat.planLabel("future-plan", provider: "cursor") == "future-plan"
    && TrayFormat.planLabel(nil, provider: "cursor").isEmpty,
    "Legacy Cursor plans stay readable; unknown or absent plans must not acquire an X plan name")
  func window(_ key: String, _ label: String, _ values: [String: Any] = [:]) -> [String: Any] {
    var result: [String: Any] = [
      "key": key, "label": label, "usedPercent": NSNull(), "remainingPercent": NSNull(), "resetAt": NSNull(),
      "windowMinutes": NSNull(), "used": NSNull(), "limit": NSNull(), "unit": NSNull(),
    ]
    for (name, value) in values { result[name] = value }
    return result
  }
  let original = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (original["accounts"] as! [[String: Any]])[0]
  func account(_ id: String, _ provider: String, plan: String?, windows: [[String: Any]], active: Bool = false,
    email: String? = nil) -> [String: Any] {
    var value = prototype
    value["id"] = id
    value["provider"] = provider
    value["plan"] = plan.map { $0 as Any } ?? NSNull()
    value["windows"] = windows
    value["isActive"] = active
    value["email"] = email.map { $0 as Any } ?? NSNull()
    return value
  }
  func decode(_ object: [String: Any]) throws -> DashboardAccount {
    try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let claudeWindows = [
    window("five_hour", "Five-hour usage", ["usedPercent": 12]),
    window("seven_day", "Weekly usage", ["usedPercent": 34]),
    window("seven_day_opus", "Weekly Opus usage", ["usedPercent": 56]),
    window("seven_day_fable", "Weekly Fable usage", ["usedPercent": 0]),
  ]
  let max = try decode(account("claude-max", "claude", plan: "Max 20x", windows: claudeWindows))
  guard case .window(let fable) = max.fableCell, fable.key == "seven_day_fable", fable.meterUsedPercent == 0 else {
    throw CheckFailure(description: "Claude Max must show its real Fable reading, zero included")
  }
  try expect(max.fiveHourWindow?.key == "five_hour" && max.weeklyWindow?.key == "seven_day",
    "Claude columns must use the exact five_hour and seven_day windows, not a model-scoped one")
  var maxWithoutFable = account("claude-max-none", "claude", plan: "max", windows: Array(claudeWindows.prefix(3)))
  maxWithoutFable["status"] = "ok"
  guard case .notReported = try decode(maxWithoutFable).fableCell
  else { throw CheckFailure(description: "A Max account without a Fable window must read Not reported yet, never zero") }
  guard case .window(let proFable) = try decode(account("claude-pro", "claude", plan: "Pro", windows: claudeWindows)).fableCell,
        proFable.meterUsedPercent == 0
  else { throw CheckFailure(description: "A Pro row shows its reported Fable reading, zero included") }
  guard case .notOnPlan = try decode(account("claude-pro-none", "claude", plan: "Pro", windows: Array(claudeWindows.prefix(3)))).fableCell
  else { throw CheckFailure(description: "A Pro row without a Fable window reads Not on plan") }
  let maximal = try decode(account("claude-maxim", "claude", plan: "Maximal", windows: claudeWindows))
  try expect(!maximal.isMaxPlan,
    "Only real Max plan names count as Max")
  let grant = try decode(account("claude-reset-grant", "claude", plan: "max", windows: [
    window("reset_credit_available_grant_1", "Available rate-limit reset grant 1",
      ["kind": "balance", "unit": "resets", "remaining": 2, "used": 1, "limit": 3]),
  ])).visibleWindows.first { $0.key == "reset_credit_available_grant_1" }
  let grantBeside = (grant?.amountSub(provider: "claude") ?? "").components(separatedBy: " · ")
  try expect(grant?.amountValue(provider: "claude") == "2 resets left"
    && grant?.glanceText(provider: "claude") == "2 resets left"
    && grantBeside.contains("1 of 3 resets used"),
    "A reset grant says how many resets are left and, under it, how many of its allowance it used")

  let codex = try decode(account("codex-pro", "codex", plan: "pro", windows: [
    window("additional_requests", "5h extra", ["windowMinutes": 300, "usedPercent": 70]),
    window("seven_day", "week", ["usedPercent": 9, "windowMinutes": 10080]),
  ], active: true, email: "codex-2@example.invalid"))
  try expect(codex.fiveHourWindow == nil && codex.weeklyWindow?.meterUsedPercent == 9,
    "No Codex 5-hour cell may appear unless the exact five_hour window is reported")

  var object = original
  object["accounts"] = [
    account("codex-pro", "codex", plan: "pro", windows: [
      window("five_hour", "5h", ["usedPercent": 40.5]), window("seven_day", "week", ["usedPercent": 9]),
    ], active: true, email: "codex-2@example.invalid"),
    account("agy-a", "antigravity", plan: "Google AI Pro", windows: [
      window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 0.0886, "windowMinutes": 10080]),
      window("cli-gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 0, "windowMinutes": 300]),
      window("cli-3p-weekly", "Claude and GPT models · Weekly", ["remainingPercent": 82, "windowMinutes": 10080]),
    ], active: true, email: "antigravity-1@example.invalid"),
    account("cursor-a", "cursor", plan: "pro", windows: [
      window("plan-reported", "Included usage", ["usedPercent": 1.4461]),
      window("plan", "Plan spend", ["usedPercent": 33.35, "kind": "spend"]),
    ]),
  ]
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  let remaining = MenuBarReading.make(dashboard: dashboard, provider: "codex", mode: .remaining)
  try expect(remaining?.text == TrayFormat.percent(59.5) && remaining?.detail == "Codex · codex-2@example.invalid · 5-hour remaining",
    "The menu bar must show the active Codex account's 5-hour window as % remaining")
  try expect(MenuBarReading.make(dashboard: dashboard, provider: "codex", mode: .used)?.value == 40.5,
    "% used must show the reading itself")
  let agy = MenuBarReading.make(dashboard: dashboard, provider: "antigravity", mode: .used)
  try expect(agy?.value == 0 && agy?.detail == "Antigravity · antigravity-1@example.invalid · 5-hour used",
    "Antigravity's menu-bar reading must use its 5-hour window, zero included")
  try expect(MenuBarReading.make(dashboard: dashboard, provider: "cursor", mode: .used) == nil,
    "A provider with no 5-hour or weekly window shows the icon alone")
  try expect(MenuBarReading.make(dashboard: dashboard, provider: MenuBarReading.nothingProvider, mode: .remaining) == nil,
    "Nothing must show no percentage")
  try expect(TrayColumns.antigravity(dashboard.accounts.filter { $0.provider == "antigravity" }).map(\.key)
    == ["cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly"],
    "Antigravity shows T3's four columns in concept order; an unreported pool is a muted cell, not a missing column")
  let cursor = dashboard.accounts.first { $0.provider == "cursor" }!
  try expect(cursor.glanceWindows.map(\.key) == ["plan-reported"]
    && TrayColumns.shortLabel(provider: "cursor", cursor.glanceWindows[0]) == "Included",
    "Spend and balances are amounts, not meters; Cursor captions follow the concept")
  let summary = TrayStatusSummary(dashboard: dashboard)
  try expect(summary.providers == 3 && summary.reporting == 0 && summary.allCached,
    "The status line must count only providers that actually report")

  try expect(TrayFormat.percent(9) == "9%" && TrayFormat.percent(0.0886) == "0.09%" && TrayFormat.percent(25.06101) == "25.06%"
    && TrayFormat.percent(1.5) == "1.5%" && TrayFormat.percent(12.345) == "12.35%",
    "Every percent, the count-up included, keeps Home's digits: the shortest text, rounded half up, two decimals at most")
  try expect(TrayFormat.usd(2.5) == "$2.50" && TrayFormat.usd(20) == "$20.00" && TrayFormat.usd(1) == "$1.00"
    && TrayFormat.usd(-2.25) == "-$2.25" && TrayFormat.usd(1234.5) == "$1,234.50"
    && TrayFormat.usd(1_000_000) == "$1,000,000.00" && TrayFormat.usd(0.004) == "$0.00"
    && TrayFormat.usd(1.005) == "$1.01" && TrayFormat.usd(0.285) == "$0.29" && TrayFormat.usd(-0.415) == "-$0.42"
    && TrayFormat.usd(0.286) == "$0.29" && TrayFormat.usd(0.125) == "$0.13" && TrayFormat.usd(3.765) == "$3.77",
    "Money is written the way Home writes it: the sign in front, two decimals, Home's thousands, and the shortest digits rounded up on a half cent")
  try expect(TrayFormat.quantity(1, unit: "credits") == "1 credit"
    && TrayFormat.quantity(2, unit: "credits") == "2 credits"
    && TrayFormat.quantity(0, unit: "resets") == "0 resets"
    && TrayFormat.quantity(7, unit: nil) == "7"
    && TrayFormat.quantity(1, unit: "es") == "1 es",
    "A counted unit drops its s at exactly one, and only from a unit longer than two letters")
  try expect(TrayFormat.usedOf(7.5, of: 45, unit: "USD") == "7.5 of 45 USD"
    && TrayFormat.usedOf(7.5, of: 45, unit: "EUR") == "7.5 of 45 EUR"
    && TrayFormat.usedOf(180, of: 2_000_000, unit: "credits") == "180 of 2M credits"
    && TrayFormat.usedOf(79_938_587_900, of: 1_600_000_000_000, unit: "weighted tokens") == "79.94B of 1.6T weighted tokens"
    && TrayFormat.usedOf(4_323_329_364_180, of: 4_800_000_000_000, unit: "weighted tokens") == "4.32T of 4.8T weighted tokens"
    && TrayFormat.usedOf(45_109.83, of: 180_000, unit: "credits") == "45.11K of 180,000 credits"
    && TrayFormat.usedOf(999_999, of: 1_000_000, unit: "credits") == "1M of 1M credits"
    && TrayFormat.usedOf(21, of: 100, unit: nil) == "21 of 100",
    "The line under a meter is Home's own: the used number compact, the limit compact from a million and plain below it")
  try expect(TrayFormat.compact(0) == "0" && TrayFormat.compact(999) == "999"
    && TrayFormat.compact(1_000) == "1K" && TrayFormat.compact(1_234) == "1.23K"
    && TrayFormat.compact(45_109.83) == "45.11K" && TrayFormat.compact(999_999) == "1M"
    && TrayFormat.compact(1_600_000_000_000) == "1.6T" && TrayFormat.compact(-2_500) == "-2.5K"
    && TrayFormat.decimal2(999) == "999" && TrayFormat.decimal2(1_234.5) == "1,234.5"
    && TrayFormat.decimal2(180_000) == "180,000" && TrayFormat.decimal2(1.005) == "1.01",
    "Home's compact words: K, M, B and T, two decimals at most, and a rounding that reaches the next power takes it")
  let failedRead = try decode(account("failed-meter", "cursor", plan: nil, windows: [
    window("weekly", "Weekly", ["kind": "rate_limit", "unit": "credits", "used": 21, "limit": 100, "status": "unavailable"]),
  ]))
  let restates = try decode(account("restates", "cursor", plan: nil, windows: [
    window("weekly", "Weekly", ["kind": "rate_limit", "used": 21, "limit": 100, "usedPercent": 21]),
  ]))
  try expect(failedRead.windows[0].amountLine == "21 of 100 credits" && failedRead.amountLine(failedRead.windows[0]) == nil,
    "A failed read keeps no meter line, though the writer alone names one")
  try expect(restates.windows[0].amountLine == nil,
    "A limit of exactly 100 without a unit writes no line: the percent already says it")
  var halfCentDifferences = 0
  let plain = Locale(identifier: "en_US_POSIX")
  for step in 0..<200_000 {
    let value = Double(2 * step + 1) / 200
    var source = Decimal(string: "\(value)", locale: plain) ?? Decimal(value), rounded = Decimal()
    NSDecimalRound(&rounded, &source, 2, .plain)
    let parts = NSDecimalNumber(decimal: rounded).description(withLocale: plain)
      .split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
    let cents = parts.count > 1 ? parts[1] : ""
    var whole = ""
    for (index, digit) in parts[0].enumerated() {
      if index > 0 && (parts[0].count - index) % 3 == 0 { whole += "," }
      whole.append(digit)
    }
    let want = "$" + whole + "." + cents + String(repeating: "0", count: Swift.max(0, 2 - cents.count))
    if TrayFormat.usd(value) != want { halfCentDifferences += 1 }
  }
  print("mac half cents 0.005 to 1999.995: 200000 counted, \(halfCentDifferences) different")
  try expect(halfCentDifferences == 0,
    "Every half cent is the shortest digits rounded half up: \(halfCentDifferences) of 200000 differ")
  let unknown = try decode(account("muse", "muse", plan: nil, windows: [window("weekly", "Weekly")]))
  try expect(unknown.visibleWindows[0].meterUsedPercent == nil && MeterSeverity.of(nil) == .unavailable,
    "A missing reading stays unavailable, never zero")
  try expect(MeterSeverity.of(79.99) == .calm && MeterSeverity.of(80) == .warn && MeterSeverity.of(95) == .crit
    && MeterSeverity.of(100) == .crit && MeterSeverity.of(100.5) == .over, "Severity thresholds are 80, 95 and over 100")
  let now = Date(timeIntervalSince1970: 1_790_000_000)
  try expect(TrayFormat.duration(2 * 86_400 + 4 * 3600 + 59) == "2d 4h" && TrayFormat.duration(3 * 3600 + 5 * 60) == "3h 5m"
    && TrayFormat.duration(59) == "59s", "Countdowns use the concept's d/h/m form")
  try expect(TrayFormat.relative(now.addingTimeInterval(-5), now: now) == "just now"
    && TrayFormat.relative(now.addingTimeInterval(-39), now: now) == "39s ago"
    && TrayFormat.relative(nil, now: now) == "time unavailable", "Sample ages read plainly")
  let iso = ISO8601DateFormatter()
  try expect(TrayFormat.shortReset(iso.string(from: now.addingTimeInterval(-60)), now: now) == "due"
    && TrayFormat.shortReset(iso.string(from: now.addingTimeInterval(6 * 86_400 + 14 * 3600 + 30)), now: now) == "6d 14h"
    && TrayFormat.shortReset(nil, now: now) == nil, "Row resets show a countdown, due, or nothing when unreported")
  try expect(TrayFormat.shortestReset(iso.string(from: now.addingTimeInterval(-60)), now: now) == "due"
    && TrayFormat.shortestReset(iso.string(from: now.addingTimeInterval(6 * 86_400 + 14 * 3600 + 30)), now: now) == "6d"
    && TrayFormat.shortestReset(iso.string(from: now.addingTimeInterval(3 * 3600 + 47 * 60)), now: now) == "3h"
    && TrayFormat.shortestReset(iso.string(from: now.addingTimeInterval(47 * 60)), now: now) == "47m"
    && TrayFormat.shortestReset(nil, now: now) == nil,
    "A tight cell's reset falls back to the countdown's largest unit, never truncated")
  try expect(TrayFormat.longReset(nil, now: now) == "No reset reported", "Details never invent a reset")

  var previous = 0.0
  for step in 0...200 {
    let value = TrayMotion.progress(Double(step) / 200)
    try expect(value >= previous - 1e-9 && value <= 1 + 1e-9, "Value easing must be monotonic and never pass its target")
    previous = value
  }
  try expect(abs(TrayMotion.progress(1) - 1) < 1e-6 && TrayMotion.progress(0) < 1e-6, "Value easing must start at 0 and end at 1")
  try expect(TrayMotion.valueCurve.y1 <= 1 && TrayMotion.valueCurve.y2 <= 1, "Control points above 1 would overshoot")
  try expect(TrayMotion.fillFraction(120) == 1 && TrayMotion.fillFraction(-3) == 0 && TrayMotion.fillFraction(nil) == 0
    && TrayMotion.fillFraction(42) == 0.42, "Meter fills are capped at the track; text keeps the real value")
}


private func checkAccountHeading() throws {
  func account(_ label: String, _ email: String?) throws -> DashboardAccount {
    var object: [String: Any] = [
      "id": "codex:fixture", "provider": "codex", "providerLabel": "Codex", "label": label, "plan": "pro",
      "platform": "ubuntu", "source": "Fixture", "status": "ok", "isActive": false, "windows": [],
      "capabilities": ["codexProfile": "fixture", "claudePlatforms": []],
    ]
    if let email { object["email"] = email }
    return try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let named = try account("Work account", "named@example.invalid")
  try expect(named.heading == "Work account" && named.emailLine == "named@example.invalid"
    && named.identity == "named@example.invalid",
    "The row heading is the Label; the email keeps its own line and stays the full identity")
  let nameless = try account("", "only@example.invalid")
  try expect(nameless.heading == "only@example.invalid" && nameless.emailLine == nil,
    "A blank Label falls back to the email, exactly once")
  let same = try account("same@example.invalid", "same@example.invalid")
  try expect(same.heading == "same@example.invalid" && same.emailLine == nil, "A Label that is the address is not repeated")
  let key = try account("Key cdae4b3e", nil)
  try expect(key.heading == "Key cdae4b3e" && key.emailLine == nil, "An OpenCode Go key row keeps its name and shows no email")
}


private func checkAntigravityColumns() throws {
  func window(_ key: String, _ label: String, _ values: [String: Any] = [:]) -> [String: Any] {
    var result: [String: Any] = [
      "key": key, "label": label, "usedPercent": NSNull(), "remainingPercent": NSNull(), "resetAt": NSNull(),
      "windowMinutes": NSNull(), "used": NSNull(), "limit": NSNull(), "unit": NSNull(),
    ]
    for (name, value) in values { result[name] = value }
    return result
  }
  let original = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (original["accounts"] as! [[String: Any]])[0]
  func account(_ id: String, _ provider: String = "antigravity", windows: [[String: Any]] = [],
    status: String? = nil, quotaMethod: String? = nil) throws -> DashboardAccount {
    var value = prototype
    value["id"] = id
    value["provider"] = provider
    value["windows"] = windows
    if let status { value["status"] = status }
    if let quotaMethod { value["quotaMethod"] = quotaMethod }
    return try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: value))
  }

  let scrambled = try account("agy-full", windows: [
    window("cli-3p-weekly", "Claude and GPT models · Weekly", ["usedPercent": 1]),
    window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 2]),
    window("cli-3p-5h", "Claude and GPT models · 5-hour", ["usedPercent": 3]),
    window("cli-gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 4]),
  ])
  let columns = TrayColumns.antigravity([scrambled])
  try expect(columns.map(\.key) == ["cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly"],
    "Antigravity columns must be Gemini 5-hour, Gemini weekly, Claude/GPT 5-hour, Claude/GPT weekly, in that order")
  try expect(columns.map(\.label) == ["T3 Gemini 5hr", "T3 Gemini wk", "T3 Claude GPT 5hr", "T3 Claude GPT wk"],
    "Tray captions use Home's short forms")
  let windowsByKey = Dictionary(uniqueKeysWithValues: scrambled.windows.map { ($0.key, $0) })
  for (key, caption) in columns {
    try expect(TrayColumns.shortLabel(provider: "antigravity", windowsByKey[key]!) == caption,
      "The \(key) cell caption must be \(caption)")
  }
  let extra = try account("agy-extra", windows: [window("cli-gemini-flash-8h", "Flash 8h", ["usedPercent": 1, "windowMinutes": 480])])
  try expect(TrayColumns.antigravity([extra]).map(\.key) == ["cli-gemini-flash-8h"]
    && TrayColumns.antigravity([extra]).last?.label == "Flash 8h",
    "Like Home, an extra-only T3 reading has no canonical columns")
  let appOnlyPool = [window("gemini-flash-8h", "Flash 8h", ["usedPercent": 1, "windowMinutes": 480])]
  let unknownApp = try account("agy-unknown-app", windows: appOnlyPool, status: "ok")
  try expect(TrayColumns.antigravity([unknownApp]).isEmpty,
    "A pool outside T3's service brings no tray column")
  let failedUnknownApp = try account("agy-unknown-app", windows: appOnlyPool, status: "unavailable")
  try expect(TrayColumns.antigravity([failedUnknownApp]).map(\.key) == ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"],
    "A failed row whose windows hold no pool reading brings the same four columns as one without windows")

  let agyExtraWindows = [
    window("gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 21, "windowMinutes": 300]),
    window("gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 32, "windowMinutes": 10080]),
    window("3p-5h", "Claude and GPT models · 5-hour", ["usedPercent": 43, "windowMinutes": 300]),
    window("3p-weekly", "Claude and GPT models · Weekly", ["usedPercent": 54, "windowMinutes": 10080]),
    window("gemini-argon-wtu-weekly", "Gemini 4 Argon · Weekly", ["windowMinutes": 10080]),
  ]
  let markedExtra = try account("agy-extra-pools", windows: agyExtraWindows, quotaMethod: "agy-usage")
  let markedColumns = TrayColumns.antigravity([markedExtra])
  try expect(markedColumns.map(\.key) == ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly", "gemini-argon-wtu-weekly"]
    && markedColumns.last?.label == "Gemini 4 Argon · Weekly",
    "An agy usage extra pool follows the four known columns with its own label")
  let extraWindow = markedExtra.visibleWindows.first { $0.key == "gemini-argon-wtu-weekly" }
  try expect(extraWindow != nil && extraWindow?.meterUsedPercent == nil && extraWindow?.resetAt == nil,
    "An agy usage extra pool without a reading stays unavailable, never zero and with no invented reset")
  let unmarkedExtra = try account("agy-extra-pools", windows: agyExtraWindows, status: "ok")
  try expect(TrayColumns.antigravity([unmarkedExtra]).isEmpty,
    "A row with no T3 pool reading brings no invented T3 columns")

  try expect(TrayColumns.detailsMeterOrder(provider: "antigravity", scrambled.visibleWindows).map(\.key)
    == ["cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly"],
    "Antigravity details list the pools in the row's order")
  try expect(TrayColumns.detailsMeterOrder(provider: "antigravity", extra.visibleWindows).map(\.key) == ["cli-gemini-flash-8h"]
    && TrayColumns.detailsMeterOrder(provider: "claude", scrambled.visibleWindows).map(\.key)
      == scrambled.visibleWindows.map(\.key),
    "Unknown extra windows and other providers keep the reported order")
  let split3p = TrayColumns.labelParts("Claude and GPT models · 5-hour")
  let splitGemini = TrayColumns.labelParts("Gemini Models · Weekly")
  try expect(split3p?.title == "Claude and GPT models" && split3p?.subtitle == "5-hour"
    && splitGemini?.title == "Gemini Models" && splitGemini?.subtitle == "Weekly",
    "A pool label splits into the full pool name and the period for Details")
  try expect(TrayColumns.labelParts("Weekly") == nil && TrayColumns.labelParts("A · ") == nil
    && TrayColumns.labelParts(" · B") == nil,
    "Labels without a whole pool · period pair stay one line")

  let noReading = try account("agy-empty")
  try expect(noReading.antigravityMissingCell("cli-gemini-5h") == .unavailable
    && noReading.antigravityMissingCell("cli-3p-weekly") == .unavailable,
    "A missing canonical pool keeps the unavailable treatment")
  let argonFree = try account("agy-argon-free", windows: [
    window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 0, "windowMinutes": 10080]),
    window("cli-3p-weekly", "Claude and GPT models · Weekly", ["usedPercent": 0, "windowMinutes": 10080]),
  ], status: "ok")
  let argonPro = try account("agy-argon-pro", windows: [
    window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 1, "windowMinutes": 10080]),
    window("cli-gemini-argon-wtu-weekly", "Gemini 4 Argon · Weekly", ["usedPercent": 1, "windowMinutes": 10080]),
  ], status: "ok")
  try expect(TrayColumns.antigravity([argonPro, argonFree]).map(\.key).contains("cli-gemini-argon-wtu-weekly"),
    "The Argon pool gets its own column")
  try expect(argonFree.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .notReported
    && argonFree.antigravityMissingCell("cli-gemini-5h") == .unavailable
    && argonFree.antigravityMissingCell("cli-3p-5h") == .unavailable,
    "A pool another account reports reads Not reported; canonical gaps stay Unavailable")
  let argonNoReading = try account("agy-argon-none", status: "ok")
  let argonFailed = try account("agy-argon-failed", windows: [
    window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 0, "windowMinutes": 10080]),
  ], status: "error")
  let argonCached = try account("agy-argon-cached", windows: [
    window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 0, "windowMinutes": 10080]),
    window("cli-3p-weekly", "Claude and GPT models · Weekly", ["usedPercent": 0, "windowMinutes": 10080]),
  ], status: "cached")
  try expect(argonNoReading.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .unavailable
    && argonFailed.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .unavailable
    && argonCached.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .unavailable,
    "Without a live reading (none, failed or cached) the extra pool stays unavailable, never Not reported")
  try expect(AntigravityMissingCell.notReported.text == "Not reported"
    && AntigravityMissingCell.notReported.help == "Google reports no such quota for this account.",
    "The Not reported cell's text and tooltip")
  try expect(AntigravityMissingCell.unavailable.text == "Unavailable",
    "The muted cell text is the spec's exact string")
  let unlimitedPool = try account("agy-unlimited", windows: [
    window("gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 5, "windowMinutes": 300, "unlimited": true]),
    window("gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 32, "windowMinutes": 10080]),
  ], status: "ok", quotaMethod: "agy-usage")
  let limitedPool = try account("agy-limited", windows: [
    window("gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 5, "windowMinutes": 300, "unlimited": false]),
    window("gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 32, "windowMinutes": 10080]),
  ], status: "ok", quotaMethod: "agy-usage")
  try expect(unlimitedPool.visibleWindows.contains { $0.key == "gemini-5h" }
    && !unlimitedPool.visibleWindows.contains { $0.key == "gemini-5h" && $0.isMeter }
    && TrayColumns.antigravity([unlimitedPool]).map(\.key) == ["gemini-weekly"]
    && unlimitedPool.fiveHourWindow == nil && unlimitedPool.glanceWindows.filter(\.isMeter).map(\.key) == ["gemini-weekly"],
    "An unlimited pool is an amount, not a tray column or meter")
  try expect(TrayColumns.antigravity([limitedPool]).map(\.key) == ["gemini-5h", "gemini-weekly"]
    && limitedPool.fiveHourWindow?.meterUsedPercent == 5,
    "The same pool stays a column and reading while it is limited")
  let noQuotaMarked = try account("agy-no-quota", status: "no_quota", quotaMethod: "agy-usage")
  let noQuotaLegacy = try account("agy-no-quota-legacy", status: "no_quota")
  let failedMarked = try account("agy-failed-marked", status: "error", quotaMethod: "agy-usage")
  try expect(TrayColumns.antigravity([noQuotaMarked]).isEmpty
    && noQuotaMarked.antigravityMissingCell("gemini-5h") == .blank
    && noQuotaLegacy.antigravityMissingCell("cli-gemini-5h") == .blank
    && AntigravityMissingCell.blank.text.isEmpty
    && TrayColumns.antigravity([failedMarked]).map(\.key)
      == ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]
    && failedMarked.antigravityMissingCell("gemini-5h") == .unavailable,
    "A no-quota row is blank with no invented columns; a lone failed marked row keeps Unavailable columns")
}

private struct TrayTable: Decodable {
  struct Words: Decodable {
    let amounts: [String: [String: String]]
    let signInLine: [String: String]

    func own(_ home: String) -> String {
      home.components(separatedBy: " · ").map { amounts["mac"]?[$0] ?? $0 }.joined(separator: " · ")
    }
  }

  struct AntigravityCase: Decodable {
    let name: String
    let rows: [String]
    let columns: [[String]]
    let cells: [String: [String]]
  }

  struct Shown: Decodable {
    let key: String
    let text: String
    let unlimitedBeside: Bool?
    let resetBeside: Bool?
    let numbers: [String]?
    let offBeside: Bool?
    let estimateBeside: Bool?
    let amount: String?
  }

  struct UsageCase: Decodable {
    let name: String
    let note: String?
    let row: [Shown]?
    let meters: [Shown]
    let amounts: [Shown]
  }

  let now: String
  let trayWords: Words
  let rows: [String: DashboardAccount]
  let antigravity: [AntigravityCase]
  let usage: [UsageCase]

  static func read() throws -> TrayTable {
    return try JSONDecoder().decode(TrayTable.self, from: try data())
  }

  static func data() throws -> Data {
    let root = URL(fileURLWithPath: #filePath)
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    return try Data(contentsOf: root.appendingPathComponent("tests/fixtures/tray-shared-rows.json"))
  }

  static func object(_ name: String) throws -> [String: Any] {
    let raw = try JSONSerialization.jsonObject(with: try data()) as? [String: Any]
    return ((raw?["rows"] as? [String: Any])?[name] as? [String: Any]) ?? [:]
  }
}

private func readingText(_ window: AccountQuotaWindow) -> String {
  if let used = window.meterUsedPercent { return TrayFormat.percent(used) }
  return window.isOff ? AccountQuotaWindow.offWord : AntigravityMissingCell.unavailable.text
}

private func namesAnAmount(_ part: String) -> Bool {
  if part.hasPrefix("Limit ") { return true }
  guard let first = part.first, first == "$" || first.isNumber else { return false }
  return part.contains(" of ") || [" left", " used", " spent"].contains { part.hasSuffix($0) }
}

private func checkSharedTrayTable() throws {
  let table = try TrayTable.read()
  let words = table.trayWords
  let saved = TrayFormat.referenceNow
  defer { TrayFormat.referenceNow = saved }
  TrayFormat.referenceNow = AccountFormatting.date(table.now)
  var different: [String] = []
  func same<Value: Equatable>(_ place: String, _ shown: Value, _ expected: Value) {
    if shown != expected { different.append("\(place): shows \(shown), the table says \(expected)") }
  }
  same("sign-in line", DashboardAccount.antigravitySignInLine, words.signInLine["mac"] ?? "")

  for entry in table.antigravity {
    let accounts = entry.rows.map { table.rows[$0]! }
    let columns = TrayColumns.antigravityProjection(accounts)
    same("\(entry.name) columns", columns.map { [$0.key, $0.label] }, entry.columns)
    for (name, account) in zip(entry.rows, accounts) where account.status != "needs_sign_in" {
      let texts = columns.map { column -> String in
        switch account.antigravityCell(column.key, legacyEligible: column.legacyEligible) {
        case .blank: return ""
        case .reading(let window): return readingText(window)
        case .missing(let missing): return missing.text
        }
      }
      same("\(entry.name) cells of \(name)", texts, entry.cells[name]!)
    }
  }

  for entry in table.usage {
    let account = table.rows[entry.name]!
    if let note = entry.note, let row = entry.row {
      let glance = account.glanceWindows
      same("\(entry.name) row", glance.map { [$0.key, $0.glanceText(provider: account.provider) ?? readingText($0)] },
        row.map { [$0.key, words.own($0.text)] })
      same("\(entry.name) note", glance.isEmpty ? account.message ?? "Usage unavailable" : "", note)
    }
    let meters = account.visibleWindows.filter(\.isMeter)
    same("\(entry.name) meters", meters.map { [$0.key, readingText($0)] }.sorted { $0[0] < $1[0] },
      entry.meters.map { [$0.key, $0.text] }.sorted { $0[0] < $1[0] })
    for expected in entry.meters {
      guard let window = meters.first(where: { $0.key == expected.key }) else { continue }
      same("\(entry.name) meter amount \(expected.key)", account.amountLine(window) ?? "", expected.amount ?? "")
    }
    let amounts = account.visibleWindows.filter { !$0.isMeter }
    same("\(entry.name) amounts", amounts.map(\.key).sorted(), entry.amounts.map(\.key).sorted())
    for expected in entry.amounts {
      guard let window = amounts.first(where: { $0.key == expected.key }) else { continue }
      let sub = window.amountSub(provider: account.provider) ?? ""
      let beside = sub.components(separatedBy: " · ")
      same("\(entry.name) \(expected.key)", window.amountValue(provider: account.provider), words.own(expected.text))
      same("\(entry.name) \(expected.key) Unlimited beside", beside.contains("Unlimited"), expected.unlimitedBeside ?? false)
      same("\(entry.name) \(expected.key) Estimate beside", beside.contains("Estimate"), expected.estimateBeside ?? false)
      if expected.key == "api_credits" {
        print("mac tray \(entry.name) api_credits: \(window.amountValue(provider: account.provider)) || \(sub)")
      }
      if expected.resetBeside == true {
        same("\(entry.name) \(expected.key) reset beside", beside.contains { $0.hasPrefix("Resets ") }, true)
      }
      same("\(entry.name) \(expected.key) numbers beside", beside.filter(namesAnAmount), (expected.numbers ?? []).map(words.own))
      same("\(entry.name) \(expected.key) off beside", beside.contains(AccountQuotaWindow.offWord), expected.offBeside ?? false)
    }
  }
  for line in different { print("DIFF \(line)") }
  try expect(different.isEmpty, "The tray differs from the shared table:\n" + different.joined(separator: "\n"))

  func groupWord(_ row: [String: Any]) throws -> String {
    let datum = try JSONSerialization.data(withJSONObject: [
      "schemaVersion": 1, "updatedAt": table.now, "accounts": [row],
    ])
    return try JSONDecoder().decode(AccountDashboard.self, from: datum).providerGroups.first?.statusLabel ?? ""
  }
  var refusedKey = try TrayTable.object("muse-signed-out")
  refusedKey["badge"] = "New key needed"
  let refusedWord = try groupWord(refusedKey)
  try expect(refusedWord == "New key needed", "a refused key's group shows \(refusedWord)")
  var realSignIn = try TrayTable.object("muse-signed-out")
  realSignIn["badge"] = NSNull()
  let signInWord = try groupWord(realSignIn)
  try expect(signInWord == "Sign-in needed", "a real sign-in's group shows \(signInWord)")
  print("mac tray badges: a refused key reads New key needed, a real sign-in Sign-in needed")
}

private func checkCompactList() throws {
  let root = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
  let path = root.appendingPathComponent("tests/fixtures/tray-compact-numbers.txt")
  guard let text = try? String(contentsOf: path, encoding: .utf8) else {
    throw CheckFailure(description: "cannot read Home's compact list at \(path.path)")
  }
  var counted = 0, different = 0
  var first: [String] = []
  for line in text.split(separator: "\n") {
    let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
    guard parts.count == 2, let number = Double(parts[0]) else { continue }
    counted += 1
    let mine = TrayFormat.compact(number)
    if mine != parts[1] {
      different += 1
      if first.count < 8 { first.append("\(parts[0]): shows \(mine), Home says \(parts[1])") }
    }
  }
  print("mac compact list: \(counted) counted, \(different) different")
  try expect(counted >= 1_000 && different == 0,
    "Home's compact words, \(different) of \(counted) differ:\n" + first.joined(separator: "\n"))
}

private func trayNumberWordsScale(_ power: Int) -> Double {
  var value = 1.0
  for _ in 0..<abs(power) {
    if power > 0 { value *= 10 } else { value /= 10 }
  }
  return value
}

private func trayNumberWordsNumbers() -> [Double] {
  var seed: UInt64 = 0x5eed_2024_1224
  func next() -> UInt64 {
    seed ^= seed << 13
    seed ^= seed >> 7
    seed ^= seed << 17
    return seed
  }
  var numbers: [Double] = [0, -0.0, 1e-7, 5e-5, -0.005, 0.005, 0.015, 0.125, 1.005, 2.675, 8.345, 1.045, 0.575,
    999.995, 999.999, 1000.005, 9999.995, 999_999.995, 1_000_000.005, 999_994_999.0,
    999_995_000.0, 1e15, -1e15, 1e-22, 1]
  for _ in 0..<40_000 {
    numbers.append(Double(next() % 2_000_000) / 1000.0)
    let power = Int(next() % 16) - 3
    numbers.append(Double(next() % 1_000_000) / 1000.0 * trayNumberWordsScale(power))
    numbers.append(-Double(next() % 1_000_000) / 1000.0)
  }
  return numbers
}

private func checkNumberWords() throws {
  let root = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
  let path = root.appendingPathComponent("tests/fixtures/tray-number-words.txt")
  guard let text = try? String(contentsOf: path, encoding: .utf8) else {
    throw CheckFailure(description: "cannot read Home's words at \(path.path)")
  }
  let writers = ["usd", "compact", "decimal2", "counted", "packs", "percent"]
  var said = 0
  var home: [String: UInt64] = [:]
  var samples: [(index: Int, words: [String])] = []
  for line in text.split(separator: "\n") {
    let parts = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
    if parts.count == 8, parts[0] == "sample", let index = Int(parts[1]) {
      samples.append((index, Array(parts[2...])))
      continue
    }
    let pair = line.split(whereSeparator: { $0 == " " || $0 == "\t" }).map(String.init)
    if pair.count == 2, pair[0] == "numbers", let count = Int(pair[1]) {
      said = count
    } else if pair.count == 2, let hash = UInt64(pair[1], radix: 16) {
      home[pair[0]] = hash
    }
  }
  let numbers = trayNumberWordsNumbers()
  var words: [[String]] = []
  for value in numbers {
    words.append([TrayFormat.usd(value), TrayFormat.compact(value), TrayFormat.decimal2(value),
      TrayFormat.quantity(value, unit: "credits"), TrayFormat.quantity(value, unit: "packs"),
      TrayFormat.percent(value)])
  }
  var differ: [String] = []
  for (column, name) in writers.enumerated() {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    for line in words {
      for byte in (line[column] + "\u{1f}").utf8 {
        hash ^= UInt64(byte)
        hash = hash &* 0x100_0000_01b3
      }
    }
    if home[name] != hash { differ.append(name) }
  }
  for (index, want) in samples where index < words.count {
    for (column, name) in writers.enumerated() where words[index][column] != want[column] {
      differ.append("#\(index) \(name): tray \(words[index][column]) | Home \(want[column])")
    }
  }
  print("mac number words: \(words.count) numbers against Home's \(said); differ: \(differ.isEmpty ? "none" : differ.prefix(6).joined(separator: ", "))")
  try expect(said == words.count && differ.isEmpty,
    "The tray's writers write Home's words for \(said) numbers, dollars, compact, counted, packs and percent: \(differ.prefix(6).joined(separator: "; "))")
}

private func checkCountingPercent() throws {
  for target in [42.0, 42.5, 12.345, 100.0] {
    let last = TrayFormat.percent(target)
    let places = TrayFormat.places(in: last)
    var frames: [String] = []
    for step in 0...20 {
      frames.append(TrayFormat.counting(target * Double(step) / 20, to: target))
    }
    let uneven = frames.filter { TrayFormat.places(in: $0) != places }
    try expect(uneven.isEmpty,
      "Every frame of a count-up to \(last) keeps \(places) decimals, and these do not: \(uneven.prefix(3).joined(separator: ", "))")
    try expect(frames.last == last,
      "The last frame of a count-up to \(last) is \(last), and it is \(frames.last ?? "nothing")")
    print("mac count-up to \(last): \(frames.prefix(4).joined(separator: " ")) ... \(frames.last ?? "")")
  }
  try expect(TrayFormat.counting(17, to: 42.5) == "17.0%" && TrayFormat.counting(34, to: 42.5) == "34.0%"
    && TrayFormat.counting(3.7, to: 12.345) == "3.70%" && TrayFormat.counting(17, to: 42) == "17%",
    "A moving frame keeps the target's zeros: 17.0%, 34.0%, 3.70%, and 17% for a whole target")
  let two = (1...4).map { TrayFormat.counting(12.345 * Double($0) / 4, to: 12.345) }
  try expect(two.allSatisfy { TrayFormat.places(in: $0) == 2 },
    "A target with two decimals counts with two: \(two.joined(separator: " "))")
}

private func checkPackWords() throws {
  try expect(TrayFormat.packButtonWords(count: 1, withCredit: 1) == "1 pack · 1 with credit"
    && TrayFormat.packButtonWords(count: 2, withCredit: 1) == "2 packs · 1 with credit",
    "The packs button counts through the one writer: \(TrayFormat.packButtonWords(count: 1, withCredit: 1)) and \(TrayFormat.packButtonWords(count: 2, withCredit: 1))")
  try expect(TrayFormat.packUsedWords(used: 5, limit: 10, unit: "credits") == "5 of 10 credits used",
    "The pack's used line says the unit once: \(TrayFormat.packUsedWords(used: 5, limit: 10, unit: "credits"))")
  try expect(TrayFormat.packAmountWords(remaining: 12.5, used: nil, limit: nil, unit: "USD") == "$12.50 remaining"
    && TrayFormat.packAmountWords(remaining: 7, used: nil, limit: nil, unit: "credits") == "7 credits remaining"
    && TrayFormat.packAmountWords(remaining: nil, used: 5, limit: 10, unit: "credits") == "5 of 10 credits used",
    "The popup's amounts go through the writer that knows dollars: \(TrayFormat.packAmountWords(remaining: 12.5, used: nil, limit: nil, unit: "USD"))")
}

private func checkAntigravityHasNoPlanDisplay() throws {
  try expect(TrayFormat.planLabel("Google AI Pro", provider: "antigravity").isEmpty
    && TrayFormat.planLabel("ultra", provider: "antigravity").isEmpty,
    "An Antigravity row never shows a plan name")
  try expect(TrayFormat.planLabel("max", provider: "claude") == "Max"
    && TrayFormat.planLabel("plus", provider: "codex") == "Plus",
    "Claude and Codex rows still show their plan")
  func window(_ key: String, _ label: String, _ values: [String: Any] = [:]) -> [String: Any] {
    var result: [String: Any] = [
      "key": key, "label": label, "usedPercent": NSNull(), "remainingPercent": NSNull(), "resetAt": NSNull(),
      "windowMinutes": NSNull(), "used": NSNull(), "limit": NSNull(), "unit": NSNull(),
    ]
    for (name, value) in values { result[name] = value }
    return result
  }
  let original = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (original["accounts"] as! [[String: Any]])[0]
  func account(windows: [[String: Any]], plan: Any) throws -> DashboardAccount {
    var value = prototype
    value["id"] = "agy-old-server"
    value["provider"] = "antigravity"
    value["plan"] = "Google AI Pro"
    value["windows"] = windows
    value["status"] = "ok"
    value["antigravityPlan"] = plan
    value["googleCloudProject"] = "old-project"
    return try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: value))
  }
  let legacyPlan: [String: Any] = ["class": "free", "quotaPolicy": "weekly", "summary": "Weekly quota only.",
    "models": ["Gemini 3.8 Flash"], "thirdPartyModels": false, "creditsOverage": true]
  let oldServer = try account(windows: [
    window("cli-gemini-weekly", "Gemini Models · Weekly", ["usedPercent": 4, "windowMinutes": 10080]),
    window("google-ai-credits", "Google AI credits", ["used": 0, "limit": 250, "remaining": 250, "unit": "credits", "kind": "balance"]),
  ], plan: legacyPlan)
  try expect(oldServer.visibleWindows.map(\.key) == ["cli-gemini-weekly"],
    "An old server's Google AI credits window is not a visible row")
  try expect(oldServer.antigravityMissingCell("cli-3p-5h") == .unavailable
    && oldServer.antigravityMissingCell("cli-gemini-5h") == .unavailable,
    "Old plan keys never turn a missing pool into a plan message")
  let malformed = try account(windows: [], plan: 7)
  try expect(malformed.antigravityMissingCell("cli-gemini-5h") == .unavailable,
    "A malformed old plan key is ignored, never a decode failure")
}


private final class SignInFixture: @unchecked Sendable {
  private let lock = NSLock()
  private var log: [String] = []
  private var slow = false
  func record(_ line: String) { lock.lock(); log.append(line); lock.unlock() }
  var requests: [String] { lock.lock(); defer { lock.unlock() }; return log }
  func slowLoginStarted() { lock.lock(); slow = true; lock.unlock() }
  func takeSlowLogin() -> Bool { lock.lock(); defer { slow = false; lock.unlock() }; return slow }
}

private actor SignInTransport: BarHTTPTransport {
  let fixture: SignInFixture
  private var signedIn = false
  init(_ fixture: SignInFixture) { self.fixture = fixture }

  func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
    let url = request.url!
    let host = url.host ?? ""
    let method = request.httpMethod ?? "GET"
    func reply(_ status: Int, _ body: String = "{}") -> (Data, HTTPURLResponse) {
      fixture.record("\(method) \(host)\(url.path) \(status)")
      return (Data(body.utf8), HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: nil)!)
    }
    if host == "refused.invalid" { throw URLError(.cannotConnectToHost) }
    if host == "elsewhere.invalid" { return reply(404, "<html>Not found</html>") }
    if method == "POST" && url.path == "/api/auth/login" {
      let fields = (try? JSONSerialization.jsonObject(with: request.httpBody ?? Data())) as? [String: String] ?? [:]
      if fields["username"] == "fixture-slow" {
        fixture.slowLoginStarted()
        try await Task.sleep(nanoseconds: 60_000_000_000)
        return reply(200)
      }
      guard fields["username"] == "fixture", fields["password"] == "fixture-new" else { return reply(401, "{\"error\":\"Invalid credentials\"}") }
      signedIn = true
      return reply(200, "{\"success\":true}")
    }
    if method == "GET" && url.path == "/api/accounts/settings" {
      return signedIn ? reply(200, "{\"refreshIntervalSeconds\":60}") : reply(401, "{\"error\":\"Authentication required\"}")
    }
    return reply(404)
  }
}

private func closedLoopbackPort() -> Int {
  let socketFD = socket(AF_INET, SOCK_STREAM, 0)
  defer { close(socketFD) }
  var address = sockaddr_in()
  address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
  address.sin_family = sa_family_t(AF_INET)
  address.sin_port = 0
  address.sin_addr.s_addr = inet_addr("127.0.0.1")
  var length = socklen_t(MemoryLayout<sockaddr_in>.size)
  _ = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(socketFD, $0, length) } }
  _ = withUnsafeMutablePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(socketFD, $0, &length) } }
  return Int(UInt16(bigEndian: address.sin_port))
}

@MainActor private func checkConnectionChange() async throws {
  let directory = FileManager.default.temporaryDirectory.appendingPathComponent("aac-signin-check-\(UUID().uuidString)")
  defer { try? FileManager.default.removeItem(at: directory) }
  let file = directory.appendingPathComponent("bar/accounts-connection.json")
  let real = BarConnection.configURL.deletingLastPathComponent().standardizedFileURL.path
  try expect(!file.standardizedFileURL.path.hasPrefix(real) && file.standardizedFileURL.path != BarConnection.configURL.standardizedFileURL.path,
    "Sign-in checks must use an isolated connection file")
  let fixture = SignInFixture()
  let dashboard = "http://dashboard.invalid:3000"
  try ConnectionStore.save(BarConnection(baseURL: URL(string: dashboard)!, username: "fixture", password: "fixture-old"), to: file)
  let session = ConnectionSession(fileURL: file, makeTransport: { SignInTransport(fixture) })
  try session.load()
  let saved = try Data(contentsOf: file)
  guard let live = session.client else { throw CheckFailure(description: "The saved connection must load a live client") }
  func unchanged() -> Bool {
    (try? Data(contentsOf: file)) == saved && session.client === live && session.connection?.password == "fixture-old" && !session.isChecking
  }
  let kept = "The saved connection was not changed."

  let refused = await session.change(baseURL: "http://refused.invalid:3000", username: "fixture", password: "fixture-new")
  try expect(refused == "Could not reach a dashboard at that address. \(kept)" && unchanged(),
    "A wrong address must keep the saved connection and the live client")
  let elsewhere = await session.change(baseURL: "http://elsewhere.invalid:3000", username: "fixture", password: "fixture-new")
  try expect(elsewhere == "That address answered, but not as an AI Account Center dashboard. \(kept)" && unchanged(),
    "An address that is not the dashboard must keep the saved connection and the live client")
  let rejected = await session.change(baseURL: dashboard, username: "fixture", password: "wrong-password")
  try expect(rejected == "The dashboard did not accept that username and password. \(kept)" && unchanged()
    && !fixture.requests.contains { $0.contains("/api/accounts/settings") },
    "A wrong login must keep the saved connection and the live client, and read nothing")

  _ = fixture.takeSlowLogin()
  let slow = Task { @MainActor in await session.change(baseURL: dashboard, username: "fixture-slow", password: "fixture-new") }
  var waited = 0
  while !fixture.takeSlowLogin() && waited < 500 { try await Task.sleep(nanoseconds: 10_000_000); waited += 1 }
  let checking = session.isChecking
  session.cancelCheck()
  let cancelled = await slow.value
  try expect(waited < 500 && checking && cancelled == "Connection check cancelled. \(kept)" && unchanged(),
    "Cancel during the check must keep the saved connection and the live client")

  session.checkTimeout = 0.3
  let late = await session.change(baseURL: dashboard, username: "fixture-slow", password: "fixture-new")
  session.checkTimeout = 15
  try expect(late == "The dashboard took too long to answer. \(kept)" && unchanged(),
    "A timeout must keep the saved connection and the live client")

  let invalid = await session.change(baseURL: "\(dashboard)/account", username: "fixture", password: "fixture-new")
  try expect(invalid == ConnectionCheckError.invalidDetails.errorDescription && unchanged(),
    "Invalid details must never be checked or saved")

  let before = fixture.requests.count
  let ok = await session.change(baseURL: dashboard, username: "fixture", password: "fixture-new")
  let reloaded = try BarConnection.load(from: file)
  let keys = (try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]).map { Set($0.keys) }
  let filePermissions = (try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? NSNumber)?.intValue
  let folderPermissions = (try FileManager.default.attributesOfItem(atPath: file.deletingLastPathComponent().path)[.posixPermissions] as? NSNumber)?.intValue
  try expect(Array(fixture.requests.dropFirst(before)) == ["POST dashboard.invalid/api/auth/login 200", "GET dashboard.invalid/api/accounts/settings 200"],
    "Success must log in once, then read the settings with that session")
  let savedAfter = try Data(contentsOf: file)
  try expect(ok == nil && savedAfter != saved && reloaded.password == "fixture-new"
    && reloaded.baseURL.absoluteString == dashboard && session.client !== live && session.connection?.password == "fixture-new",
    "Success must replace the saved connection and the live client")
  try expect(keys == ["baseURL", "username", "password"] && filePermissions == 0o600 && folderPermissions == 0o700,
    "The verified connection must keep the file's JSON shape and private permissions")

  let paired = directory.appendingPathComponent("paired/accounts-connection.json")
  try FileManager.default.createDirectory(at: paired.deletingLastPathComponent(), withIntermediateDirectories: true)
  try JSONSerialization.data(withJSONObject: ["baseURL": dashboard, "username": "fixture", "password": "fixture-old",
    "fixtureNote": "kept-exactly", "fixtureCount": 1] as [String: Any]).write(to: paired)
  try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: paired.path)
  let pairedSession = ConnectionSession(fileURL: paired, makeTransport: { SignInTransport(fixture) })
  try pairedSession.load()
  let pairedFailed = await pairedSession.change(baseURL: dashboard, username: "fixture", password: "wrong-password")
  let pairedOk = await pairedSession.change(baseURL: dashboard, username: "fixture", password: "fixture-new")
  let pairedObject = try JSONSerialization.jsonObject(with: Data(contentsOf: paired)) as? [String: Any]
  try expect(pairedFailed != nil && pairedOk == nil && pairedObject?["fixtureNote"] as? String == "kept-exactly"
    && (pairedObject?["fixtureCount"] as? NSNumber)?.intValue == 1 && pairedObject?["password"] as? String == "fixture-new",
    "A verified Change must keep the file's other members exactly")
  let keyed = BarConnection(baseURL: URL(string: dashboard)!, username: "fixture", deviceId: "dev_0123456789abcdef",
    deviceToken: "aacd_" + String(repeating: "A", count: 43), installId: UUID().uuidString, pairedAt: "2026-10-02T00:00:00Z")
  try ConnectionStore.write(keyed, to: paired)
  try ConnectionStore.save(BarConnection(baseURL: URL(string: dashboard)!, username: "fixture", password: "fixture-new"), to: paired)
  let overKey = try JSONSerialization.jsonObject(with: Data(contentsOf: paired)) as? [String: Any]
  try expect(overKey?["deviceToken"] == nil && overKey?["deviceId"] == nil && overKey?["version"] == nil
    && overKey?["fixtureNote"] as? String == "kept-exactly",
    "A password login saved over a paired file must drop the key")
  try ConnectionStore.write(keyed, to: paired)
  let overPassword = try JSONSerialization.jsonObject(with: Data(contentsOf: paired)) as? [String: Any]
  try expect(overPassword?["password"] == nil && overPassword?["deviceToken"] as? String == keyed.deviceToken,
    "A key saved over a password file must drop the password")

  let firstFile = directory.appendingPathComponent("first/accounts-connection.json")
  let first = ConnectionSession(fileURL: firstFile, makeTransport: { SignInTransport(fixture) })
  let firstRejected = await first.change(baseURL: dashboard, username: "fixture", password: "wrong-password")
  let firstRefused = await first.change(baseURL: "http://refused.invalid:3000", username: "fixture", password: "fixture-new")
  try expect(firstRejected == "The dashboard did not accept that username and password. Nothing was saved."
    && firstRefused == "Could not reach a dashboard at that address. Nothing was saved."
    && !FileManager.default.fileExists(atPath: firstFile.path) && first.client == nil && first.connection == nil,
    "A failed first sign-in must save nothing and leave no client")
  let firstOk = await first.change(baseURL: dashboard, username: "fixture", password: "fixture-new")
  try expect(firstOk == nil && (try? BarConnection.load(from: firstFile))?.password == "fixture-new" && first.client != nil,
    "A verified first sign-in must save the connection and connect")

  let loopback = ConnectionSession(fileURL: firstFile)
  try loopback.load()
  let loopbackSaved = try Data(contentsOf: firstFile)
  let loopbackClient = loopback.client
  let loopbackRefused = await loopback.change(baseURL: "http://127.0.0.1:\(closedLoopbackPort())", username: "fixture", password: "fixture-new")
  let loopbackAfter = try Data(contentsOf: firstFile)
  try expect(loopbackRefused == "Could not reach a dashboard at that address. \(kept)"
    && loopbackAfter == loopbackSaved && loopback.client === loopbackClient,
    "A refused loopback connection must keep the saved connection and the live client")
  try expect(ConnectionCheckError.login(status: 429) == .rateLimited && ConnectionCheckError.login(status: 302) == .notDashboard
    && ConnectionCheckError.login(status: 400) == .signInNotSetUp && ConnectionCheckError.login(status: 500) == .failed,
    "Login failures map to fixed public reasons")
}


private final class OpenProgressLog: @unchecked Sendable {
  private let lock = NSLock()
  private var values: [ClaudeOpenProgress] = []
  func add(_ value: ClaudeOpenProgress) { lock.lock(); values.append(value); lock.unlock() }
  var texts: [String] { lock.lock(); defer { lock.unlock() }; return values.map(\.text) }
  var all: [ClaudeOpenProgress] { lock.lock(); defer { lock.unlock() }; return values }
}

private final class OpenClock: @unchecked Sendable {
  private let lock = NSLock()
  private var current = Date(timeIntervalSince1970: 1_800_000_000)
  private var steps: [TimeInterval] = []
  func now() -> Date { lock.lock(); defer { lock.unlock() }; return current }
  func advance(_ interval: TimeInterval) {
    lock.lock(); current = current.addingTimeInterval(interval); steps.append(interval); lock.unlock()
  }
  var slept: [TimeInterval] { lock.lock(); defer { lock.unlock() }; return steps }
}

private final class OpenGate: @unchecked Sendable {
  private let lock = NSLock()
  private var arrivedFlag = false
  private var releasedFlag = false
  var arrived: Bool { lock.lock(); defer { lock.unlock() }; return arrivedFlag }
  var released: Bool { lock.lock(); defer { lock.unlock() }; return releasedFlag }
  func release() { lock.lock(); releasedFlag = true; lock.unlock() }
  func hold() async {
    markArrived()
    var waited = 0
    while !released && waited < 1000 { try? await Task.sleep(nanoseconds: 5_000_000); waited += 1 }
  }

  private func markArrived() { lock.lock(); arrivedFlag = true; lock.unlock() }
}

private func openOperationJSON(id: String = "op_fixture_0001", platform: String = "mac", state: String,
  confirmed: Int? = nil, total: Int? = nil, message: String? = nil) -> String {
  func number(_ value: Int?) -> String { value.map { "\($0)" } ?? "null" }
  return "{\"id\":\"\(id)\",\"platform\":\"\(platform)\",\"state\":\"\(state)\","
    + "\"confirmedCount\":\(number(confirmed)),\"totalCount\":\(number(total)),"
    + "\"message\":\(message.map { "\"\($0)\"" } ?? "null")}"
}

private func openProfileJSON(id: String = "gmail", operation: String? = nil) -> String {
  "{\"id\":\"\(id)\",\"email\":\"\(id)@example.invalid\",\"openOperation\":\(operation ?? "null")}"
}

private func openProfilesReply(_ profiles: String) -> MockReply {
  MockReply(200, Data("{\"profiles\":[\(profiles)]}".utf8))
}

private let openAcceptedReply = MockReply(202,
  Data("{\"id\":\"gmail\",\"platform\":\"mac\",\"state\":\"checking\",\"operationId\":\"op_fixture_0001\"}".utf8))
private let openOKReply = MockReply(200, Data("{\"opened\":true,\"id\":\"gmail\",\"platform\":\"mac\"}".utf8))

private let openPolling = ClaudeOpenPolling()

private func checkClaudeOpenProgress() async throws {
  let openPath = "/api/claude/desktop-profiles/gmail/open"
  let listPath = "/api/claude/desktop-profiles"

  do {
    let transport = MockTransport(replies: ["POST \(openPath)": [openOKReply]])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { log.add($0) })
    try expect(outcome?.opened == true && outcome?.finished == true && outcome?.text == "Opened",
      "A 200 Open must finish at once as opened")
    try expect(log.texts == ["Opening", "Opened"], "A 200 Open must show Opening then Opened on the row")
    let calls = await transport.recorded()
    let posts = calls.filter { $0.url.path == openPath }
    try expect(posts.count == 1 && posts[0].method == "POST", "A 200 Open must send exactly one POST")
    try expect(posts[0].headers["prefer"] == "respond-async",
      "The Open POST must opt into the progress answer with Prefer: respond-async")
    let body = try posts[0].jsonBody()
    try expect(Set(body.keys) == ["platform"] && body["platform"] as? String == "mac",
      "The Open POST body must select only the platform")
    try expect(!calls.contains { $0.url.path == listPath }, "A 200 Open must not read the profile list")
  }

  do {
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": [
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "checking"))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "copying", confirmed: 3, total: 18))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "copying", confirmed: 18, total: 18))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "opening"))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "opened"))),
      ],
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let clock = OpenClock()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, now: { clock.now() },
      sleep: { clock.advance($0) }, progress: { log.add($0) })
    try expect(log.texts == ["Opening", "Copying history", "Copying history 3 of 18",
      "Copying history 18 of 18", "Opening", "Opened"],
      "A polled Open must show the copy counts, then Opening, then Opened")
    try expect(outcome?.opened == true && outcome?.finished == true, "A polled Open must end opened")
    try expect(clock.slept == [1, 1, 1, 1, 1], "A short Open must be read about once a second")
    let calls = await transport.recorded()
    try expect(calls.filter { $0.url.path == openPath }.count == 1, "Polling must never repeat the Open POST")
    let reads = calls.filter { $0.url.path == listPath }
    try expect(reads.count == 5 && reads.allSatisfy { $0.method == "GET" && $0.url.query == nil && $0.body == nil },
      "Progress must come from a body-free GET of the profile list")
  }

  do {
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": [
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "copying", confirmed: 2, total: 9))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "failed",
          message: "Claude desktop request timed out."))),
      ],
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { log.add($0) })
    try expect(outcome?.text == "Claude desktop request timed out." && outcome?.finished == true
      && outcome?.opened == false, "A failed Open must show the server's message and must not read as opened")
    try expect(log.texts.last == "Claude desktop request timed out.", "A failed Open must end the row's progress")
    let posts = await transport.recorded()
    try expect(posts.filter { $0.url.path == openPath }.count == 1,
      "A failed Open must not be retried")
  }

  do {
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": [
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "blocked_uncertain"))),
      ],
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { log.add($0) })
    try expect(outcome?.text == ClaudeOpenFlow.historyUnconfirmed && outcome?.opened == false,
      "A blocked_uncertain Open with no message must say the history copy could not be confirmed")
    try expect(ClaudeOpenFlow.publicMessage(String(repeating: "x", count: 301)) == ClaudeOpenFlow.historyUnconfirmed
      && ClaudeOpenFlow.publicMessage("line\nFIXTURE_ONLY_PRIVATE") == ClaudeOpenFlow.historyUnconfirmed
      && ClaudeOpenFlow.publicMessage("") == ClaudeOpenFlow.historyUnconfirmed
      && ClaudeOpenFlow.publicMessage(nil) == ClaudeOpenFlow.historyUnconfirmed
      && ClaudeOpenFlow.publicMessage("Claude history copy is unconfirmed.") == "Claude history copy is unconfirmed.",
      "Only a bounded single-line server sentence may reach the row")
    try expect(log.all.last?.finished == true, "A blocked_uncertain Open must end the poll")
  }

  do {
    let transport = MockTransport(replies: ["POST \(openPath)": [MockReply(409,
      Data("{\"error\":\"FIXTURE_ONLY_PRIVATE canary\",\"code\":\"history_unconfirmed\"}".utf8))]])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    var thrown: String?
    do {
      _ = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
        profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { log.add($0) })
      throw CheckFailure(description: "A 409 history_unconfirmed Open must not succeed")
    } catch let error as BarClientError {
      guard case .status(409, let text) = error else {
        throw CheckFailure(description: "A 409 history_unconfirmed Open must keep its status")
      }
      thrown = text
    }
    try expect(thrown == ClaudeOpenFlow.historyUnconfirmed,
      "A 409 history_unconfirmed Open must say the history copy could not be confirmed")
    try expect(!(thrown ?? "").contains("FIXTURE_ONLY"), "A server error string must never reach the row")
    let calls = await transport.recorded()
    try expect(calls.filter { $0.url.path == openPath }.count == 1 && !calls.contains { $0.url.path == listPath },
      "A refused Open must send one POST and read no profile list")
  }

  do {
    let transport = MockTransport(replies: ["POST \(openPath)": [MockReply(401), openAcceptedReply]])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    var status = 0
    do {
      _ = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
        profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { _ in })
      throw CheckFailure(description: "An Open refused with 401 must not succeed")
    } catch let error as BarClientError {
      guard case .status(let actual, _) = error else {
        throw CheckFailure(description: "An Open refused with 401 must keep its status")
      }
      status = actual
    }
    let calls = await transport.recorded()
    try expect(status == 401 && calls.filter { $0.url.path == openPath }.count == 1,
      "An expired session must never re-send the Open POST")
  }

  do {
    let checking = openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "checking")))
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": Array(repeating: checking, count: 140),
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let clock = OpenClock()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, now: { clock.now() },
      sleep: { clock.advance($0) }, progress: { log.add($0) })
    try expect(outcome?.text == ClaudeOpenFlow.stillWorking && outcome?.finished == true && outcome?.opened == false,
      "A poll that never ends must say the dashboard is still working on it")
    let slept = clock.slept
    try expect(slept.count == 132 && slept.prefix(120).allSatisfy { $0 == 1 } && slept.suffix(12).allSatisfy { $0 == 5 }
      && slept.reduce(0, +) == 180,
      "The poll must read every second for two minutes, then every five seconds, and stop at three minutes")
    try expect(log.texts == ["Opening", "Copying history", ClaudeOpenFlow.stillWorking],
      "A stuck Open must keep the last text it was given, then say the dashboard is still working on it")
    let posts = await transport.recorded()
    try expect(posts.filter { $0.url.path == openPath }.count == 1,
      "Giving up must never repeat the Open POST")
  }

  do {
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": [
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "copying", confirmed: 1, total: 4))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "opened"))),
      ],
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let coordinator = ClaudeOpenCoordinator()
    let gate = OpenGate()
    let log = OpenProgressLog()
    let first = Task {
      try await ClaudeOpenFlow.run(client: client, coordinator: coordinator, profile: "gmail", platform: "mac",
        polling: openPolling, sleep: { _ in await gate.hold() }, progress: { log.add($0) })
    }
    var waited = 0
    while !gate.arrived && waited < 1000 { try await Task.sleep(nanoseconds: 5_000_000); waited += 1 }
    try expect(waited < 1000, "The first Open must reach its poll before the second is attempted")
    let refused = try await ClaudeOpenFlow.run(client: client, coordinator: coordinator, profile: "gmail",
      platform: "windows", polling: openPolling, sleep: { _ in }, progress: { _ in })
    let running = await coordinator.isRunning("gmail")
    gate.release()
    let outcome = try await first.value
    let stillRunning = await coordinator.isRunning("gmail")
    try expect(refused == nil && running, "A second Open for the same account must be refused while the first runs")
    try expect(outcome?.opened == true && !stillRunning,
      "The account must be free again once its Open ends")
    let calls = await transport.recorded()
    try expect(calls.filter { $0.url.path == openPath }.count == 1,
      "A refused second Open must send no POST at all")
    try expect(calls.filter { $0.url.path == openPath }
      .allSatisfy { ((try? $0.jsonBody()) ?? [:])["platform"] as? String == "mac" },
      "The only Open POST must be the first one's")
  }

  do {
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": [
        openProfilesReply(openProfileJSON(id: "party",
          operation: openOperationJSON(state: "opened"))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(platform: "windows", state: "opened"))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(id: "op_other", state: "opened"))),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "fixture_unknown_state"))),
        openProfilesReply(openProfileJSON(operation: nil)),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "opened"))),
      ],
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { log.add($0) })
    try expect(outcome?.opened == true && log.texts == ["Opening", "Opened"],
      "Only this profile's, this platform's and this operation's state may end the poll")
    let reads = await transport.recorded()
    try expect(reads.filter { $0.url.path == listPath }.count == 6,
      "An answer that does not match must leave the poll running")
  }

  do {
    let transport = MockTransport(replies: [
      "POST \(openPath)": [openAcceptedReply],
      "GET \(listPath)": [MockReply(500), MockReply(200, Data("{\"notProfiles\":true}".utf8)),
        openProfilesReply(openProfileJSON(operation: openOperationJSON(state: "opened")))],
    ])
    let client = AccountsClient(connection: testConnection(), transport: transport)
    let log = OpenProgressLog()
    let outcome = try await ClaudeOpenFlow.run(client: client, coordinator: ClaudeOpenCoordinator(),
      profile: "gmail", platform: "mac", polling: openPolling, sleep: { _ in }, progress: { log.add($0) })
    try expect(outcome?.opened == true && log.texts == ["Opening", "Opened"],
      "A failed or unreadable profile-list read must be retried, never answered with an invented state")
  }

  func operation(_ state: String, confirmed: Int? = nil, total: Int? = nil, message: String? = nil) throws -> ClaudeOpenOperation {
    try JSONDecoder().decode(ClaudeOpenOperation.self,
      from: Data(openOperationJSON(state: state, confirmed: confirmed, total: total, message: message).utf8))
  }
  let checking = try operation("checking")
  let copying = try operation("copying")
  let copyingCounted = try operation("copying", confirmed: 3, total: 18)
  let copyingZero = try operation("copying", confirmed: 0, total: 18)
  let copyingPartial = try operation("copying", confirmed: 3)
  let opening = try operation("opening")
  let opened = try operation("opened")
  let failed = try operation("failed", message: "Claude account could not be opened safely.")
  let blocked = try operation("blocked_uncertain")
  let unknown = try operation("fixture_unknown_state")
  try expect(ClaudeOpenFlow.text(for: checking) == "Copying history"
    && ClaudeOpenFlow.text(for: copying) == "Copying history"
    && ClaudeOpenFlow.text(for: copyingCounted) == "Copying history 3 of 18"
    && ClaudeOpenFlow.text(for: copyingZero) == "Copying history 0 of 18"
    && ClaudeOpenFlow.text(for: copyingPartial) == "Copying history"
    && ClaudeOpenFlow.text(for: opening) == "Opening"
    && ClaudeOpenFlow.text(for: opened) == "Opened"
    && ClaudeOpenFlow.text(for: failed) == "Claude account could not be opened safely."
    && ClaudeOpenFlow.text(for: blocked) == ClaudeOpenFlow.historyUnconfirmed
    && ClaudeOpenFlow.text(for: unknown) == nil,
    "The row's text must come only from the reported state and counts")
  try expect(opened.isTerminal && failed.isTerminal && blocked.isTerminal && !checking.isTerminal
    && !copying.isTerminal && !opening.isTerminal && !unknown.isTerminal,
    "Only opened, failed and blocked_uncertain end the poll")
  try expect(opened.isOpened && !failed.isOpened && !blocked.isOpened,
    "Only the opened state may read as an Open that opened Claude")
}


private func checkResetPending() throws {
  let iso = ISO8601DateFormatter()
  let now = iso.date(from: "2026-10-02T12:00:00Z")!
  let past = "2026-10-02T11:00:00Z", future = "2026-10-02T15:00:00Z"
  let reset = iso.date(from: past)!
  func window(_ resetAt: String, sampled: String? = nil, extra: String = "") throws -> AccountQuotaWindow {
    let sample = sampled.map { ",\"sampledAt\":\"\($0)\"" } ?? ""
    let json = "{\"key\":\"five_hour\",\"label\":\"Five-hour usage\",\"usedPercent\":37,\"kind\":\"rate_limit\",\"windowMinutes\":300,\"resetAt\":\"\(resetAt)\"\(sample)\(extra)}"
    return try JSONDecoder().decode(AccountQuotaWindow.self, from: Data(json.utf8))
  }
  let older = "2026-10-02T10:00:00Z", newer = "2026-10-02T11:30:00Z"
  let passed = try window(past), ahead = try window(future)
  let ownNewer = try window(past, sampled: "2026-10-02T11:45:00Z"), ownOlder = try window(past, sampled: "2026-10-02T10:30:00Z")
  let unlimited = try window(past, extra: ",\"unlimited\":true"), disabled = try window(past, extra: ",\"enabled\":false")
  try expect(TrayReset.pending(passed, accountSampledAt: older, now: now) == reset,
    "A past reset with an older sample is pending")
  try expect(TrayReset.pending(passed, accountSampledAt: newer, now: now) == nil,
    "A past reset with a newer sample shows the reading")
  try expect(TrayReset.pending(ahead, accountSampledAt: older, now: now) == nil
    && TrayReset.pending(ahead, accountSampledAt: nil, now: now) == nil,
    "A future reset shows the reading")
  try expect(TrayReset.pending(passed, accountSampledAt: nil, now: now) == reset
    && TrayReset.pending(passed, accountSampledAt: "not-a-time", now: now) == reset,
    "A past reset with no known sample time is pending")
  try expect(TrayReset.pending(ownNewer, accountSampledAt: older, now: now) == nil
    && TrayReset.pending(ownOlder, accountSampledAt: newer, now: now) == reset,
    "A window's own sample time comes before the account's")
  let balance = try JSONDecoder().decode(AccountQuotaWindow.self, from: Data(
    "{\"key\":\"credits\",\"label\":\"Credits\",\"kind\":\"balance\",\"remaining\":4,\"resetAt\":\"\(past)\"}".utf8))
  try expect(TrayReset.pending(unlimited, accountSampledAt: older, now: now) == nil
    && TrayReset.pending(disabled, accountSampledAt: older, now: now) == nil
    && TrayReset.pending(balance, accountSampledAt: older, now: now) == nil,
    "Amounts, unlimited and disabled windows are left alone")
  let forms = TrayReset.forms(reset, now: now)
  try expect(forms[0] == "\(TrayReset.at(reset, now: now)) · new reading pending" && forms[0].hasPrefix("Reset at ")
    && forms.allSatisfy { !$0.contains("%") } && TrayReset.long(reset).hasSuffix(" · new reading pending"),
    "Pending text names the reset and shows no number")

  func dashboard(sampledAt: String, resetAt: String) throws -> AccountDashboard {
    let json = """
    {"schemaVersion":1,"updatedAt":"\(older)","accounts":[{"id":"codex:a","provider":"codex","providerLabel":"Codex","label":"a",
      "email":"codex-2@example.com","plan":"pro","platform":"ubuntu","source":"Fixture","status":"cached","message":null,
      "fetchedAt":"\(sampledAt)","sampledAt":"\(sampledAt)","isActive":true,
      "windows":[{"key":"seven_day","label":"Weekly","usedPercent":9.25,"windowMinutes":10080,"resetAt":"\(resetAt)"}],
      "capabilities":{"codexProfile":"a","claudePlatforms":[]}}]}
    """
    return try JSONDecoder().decode(AccountDashboard.self, from: Data(json.utf8))
  }
  let saved = TrayFormat.referenceNow
  defer { TrayFormat.referenceNow = saved }
  TrayFormat.referenceNow = now
  let pending = try dashboard(sampledAt: older, resetAt: past)
  let fresh = try dashboard(sampledAt: newer, resetAt: past)
  try expect(MenuBarReading.make(dashboard: pending, provider: "codex", mode: .remaining) == nil
    && MenuBarReading.make(dashboard: fresh, provider: "codex", mode: .remaining)?.text == TrayFormat.percent(90.75),
    "The menu bar hides a weekly reading from before its reset and shows a newer one")
  let soon = try dashboard(sampledAt: older, resetAt: "2026-10-02T12:00:30Z")
  try expect(soon.pendingResetKeys(now: now).isEmpty && soon.pendingResetKeys(now: now.addingTimeInterval(60)) == ["codex:a|seven_day"],
    "A window flips to pending when its reset passes while the panel is open")
}

private func checkMenuBarSelection() throws {
  func window(_ key: String, _ label: String, _ values: [String: Any] = [:]) -> [String: Any] {
    var result: [String: Any] = [
      "key": key, "label": label, "usedPercent": NSNull(), "remainingPercent": NSNull(), "resetAt": NSNull(),
      "windowMinutes": NSNull(), "used": NSNull(), "limit": NSNull(), "unit": NSNull(),
    ]
    for (name, value) in values { result[name] = value }
    return result
  }
  let original = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (original["accounts"] as! [[String: Any]])[0]
  func account(_ id: String, _ provider: String, email: String, windows: [[String: Any]], active: Bool = false) -> [String: Any] {
    var value = prototype
    value["id"] = id
    value["provider"] = provider
    value["email"] = email
    value["windows"] = windows
    value["isActive"] = active
    return value
  }
  func dashboard(codexActive: String, agyActive: String) throws -> AccountDashboard {
    var object = original
    object["accounts"] = [
      account("codex-a", "codex", email: "codex-a@example.invalid", windows: [
        window("five_hour", "5h", ["usedPercent": 40]), window("seven_day", "week", ["usedPercent": 10]),
      ], active: codexActive == "codex-a"),
      account("codex-b", "codex", email: "codex-b@example.invalid", windows: [
        window("five_hour", "5h", ["usedPercent": 70]), window("seven_day", "week", ["usedPercent": 20]),
      ], active: codexActive == "codex-b"),
      account("claude-a", "claude", email: "claude-a@example.invalid", windows: [
        window("five_hour", "Five-hour usage", ["usedPercent": 12]),
        window("seven_day", "Weekly usage", ["usedPercent": 34]),
      ]),
      account("claude-b", "claude", email: "claude-b@example.invalid", windows: [
        window("seven_day", "Weekly usage", ["usedPercent": 78]),
      ]),
      account("agy-a", "antigravity", email: "agy-a@example.invalid", windows: [
        window("cli-gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 5, "windowMinutes": 300]),
      ], active: agyActive == "agy-a"),
      account("agy-b", "antigravity", email: "agy-b@example.invalid", windows: [
        window("cli-gemini-5h", "Gemini Models · 5-hour", ["usedPercent": 60, "windowMinutes": 300]),
      ], active: agyActive == "agy-b"),
      account("cursor-a", "cursor", email: "cursor-a@example.invalid", windows: [
        window("seven_day", "Weekly", ["usedPercent": 25, "windowMinutes": 10080]),
      ]),
      account("cursor-b", "cursor", email: "cursor-b@example.invalid", windows: [
        window("seven_day", "Weekly", ["usedPercent": 50, "windowMinutes": 10080]),
      ]),
      account("qwen-a", "qwen", email: "qwen-a@example.invalid", windows: [
        window("five_hour", "Five-hour", ["usedPercent": 60, "windowMinutes": 300]),
      ]),
      account("zai-a", "zai", email: "zai-a@example.invalid", windows: [
        window("five_hour", "Five-hour", ["usedPercent": 120, "windowMinutes": 300]),
      ]),
      account("opencode-a", "opencode-go", email: "opencode-a@example.invalid", windows: [
        window("monthly", "Monthly", ["usedPercent": 27, "windowMinutes": 43200]),
      ]),
    ]
    return try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let first = try dashboard(codexActive: "codex-a", agyActive: "agy-a")
  try expect(MenuBarReading.make(dashboard: first, provider: "codex", mode: .used)?.value == 40
    && MenuBarReading.make(dashboard: first, provider: "codex", mode: .used)?.detail == "Codex · codex-a@example.invalid · 5-hour used",
    "Codex must show the active account's 5-hour window and name it in the tooltip")
  let flipped = try dashboard(codexActive: "codex-b", agyActive: "agy-b")
  try expect(MenuBarReading.make(dashboard: flipped, provider: "codex", mode: .used)?.value == 70
    && MenuBarReading.make(dashboard: flipped, provider: "antigravity", mode: .used)?.value == 60,
    "The reading must follow the newly active Codex and Antigravity accounts")
  try expect(MenuBarReading.make(dashboard: first, provider: "antigravity", mode: .used)?.value == 5,
    "Antigravity must show its active account")
  try expect(MenuBarReading.make(dashboard: first, provider: "cursor", mode: .used)?.value == 25,
    "A provider with several accounts shows the first one")
  try expect(MenuBarReading.make(dashboard: first, provider: "qwen", mode: .used)?.value == 60,
    "A provider with one account shows it")
  try expect(MenuBarReading.make(dashboard: first, provider: "claude", mode: .used, claudeAccountID: "claude-a")?.value == 12
    && MenuBarReading.make(dashboard: first, provider: "claude", mode: .used, claudeAccountID: "claude-b")?.value == 78
    && MenuBarReading.make(dashboard: first, provider: "claude", mode: .used, claudeAccountID: "claude-b")?.detail
    == "Claude · claude-b@example.invalid · Weekly used",
    "Claude shows the picked account: its 5-hour window, else its weekly one")
  var collisionObject = original
  collisionObject["accounts"] = [
    account("claude-x", "claude", email: "user@plum.invalid", windows: [
      window("five_hour", "Five-hour usage", ["usedPercent": 12]),
    ]),
    account("claude-y", "claude", email: "user@party.invalid", windows: [
      window("five_hour", "Five-hour usage", ["usedPercent": 34]),
    ]),
  ]
  let collision = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: collisionObject))
  try expect(MenuBarReading.make(dashboard: collision, provider: "claude", mode: .used, claudeAccountID: "claude-y")?.detail
    == "Claude · user@party.invalid · 5-hour used"
    && MenuBarReading.make(dashboard: collision, provider: "claude", mode: .used, claudeAccountID: "claude-x")?.detail
    == "Claude · user@plum.invalid · 5-hour used",
    "When two accounts shorten to one name, the tag must name the full identity")
  try expect(MenuBarReading.showHelp == "Choose which provider's usage number appears in the menu bar."
    && MenuBarReading.claudeAccountHelp == "Choose which Claude account the menu bar number comes from.",
    "The Show and Claude account hover tags must describe their picker")
  try expect(MenuBarReading.valueHelp(dashboard: first, provider: "codex", mode: .used)
    == "Whether the menu bar shows Used or Remaining for codex-a@example.invalid.",
    "The Value hover tag must name the Codex account actually shown")
  try expect(MenuBarReading.valueHelp(dashboard: collision, provider: "claude", mode: .used, claudeAccountID: "claude-y")
    == "Whether the menu bar shows Used or Remaining for user@party.invalid.",
    "The Value hover tag must name the full identity when two accounts shorten alike")
  guard let codexShown = MenuBarReading.make(dashboard: first, provider: "codex", mode: .used) else {
    throw CheckFailure(description: "The Codex fixture must produce a menu-bar reading")
  }
  try expect(codexShown.accountName == "codex-a@example.invalid"
    && codexShown.detail == "Codex · codex-a@example.invalid · 5-hour used",
    "The Show preview must name the full account identity, not the short local-part")
  try expect(MenuBarReading.valueHelp(dashboard: first, provider: "codex", mode: .used)
    == "Whether the menu bar shows Used or Remaining for \(codexShown.accountName).",
    "The Value hover tag must name exactly the account the Show preview names")
  guard let claudeShown = MenuBarReading.make(dashboard: first, provider: "claude", mode: .used,
    claudeAccountID: "claude-b") else {
    throw CheckFailure(description: "The picked Claude fixture must produce a menu-bar reading")
  }
  try expect(MenuBarReading.valueHelp(dashboard: first, provider: "claude", mode: .used, claudeAccountID: "claude-b")
    == "Whether the menu bar shows Used or Remaining for \(claudeShown.accountName).",
    "The Value hover tag must name the picked Claude account exactly as the Show preview does")
  func realCodex(_ id: String, _ label: String, _ email: String, active: Bool) -> [String: Any] {
    var value = account(id, "codex", email: email, windows: [
      window("five_hour", "5h", ["usedPercent": 40]),
      window("seven_day", "week", ["usedPercent": 10]),
    ], active: active)
    value["label"] = label
    return value
  }
  func realShape(activeCodex: String) throws -> AccountDashboard {
    var object = original
    object["accounts"] = [
      realCodex("codex:gmail", "gmail", "gmail-user@example.invalid", active: activeCodex == "codex:gmail"),
      realCodex("codex:party", "party", "party-user@example.invalid", active: activeCodex == "codex:party"),
      realCodex("codex:gio", "gio", "gio-user@example.invalid", active: activeCodex == "codex:gio"),
    ]
    return try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let live = try realShape(activeCodex: "codex:gmail")
  guard let liveReading = MenuBarReading.make(dashboard: live, provider: "codex", mode: .used) else {
    throw CheckFailure(description: "The real-shaped fixture must produce a menu-bar reading")
  }
  try expect(liveReading.accountName == "gmail-user@example.invalid"
    && liveReading.detail == "Codex · gmail-user@example.invalid · 5-hour used",
    "Show must display the full email of the ACTIVE Codex account, not a short label")
  try expect(MenuBarReading.valueHelp(dashboard: live, provider: "codex", mode: .used)
    == "Whether the menu bar shows Used or Remaining for \(liveReading.accountName).",
    "Value must name exactly the active account Show displays (gmail, not party)")
  for (activeID, email) in [("codex:party", "party-user@example.invalid"), ("codex:gio", "gio-user@example.invalid")] {
    let switched = try realShape(activeCodex: activeID)
    guard let switchedReading = MenuBarReading.make(dashboard: switched, provider: "codex", mode: .used) else {
      throw CheckFailure(description: "The switched fixture must produce a menu-bar reading")
    }
    try expect(switchedReading.accountName == email
      && switchedReading.detail.contains(email)
      && MenuBarReading.valueHelp(dashboard: switched, provider: "codex", mode: .used)
      == "Whether the menu bar shows Used or Remaining for \(email).",
      "Show and Value must follow the newly active Codex account together (\(email))")
  }
  try expect(MenuBarReading.showHelp(dashboard: live, provider: "codex", mode: .used)
    == "Choose which provider's usage number appears in the menu bar. Now showing gmail-user@example.invalid."
    && MenuBarReading.showHelp(for: liveReading) == MenuBarReading.showHelp(dashboard: live, provider: "codex", mode: .used)
    && MenuBarReading.valueHelp(for: liveReading) == MenuBarReading.valueHelp(dashboard: live, provider: "codex", mode: .used),
    "The Show hover tag must name the active Codex account Show displays, in full")
  for (activeID, email) in [("codex:party", "party-user@example.invalid"), ("codex:gio", "gio-user@example.invalid")] {
    let switched = try realShape(activeCodex: activeID)
    let show = MenuBarReading.showHelp(dashboard: switched, provider: "codex", mode: .remaining)
    let value = MenuBarReading.valueHelp(dashboard: switched, provider: "codex", mode: .remaining)
    try expect(show.hasSuffix("Now showing \(email).") && value.hasSuffix("for \(email).")
      && !show.contains("gmail-user") && !value.contains("gmail-user"),
      "The Show and Value hover tags must follow the newly active Codex account together (\(email))")
  }
  try expect(MenuBarReading.showHelp(dashboard: first, provider: "claude", mode: .used, claudeAccountID: "claude-b")
    == "Choose which provider's usage number appears in the menu bar. Now showing claude-b@example.invalid.",
    "The Show hover tag must name the picked Claude account")
  try expect(MenuBarReading.showHelp(dashboard: first, provider: MenuBarReading.nothingProvider, mode: .used)
    == "Choose which provider's usage number appears in the menu bar. Now showing the logo only."
    && MenuBarReading.showHelp(for: nil) == MenuBarReading.showHelp(dashboard: nil, provider: "codex", mode: .used)
    && MenuBarReading.valueHelp(for: nil) == MenuBarReading.valueHelpHidden,
    "With no reading shown, the Show hover tag says the logo shows alone")
  try expect(MenuBarReading.valueHelp(dashboard: first, provider: MenuBarReading.nothingProvider, mode: .used)
    == MenuBarReading.valueHelpHidden
    && MenuBarReading.valueHelp(dashboard: nil, provider: "codex", mode: .used) == MenuBarReading.valueHelpHidden
    && MenuBarReading.valueHelpHidden == "Whether the menu bar would show Used or Remaining.",
    "With no reading shown, the Value hover tag stays generic")
  try expect(MenuBarReading.make(dashboard: first, provider: "claude", mode: .used)?.value == 12,
    "With no Claude account picked, the first Claude account shows")
  try expect(MenuBarReading.make(dashboard: first, provider: "claude", mode: .used, claudeAccountID: "gone")?.value == 12,
    "A picked Claude account that is no longer reported falls back to the first one")
  try expect(MenuBarReading.make(dashboard: first, provider: "codex", mode: .remaining)?.value == 60
    && MenuBarReading.make(dashboard: first, provider: "codex", mode: .remaining)?.text == "60%",
    "Remaining must read 100 minus used")
  try expect(MenuBarReading.make(dashboard: first, provider: "zai", mode: .used)?.value == 120
    && MenuBarReading.make(dashboard: first, provider: "zai", mode: .remaining)?.value == 0,
    "Past 100%, used shows the real value and remaining floors at zero")
  try expect(MenuBarReading.make(dashboard: first, provider: MenuBarReading.nothingProvider, mode: .used) == nil
    && MenuBarReading.make(dashboard: first, provider: "nope", mode: .used) == nil
    && MenuBarReading.make(dashboard: first, provider: "opencode-go", mode: .used) == nil
    && MenuBarReading.make(dashboard: nil, provider: "codex", mode: .used) == nil,
    "Nothing, unknown providers, no 5-hour or weekly window and no dashboard show no number")

  let saved = TrayFormat.referenceNow
  defer { TrayFormat.referenceNow = saved }
  TrayFormat.referenceNow = ISO8601DateFormatter().date(from: "2026-10-02T12:00:00Z")!
  var pendingObject = original
  pendingObject["accounts"] = [
    account("codex-p", "codex", email: "codex-p@example.invalid", windows: [
      window("five_hour", "5h", ["usedPercent": 40, "resetAt": "2026-10-02T11:00:00Z"]),
      window("seven_day", "week", ["usedPercent": 10, "resetAt": "2026-10-09T11:00:00Z"]),
    ], active: true),
  ]
  let pendingDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: pendingObject))
  try expect(MenuBarReading.make(dashboard: pendingDashboard, provider: "codex", mode: .used) == nil,
    "A reset-pending 5-hour window shows the icon alone, never 0% or the weekly fallback")
  var unavailableObject = original
  unavailableObject["accounts"] = [
    account("codex-u", "codex", email: "codex-u@example.invalid", windows: [
      window("five_hour", "5h", ["resetAt": "2026-10-09T11:00:00Z"]),
    ], active: true),
  ]
  let unavailableDashboard = try JSONDecoder().decode(AccountDashboard.self,
    from: JSONSerialization.data(withJSONObject: unavailableObject))
  try expect(MenuBarReading.make(dashboard: unavailableDashboard, provider: "codex", mode: .used) == nil,
    "A 5-hour window with no reading shows the icon alone, never 0%")
}

private func checkStatusItemToggle() throws {
  let button = CGRect(x: 100, y: 900, width: 40, height: 22)
  try expect(!StatusItemClick.isOutsideClick(at: CGPoint(x: 120, y: 911), buttonFrame: button, buttonActs: true),
    "A press on the status-item button must not dismiss the panel")
  try expect(!StatusItemClick.isOutsideClick(at: CGPoint(x: 100.5, y: 900.5), buttonFrame: button, buttonActs: true)
    && !StatusItemClick.isOutsideClick(at: CGPoint(x: 139.5, y: 921.5), buttonFrame: button, buttonActs: true),
    "Presses just inside the button's edges must not dismiss the panel")
  try expect(StatusItemClick.isOutsideClick(at: CGPoint(x: 99.9, y: 911), buttonFrame: button, buttonActs: true)
    && StatusItemClick.isOutsideClick(at: CGPoint(x: 140.1, y: 911), buttonFrame: button, buttonActs: true)
    && StatusItemClick.isOutsideClick(at: CGPoint(x: 120, y: 500), buttonFrame: button, buttonActs: true)
    && StatusItemClick.isOutsideClick(at: CGPoint(x: 120, y: 911), buttonFrame: button, buttonActs: false),
    "Presses off the button, or that the button ignores, must still dismiss the panel")
}

private func printJSON(_ object: [String: Any]) throws {
  let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
  print(String(decoding: data, as: UTF8.self))
}

private func checkLive() async {
  do {
    let connection = try BarConnection.load()
    let client = AccountsClient(connection: connection)
    let dashboard = try await client.dashboard(refresh: false)
    let passed = dashboard.schemaVersion == 1
    let statusCounts = Dictionary(grouping: dashboard.accounts, by: \.status).mapValues { $0.count }
    try printJSON([
      "passed": passed,
      "schemaVersion": dashboard.schemaVersion,
      "accountCount": dashboard.accounts.count,
      "providers": Array(Set(dashboard.accounts.map(\.provider))).sorted(),
      "statusCounts": statusCounts,
    ])
    if !passed { exit(1) }
  } catch {
    try? printJSON(["passed": false, "error": safeLiveError(error)])
    exit(1)
  }
}



private final class FakeDashboard: @unchecked Sendable {
  struct Device { var id: String; var token: String; var installId: String?; var previous: String?; var revoked: String? }
  private let lock = NSLock()
  var username = "owner"
  var password = "fixture-pass-1"
  var accessMode = "login"
  var trustLocalNetwork = true
  var peerTrusted = true
  var peer = "192.168.10.23"
  var supportsPairing = true
  var setupCode = "K7QF2MXD"
  var failures = 0
  var rotateAfter = "2099-01-01T00:00:00Z"
  var revokedFields: [String: String] = [:]
  var meFails = false
  var refuseRotate = false
  var pairDelay: Double = 0
  var deleteFails = false
  private(set) var devices: [Device] = []
  private(set) var log: [String] = []
  private(set) var authorizations: [String] = []
  private var counter = 0

  func with<T>(_ body: (FakeDashboard) -> T) -> T { lock.lock(); defer { lock.unlock() }; return body(self) }
  func record(_ line: String, auth: String?) { lock.lock(); log.append(line); authorizations.append(auth ?? ""); lock.unlock() }
  var requests: [String] { lock.lock(); defer { lock.unlock() }; return log }
  var auths: [String] { lock.lock(); defer { lock.unlock() }; return authorizations }
  var deviceList: [Device] { lock.lock(); defer { lock.unlock() }; return devices }

  func newToken() -> String {
    counter += 1
    let seed = String(format: "%043d", counter)
    return "aacd_" + seed.replacingOccurrences(of: "0", with: "A")
  }
  func pair(installId: String?) -> Device {
    lock.lock(); defer { lock.unlock() }
    for index in devices.indices where devices[index].installId != nil && devices[index].installId == installId && devices[index].revoked == nil {
      devices[index].revoked = "replaced"
    }
    counter += 1
    let device = Device(id: String(format: "dev_%016x", counter), token: "aacd_" + String(format: "%043d", counter).replacingOccurrences(of: "0", with: "B"),
      installId: installId, previous: nil, revoked: nil)
    devices.append(device)
    return device
  }
  func device(for token: String) -> (index: Int, code: String?)? {
    lock.lock(); defer { lock.unlock() }
    guard let index = devices.firstIndex(where: { $0.token == token || $0.previous == token }) else { return nil }
    let device = devices[index]
    if let reason = device.revoked { return (index, reason == "expired" ? "device_expired" : "device_revoked") }
    if device.previous == token { return (index, nil) }
    devices[index].previous = nil
    return (index, nil)
  }
  func revoke(_ index: Int, _ reason: String) { lock.lock(); devices[index].revoked = reason; lock.unlock() }
  func rotate(_ index: Int) -> String {
    lock.lock(); defer { lock.unlock() }
    counter += 1
    let token = "aacd_" + String(format: "%043d", counter).replacingOccurrences(of: "0", with: "C")
    devices[index].previous = devices[index].token
    devices[index].token = token
    return token
  }
}

private actor FakeDashboardTransport: BarHTTPTransport {
  let fake: FakeDashboard
  private var cookie = false
  init(_ fake: FakeDashboard) { self.fake = fake }

  func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
    let url = request.url!
    let host = url.host ?? ""
    let method = request.httpMethod ?? "GET"
    let auth = request.value(forHTTPHeaderField: "Authorization")
    func reply(_ status: Int, _ object: Any = [String: Any](), headers: [String: String]? = nil) -> (Data, HTTPURLResponse) {
      fake.record("\(method) \(host)\(url.path) \(status)", auth: auth)
      let data = (try? JSONSerialization.data(withJSONObject: object)) ?? Data("{}".utf8)
      return (data, HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)!)
    }
    if host.hasPrefix("refused.") || host == "192.168.77.77" { throw URLError(.cannotConnectToHost) }
    if host.hasPrefix("ats.") { throw URLError(.appTransportSecurityRequiresSecureConnection) }
    if host.hasPrefix("slow.") { try await Task.sleep(nanoseconds: 30_000_000_000) }
    if host.hasPrefix("elsewhere.") {
      fake.record("\(method) \(host)\(url.path) 404", auth: auth)
      return (Data("<html>Not found</html>".utf8), HTTPURLResponse(url: url, statusCode: 404, httpVersion: "HTTP/1.1", headerFields: nil)!)
    }
    let body = (try? JSONSerialization.jsonObject(with: request.httpBody ?? Data())) as? [String: Any] ?? [:]
    let secure = fake.with { $0.trustLocalNetwork && $0.peerTrusted }
    let connection: [String: Any] = fake.with { ["peer": $0.peer, "trusted": $0.trustLocalNetwork && $0.peerTrusted] }
    switch (method, url.path) {
    case ("GET", "/api/auth/check"):
      return reply(200, fake.with { ["accessMode": $0.accessMode, "authenticated": false, "username": NSNull(),
        "setupCodeRequired": $0.accessMode == "setup", "secureTransport": false, "trustedLocalNetwork": $0.trustLocalNetwork,
        "connection": connection] as [String: Any] })
    case ("GET", "/api/auth/setup"):
      return reply(200, fake.with { ["enabled": true, "configured": $0.accessMode != "setup", "setupCodeRequired": $0.accessMode == "setup",
        "secureTransport": false, "trustedLocalNetwork": $0.trustLocalNetwork, "connection": connection] as [String: Any] })
    case ("POST", "/api/auth/setup"):
      guard fake.with({ $0.accessMode == "setup" }) else { return reply(409, ["code": "already_configured"]) }
      guard secure else { return reply(403, ["code": "secure_transport_required"]) }
      guard let code = body["setupCode"] as? String else { return reply(403, ["code": "setup_code_required"]) }
      guard code.filter({ $0.isLetter || $0.isNumber }).uppercased() == fake.with({ $0.setupCode }) else {
        return reply(403, ["code": "setup_code_invalid", "triesLeft": 4])
      }
      if let password = body["password"] as? String, password.count < 8 { return reply(400, ["code": "weak_password", "reason": "too_short"]) }
      fake.with { $0.accessMode = "login"; $0.username = body["username"] as? String ?? ""; $0.password = body["password"] as? String ?? "" }
      return reply(201, ["ok": true])
    case ("POST", "/api/auth/devices/pair"):
      guard fake.with({ $0.supportsPairing }) else { return reply(404, ["error": "Not found"]) }
      guard secure else { return reply(403, ["code": "secure_transport_required"]) }
      if fake.with({ $0.failures >= 5 }) { return reply(429, ["code": "rate_limited", "retryAfterSeconds": 600], headers: ["Retry-After": "600"]) }
      guard Set(body.keys).isSubset(of: ["username", "password", "deviceName", "platform", "installId", "appVersion"]),
        body["platform"] as? String == "mac" else { return reply(400, ["code": "invalid_body"]) }
      guard body["username"] as? String == fake.with({ $0.username }), body["password"] as? String == fake.with({ $0.password }) else {
        let left = fake.with { dashboard -> Int in dashboard.failures += 1; return 5 - dashboard.failures }
        return reply(401, ["code": "invalid_credentials", "triesLeft": left])
      }
      let device = fake.pair(installId: body["installId"] as? String)
      let delay = fake.with { $0.pairDelay }
      if delay > 0 { try await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000)) }
      return reply(201, ["deviceId": device.id, "token": device.token, "name": body["deviceName"] as? String ?? "",
        "platform": "mac", "pairedAt": "2026-10-02T15:00:00.000Z", "rotateAfter": fake.with { $0.rotateAfter }])
    case ("POST", "/api/auth/login"):
      guard body["username"] as? String == fake.with({ $0.username }), body["password"] as? String == fake.with({ $0.password })
      else { return reply(401, ["code": "invalid_credentials", "triesLeft": 4]) }
      cookie = true
      return reply(200, ["success": true])
    case ("GET", "/api/accounts/settings"):
      return cookie && auth == nil ? reply(200, ["refreshIntervalSeconds": 60]) : reply(401, ["code": "auth_required"])
    default: break
    }
    guard let auth, auth.hasPrefix("Bearer ") else {
      if url.path == "/api/accounts/dashboard" && cookie { return (dashboardJSON, HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!) }
      return reply(401, ["code": "auth_required"])
    }
    let token = String(auth.dropFirst(7))
    guard let found = fake.device(for: token) else { return reply(401, ["code": "invalid_token"]) }
    if let code = found.code {
      var object: [String: Any] = ["error": "fixed", "code": code]
      for (key, value) in fake.with({ $0.revokedFields }) { object[key] = value }
      return reply(401, object)
    }
    switch (method, url.path) {
    case ("GET", "/api/auth/devices/me"):
      if fake.with({ $0.meFails }) { throw URLError(.timedOut) }
      return reply(200, ["id": fake.deviceList[found.index].id, "name": "Mac", "platform": "mac", "pairedAt": "2026-10-02T15:00:00.000Z",
        "rotateAfter": fake.with { $0.rotateAfter }, "idleExpiresAt": "2026-12-31T15:00:00.000Z"])
    case ("POST", "/api/auth/devices/me/rotate"):
      if fake.with({ $0.refuseRotate }) || !secure { return reply(403, ["code": "secure_transport_required"]) }
      let next = fake.rotate(found.index)
      fake.with { $0.rotateAfter = "2099-01-01T00:00:00Z" }
      return reply(200, ["token": next, "rotateAfter": "2099-01-01T00:00:00Z"])
    case ("DELETE", "/api/auth/devices/me"):
      if fake.with({ $0.deleteFails }) { throw URLError(.timedOut) }
      fake.revoke(found.index, "self")
      fake.record("\(method) \(host)\(url.path) 204", auth: auth)
      return (Data(), HTTPURLResponse(url: url, statusCode: 204, httpVersion: "HTTP/1.1", headerFields: nil)!)
    case ("GET", "/api/accounts/dashboard"):
      fake.record("\(method) \(host)\(url.path) 200", auth: auth)
      return (dashboardJSON, HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!)
    case ("GET", "/api/claude/desktop-profiles"):
      return reply(200, ["profiles": [[String: Any]]()])
    case ("POST", _), ("PUT", _):
      return reply(200, [String: Any]())
    default:
      return reply(403, ["code": "device_scope"])
    }
  }
}

private func pairingDirectory(_ name: String) throws -> URL {
  let directory = FileManager.default.temporaryDirectory.appendingPathComponent("aac-pairing-check-\(name)-\(UUID().uuidString)")
  let real = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".ccs").standardizedFileURL.path
  try expect(!directory.standardizedFileURL.path.hasPrefix(real), "Pairing checks must never use ~/.ccs")
  return directory
}

private func permissions(_ url: URL) -> Int? {
  (try? FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? NSNumber)?.intValue
}

private func jsonKeys(_ url: URL) -> Set<String> {
  ((try? JSONSerialization.jsonObject(with: Data(contentsOf: url))) as? [String: Any]).map { Set($0.keys) } ?? []
}

private let sampleToken = "aacd_" + String(repeating: "Z", count: 43)

private func checkConnectionVersions() async throws {
  let directory = try pairingDirectory("versions")
  defer { try? FileManager.default.removeItem(at: directory) }
  let file = directory.appendingPathComponent("bar/accounts-connection.json")
  let base = URL(string: "http://192.168.10.10:3000")!
  let install = UUID().uuidString
  let v2 = BarConnection(baseURL: base, username: "owner", deviceId: "dev_00000000000000aa", deviceToken: sampleToken,
    installId: install, pairedAt: "2026-10-02T15:00:00Z")
  try ConnectionStore.write(v2, to: file)
  let loaded = try BarConnection.load(from: file)
  try expect(loaded.isPaired && !loaded.hasPassword && loaded.version == 2 && loaded.installId == install,
    "A version 2 file must load as paired, with no password")
  try expect(jsonKeys(file) == ["version", "baseURL", "username", "deviceId", "deviceToken", "installId", "pairedAt"]
    && permissions(file) == 0o600 && permissions(file.deletingLastPathComponent()) == 0o700,
    "Version 2 must hold exactly the contract's members in a 0600 file in a 0700 folder")
  let leftovers = try FileManager.default.contentsOfDirectory(atPath: file.deletingLastPathComponent().path).filter { $0.hasSuffix(".tmp") }
  try expect(leftovers.isEmpty, "The private writer must leave no temporary file")
  let out = v2.signingOut(SignedOutNote(reason: "device_revoked", at: "2026-10-02T16:00:00Z"))
  try ConnectionStore.write(out, to: file)
  let signedOut = try BarConnection.load(from: file)
  try expect(signedOut.isSignedOut && signedOut.deviceToken == nil && signedOut.deviceId == nil
    && signedOut.username == "owner" && signedOut.baseURL == base && signedOut.installId == install
    && signedOut.signedOut?.reason == "device_revoked" && !jsonKeys(file).contains("password"),
    "A signed-out file keeps the address, username and install id, and no key")
  let bad: [[String: Any]] = [
    ["version": 2, "baseURL": base.absoluteString, "username": "owner", "password": "pw", "deviceId": "dev_00000000000000aa", "deviceToken": sampleToken],
    ["version": 2, "baseURL": base.absoluteString, "username": "owner", "deviceToken": sampleToken],
    ["version": 2, "baseURL": base.absoluteString, "username": "owner", "deviceId": "dev_00000000000000aa", "deviceToken": "aacd_short"],
    ["baseURL": base.absoluteString, "username": "owner", "password": "pw", "deviceToken": sampleToken, "deviceId": "dev_00000000000000aa"],
    ["version": 2, "baseURL": base.absoluteString, "username": "owner"],
    ["version": 2, "baseURL": base.absoluteString, "username": "owner", "deviceId": "dev_00000000000000aa", "deviceToken": sampleToken,
     "installId": "not-a-uuid"],
    ["version": 3, "baseURL": base.absoluteString, "username": "owner", "deviceId": "dev_00000000000000aa", "deviceToken": sampleToken],
    ["version": 2, "baseURL": "http://192.168.10.10:3000/path", "username": "owner", "deviceId": "dev_00000000000000aa", "deviceToken": sampleToken],
  ]
  for object in bad {
    try ConnectionStore.writePrivately(JSONSerialization.data(withJSONObject: object), to: file)
    try await expectError(.invalidConnection, "Mixed or malformed connection shapes must be refused") {
      _ = try BarConnection.load(from: file)
    }
  }
  try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: file.path)
  try await expectError(.privateConfigRequired, "A version 2 file readable by others must be refused") {
    _ = try BarConnection.load(from: file)
  }
  try expect(BarConnection.configURL.lastPathComponent == "accounts-connection.json"
    && BarConnection.rollbackURL().lastPathComponent == "accounts-connection.v1-rollback.json",
    "The connection and its rollback copy keep the contract's file names")
}

private func checkBearerClient() async throws {
  let fake = FakeDashboard()
  let transport = FakeDashboardTransport(fake)
  let device = fake.pair(installId: UUID().uuidString)
  let base = URL(string: "http://192.168.10.10:3000")!
  let connection = BarConnection(baseURL: base, username: "owner", deviceId: device.id, deviceToken: device.token,
    installId: UUID().uuidString, pairedAt: "2026-10-02T15:00:00Z")
  let client = AccountsClient(connection: connection, transport: transport)
  _ = try await client.dashboard()
  try await client.openClaude(profile: "alpha", platform: "windows")
  _ = try await client.claudeDesktopProfiles()
  let me = try await client.deviceSelf()
  try expect(me.id == device.id && me.rotateAfter != nil, "devices/me must read this tray's own record")
  let requests = fake.requests, auths = fake.auths
  try expect(!requests.contains { $0.contains("/api/auth/login") }, "A paired tray never logs in with a password")
  try expect(auths.count == requests.count && auths.allSatisfy { $0 == "Bearer \(device.token)" },
    "Every request of a paired tray must carry its device key as Authorization: Bearer")

  for (code, expected) in [("device_revoked", "device_revoked"), ("device_expired", "device_expired")] {
    fake.revoke(fake.deviceList.firstIndex { $0.id == device.id }!, code == "device_expired" ? "expired" : "dashboard")
    do {
      _ = try await client.dashboard()
      throw CheckFailure(description: "A revoked key must not read the dashboard")
    } catch BarClientError.signedOut(let note) {
      try expect(note.reason == expected && AccountFormatting.date(note.at) != nil && note.revokedBy == nil,
        "A 401 \(code) must become a sign-out note with the time it was noticed")
    }
  }
  fake.with { $0.revokedFields = ["revokedAt": "2026-10-02T14:41:00.000Z", "revokedReason": "revoke-all", "revokedBy": "owner"] }
  do {
    _ = try await client.dashboard()
  } catch BarClientError.signedOut(let note) {
    try expect(note.revokedBy == "owner" && note.revokedReason == "revoke-all" && note.at == "2026-10-02T14:41:00.000Z",
      "Who and when are kept when the dashboard sends them")
  }
  fake.with { $0.revokedFields = ["revokedAt": "yesterday", "revokedReason": "Revoke All\n", "revokedBy": "x\nInjected"] }
  do {
    _ = try await client.dashboard()
  } catch BarClientError.signedOut(let note) {
    try expect(note.revokedBy == nil && note.revokedReason == nil && note.at != "yesterday",
      "Malformed who and when fields from the dashboard are dropped, never shown")
  }
  let stranger = AccountsClient(connection: BarConnection(baseURL: base, username: "owner", deviceId: "dev_00000000000000ff",
    deviceToken: sampleToken, installId: UUID().uuidString, pairedAt: "2026-10-02T15:00:00Z"), transport: transport)
  do {
    _ = try await stranger.dashboard()
    throw CheckFailure(description: "An unknown key must not read the dashboard")
  } catch BarClientError.signedOut(let note) {
    try expect(note.reason == "invalid_token", "An unknown key is invalid_token")
  }
  let unavailable = MockTransport(replies: ["GET /api/accounts/dashboard": [MockReply(503, Data("{\"code\":\"auth_store_unavailable\"}".utf8))]])
  let busy = AccountsClient(connection: connection, transport: unavailable)
  do {
    _ = try await busy.dashboard()
    throw CheckFailure(description: "503 must fail")
  } catch BarClientError.status(let status, let message) {
    try expect(status == 503 && message == "The dashboard cannot check paired trays right now. Try again shortly.",
      "auth_store_unavailable keeps the key and says to try again")
  }
  let rotating = MockTransport(replies: ["GET /api/accounts/dashboard": [
    MockReply(401, Data("{\"code\":\"invalid_token\"}".utf8), delayNanoseconds: 80_000_000), MockReply(200, dashboardJSON)]])
  let racing = AccountsClient(connection: connection, transport: rotating)
  async let read = racing.dashboard()
  try await Task.sleep(nanoseconds: 20_000_000)
  let next = "aacd_" + String(repeating: "N", count: 43)
  await racing.adopt(token: next)
  _ = try await read
  let raced = await rotating.recorded()
  try expect(raced.count == 2 && raced[0].headers["authorization"] == "Bearer \(device.token)"
    && raced[1].headers["authorization"] == "Bearer \(next)",
    "A request that crossed a rotation goes once more with the new key instead of signing out")
}

private func checkLocalNetwork() throws {
  let local = ["10.0.0.1", "10.255.255.254", "172.16.0.1", "172.31.255.254", "192.168.0.1", "192.168.10.179", "127.0.0.1",
    "::1", "fc00::1", "fd12:3456::9", "::ffff:192.168.10.20", "::ffff:c0a8:0a14", "[fd00::5]", "fe80::1%en0x"]
  let outside = ["8.8.8.8", "172.15.255.255", "172.32.0.1", "192.169.0.1", "11.0.0.1", "100.64.1.2", "169.254.3.4",
    "203.0.113.5", "2001:db8::1", "fe80::1", "::", "0.0.0.0", "::ffff:8.8.8.8", "fbff::1", "fe00::1"]
  for address in local where address != "fe80::1%en0x" {
    try expect(LocalNetwork.isLocal(address: address), "\(address) is on the local network")
  }
  for address in outside {
    try expect(!LocalNetwork.isLocal(address: address), "\(address) is not on the local network")
  }
  try expect(LocalNetwork.verdict(host: "192.168.10.179", resolver: { _ in ["8.8.8.8"] }) == .local,
    "A literal address is judged as written, never by a lookup")
  try expect(LocalNetwork.verdict(host: "dashboard.local", resolver: { _ in ["192.168.10.179", "fd00::5"] }) == .local,
    "A name that resolves only to local addresses is local")
  try expect(LocalNetwork.verdict(host: "home.example.net", resolver: { _ in ["192.168.10.179", "203.0.113.9"] }) == .outside("203.0.113.9"),
    "A name with any outside address is refused")
  try expect(LocalNetwork.verdict(host: "nowhere.invalid", resolver: { _ in [] }) == .unresolved,
    "A name that does not resolve is left to the reachability check")
  for (raw, expected) in [("192.168.10.179:3000", "http://192.168.10.179:3000"), (" http://dash.local:3000/ ", "http://dash.local:3000"),
    ("https://10.0.0.5", "https://10.0.0.5"), ("[fd00::5]:3000", "http://[fd00::5]:3000")] {
    try expect(DashboardProbe.normalize(raw)?.absoluteString == expected, "\(raw) must normalize to \(expected)")
  }
  for raw in ["", "ftp://host", "http://user:pw@host", "http://host/path", "http://host?x=1", "http://host#f", "http://", "javascript:alert(1)"] {
    try expect(DashboardProbe.normalize(raw) == nil, "\(raw) is not a dashboard address")
  }
  for host in ["192.168.10.10", "10.6.0.9", "[fd00::5]", "fe80::1%en0", "localhost", "dashboard", "dash.local", "Dash.Local."] {
    try expect(LocalNetwork.plainHTTPReaches(host: host), "\(host) is reachable over plain HTTP from the packaged app")
  }
  for host in ["box.home.arpa", "dash.lan", "192.168.10.179.nip.io", "vpn.example.net", "dash.local.example.net"] {
    try expect(!LocalNetwork.plainHTTPReaches(host: host), "\(host) is refused over plain HTTP by the Mac")
  }
  try expect(ConnectionCheckError.reason(URLError(.appTransportSecurityRequiresSecureConnection), cancelled: false) == .insecureAddress
    && ConnectionCheckError.insecureAddress.errorDescription == SignInCopy.useNumericAddress,
    "The Mac's own HTTP refusal is its own message, never 'could not reach'")
}

@MainActor private func checkAddressStates() async throws {
  let directory = try pairingDirectory("address")
  defer { try? FileManager.default.removeItem(at: directory) }
  let fake = FakeDashboard()
  let session = ConnectionSession(fileURL: directory.appendingPathComponent("accounts-connection.json"),
    makeTransport: { FakeDashboardTransport(fake) })
  session.resolver = { host in
    host == "home.example.net" ? ["203.0.113.9"] : ["dash.local", "box.home.arpa"].contains(host) ? ["192.168.10.179"] : []
  }
  let before = fake.requests.count
  for outside in ["home.example.net:3000", "203.0.113.5:3000", "100.64.1.2:3000", "169.254.3.4:3000", "[2001:db8::1]:3000"] {
    let result = await session.checkAddress(outside)
    guard case .notLocal(_, let seen) = result, seen == nil else { throw CheckFailure(description: "\(outside) must be refused by the tray itself (state 4)") }
  }
  try expect(fake.requests.count == before, "Nothing at all is sent to an outside address")
  let answer1 = await session.checkAddress("dash.local:3000")
  try expect(answer1 == .ready(URL(string: "http://dash.local:3000")!),
    "A local name with the switch on goes to the password step")
  fake.with { $0.trustLocalNetwork = false; $0.peerTrusted = false }
  let answer2 = await session.checkAddress("192.168.10.10:3000")
  try expect(answer2 == .pairingOff(URL(string: "http://192.168.10.10:3000")!),
    "Trust this local network off gives state 5, not 'not local'")
  fake.with { $0.trustLocalNetwork = true; $0.peerTrusted = false; $0.peer = "100.70.1.4" }
  let answer3 = await session.checkAddress("192.168.10.10:3000")
  try expect(answer3 == .notLocal(URL(string: "http://192.168.10.10:3000")!, seenAs: "100.70.1.4"),
    "The dashboard refusing this connection gives state 4 with the address it saw")
  fake.with { $0.peerTrusted = true; $0.accessMode = "setup" }
  let answer4 = await session.checkAddress("192.168.10.10:3000")
  try expect(answer4 == .setup(URL(string: "http://192.168.10.10:3000")!, codeRequired: true),
    "A dashboard with no sign-in yet gives state 2 with the setup code")
  fake.with { $0.accessMode = "open" }
  let answer5 = await session.checkAddress("192.168.10.10:3000")
  try expect(answer5 == .signInOff(URL(string: "http://192.168.10.10:3000")!),
    "A dashboard with sign-in off has nothing to pair with")
  fake.with { $0.accessMode = "login" }
  let answer6 = await session.checkAddress("refused.local:3000")
  try expect(answer6 == .unreachable(URL(string: "http://refused.local:3000")!),
    "No answer gives state 8 unreachable")
  let answer7 = await session.checkAddress("elsewhere.local:8080")
  try expect(answer7 == .notDashboard(URL(string: "http://elsewhere.local:8080")!),
    "An answer that is not the dashboard gives state 8 wrong address")
  let sentBeforeName = fake.requests.count
  let named = await session.checkAddress("box.home.arpa:3000")
  try expect(named == .insecureName(URL(string: "http://box.home.arpa:3000")!) && fake.requests.count == sentBeforeName,
    "A dotted name other than .local is refused before anything is sent: use the numeric address")
  let single = await session.checkAddress("dashboard:3000")
  try expect(single == .ready(URL(string: "http://dashboard:3000")!), "A one-word name goes to the password step")
  let blocked = await session.checkAddress("ats.local:3000")
  try expect(blocked == .insecureName(URL(string: "http://ats.local:3000")!),
    "The Mac's own refusal (App Transport Security) gets the numeric-address message, not 'unreachable'")
  let answer8 = await session.checkAddress("http://x/y")
  try expect(answer8 == .invalid, "An address with a path is refused before anything is sent")
  session.addressTimeout = 0.3
  let started = Date()
  let slow = await session.checkAddress("slow.local:3000")
  try expect(slow == .unreachable(URL(string: "http://slow.local:3000")!) && Date().timeIntervalSince(started) < 3,
    "A dashboard that never answers ends at the time limit")
  let older = DashboardProbe(baseURL: URL(string: "http://192.168.10.10:3000")!)
  let olderCheck = try JSONDecoder().decode(AuthCheck.self, from: Data("{\"accessMode\":\"login\",\"authenticated\":false}".utf8))
  try expect(older.classify(olderCheck, setup: nil) == .ready(URL(string: "http://192.168.10.10:3000")!),
    "An older dashboard without the trust fields goes to the password step")
  try expect(!FileManager.default.fileExists(atPath: session.fileURL.path) && session.client == nil,
    "The address step saves nothing")
}

@MainActor private func checkPairingFlow() async throws {
  let directory = try pairingDirectory("pair")
  defer { try? FileManager.default.removeItem(at: directory) }
  let fake = FakeDashboard()
  let file = directory.appendingPathComponent("bar/accounts-connection.json")
  let session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  session.deviceName = "Fixture Mac"
  session.appVersion = "2.0.0"
  let url = URL(string: "http://192.168.10.10:3000")!

  guard case .wrongPassword(let tries) = await session.pair(url: url, username: "owner", password: "wrong-one") else {
    throw CheckFailure(description: "A wrong password must be state 6")
  }
  try expect(tries == 4 && !FileManager.default.fileExists(atPath: file.path), "Tries left come from the dashboard; nothing is saved")

  fake.with { $0.trustLocalNetwork = false; $0.peerTrusted = false }
  guard case .refused(.pairingOff) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "A 403 with the switch off must lead to state 5")
  }
  fake.with { $0.trustLocalNetwork = true; $0.peerTrusted = false }
  guard case .refused(.notLocal(_, "192.168.10.23")) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "A 403 with the switch on must lead to state 4 with the peer")
  }
  fake.with { $0.peerTrusted = true }

  fake.with { $0.meFails = true }
  guard case .failed(let notConfirmed, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "A key that is never confirmed must not be saved")
  }
  fake.with { $0.meFails = false }
  try expect(notConfirmed == SignInCopy.notConfirmed && !FileManager.default.fileExists(atPath: file.path) && session.client == nil,
    "Nothing is saved until devices/me answers 200")

  let mark = fake.requests.count
  guard case .paired(let connection, let me) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "A right password must pair")
  }
  let log = Array(fake.requests.dropFirst(mark)), auths = Array(fake.auths.dropFirst(mark))
  try expect(log == ["POST 192.168.10.10/api/auth/devices/pair 201", "GET 192.168.10.10/api/auth/devices/me 200"]
    && auths[0].isEmpty && auths[1] == "Bearer \(connection.deviceToken ?? "")",
    "Pairing sends the password once without a key, then proves the key with devices/me")
  let saved = try BarConnection.load(from: file)
  let text = try String(contentsOf: file, encoding: .utf8)
  try expect(saved.isPaired && saved.deviceToken == connection.deviceToken && me.id == connection.deviceId
    && !text.contains("fixture-pass-1") && !jsonKeys(file).contains("password") && permissions(file) == 0o600,
    "The saved key is version 2 at 0600, and the password is nowhere in it")
  let liveUsesKey = await session.client?.usesDeviceKey == true
  try expect(liveUsesKey && session.device?.id == connection.deviceId, "The live client now uses the key")

  func active() -> [String] { fake.deviceList.filter { $0.revoked == nil }.map(\.token) }
  func state(_ token: String?) -> String? { fake.deviceList.first { $0.token == token }?.revoked }
  try expect(fake.deviceList.filter { $0.installId == connection.installId }.count == 2 && active() == [connection.deviceToken ?? ""],
    "The unconfirmed attempt and the saved one share one install id, and the unconfirmed key was revoked")

  let oldToken = connection.deviceToken
  guard case .paired(let again, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Re-pair must pair")
  }
  await session.finishRetiring()
  try expect(again.installId != connection.installId && again.deviceToken != oldToken && state(oldToken) == "self"
    && !session.isRetiringKey && active() == [again.deviceToken ?? ""],
    "Re-pair uses a new install id, saves the new key, then revokes the old key with itself")

  let before = try Data(contentsOf: file)
  _ = await session.pair(url: URL(string: "http://refused.invalid:3000")!, username: "owner", password: "fixture-pass-1")
  _ = await session.pair(url: url, username: "owner", password: "wrong-again")
  try expect((try? Data(contentsOf: file)) == before && session.connection?.deviceToken == again.deviceToken,
    "A failed re-pair or change keeps the saved key and the live client")

  fake.with { $0.meFails = true }
  guard case .failed(let unconfirmed, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "An unconfirmed Re-pair must fail")
  }
  fake.with { $0.meFails = false }
  let unconfirmedKey = fake.deviceList.last
  let stillReads = try await session.client?.deviceSelf()
  try expect(unconfirmed == SignInCopy.notConfirmed && (try? Data(contentsOf: file)) == before
    && session.connection?.deviceToken == again.deviceToken && unconfirmedKey?.token != again.deviceToken
    && unconfirmedKey?.revoked == "self" && active() == [again.deviceToken ?? ""] && stillReads?.id == again.deviceId,
    "A Re-pair with no devices/me answer keeps the working key valid and revokes the unconfirmed one")

  fake.with { $0.meFails = true; $0.deleteFails = true }
  _ = await session.pair(url: url, username: "owner", password: "fixture-pass-1")
  fake.with { $0.meFails = false; $0.deleteFails = false }
  let stray = fake.deviceList.last
  try expect(stray?.revoked == nil && stray?.installId == unconfirmedKey?.installId && session.connection?.deviceToken == again.deviceToken,
    "A key that could not be revoked stays active for now, under the same install id")
  guard case .paired(let fourth, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Re-pair must pair after a stray key")
  }
  await session.finishRetiring()
  try expect(fourth.installId == stray?.installId && state(stray?.token) == "replaced" && state(again.deviceToken) == "self"
    && active() == [fourth.deviceToken ?? ""],
    "One install id per sign-in session: the retry replaces the stray key and only the saved key stays active")

  let folder = file.deletingLastPathComponent()
  let beforeSave = try Data(contentsOf: file)
  try FileManager.default.setAttributes([.immutable: true], ofItemAtPath: folder.path)
  let unsavedOutcome = await session.pair(url: url, username: "owner", password: "fixture-pass-1")
  try FileManager.default.setAttributes([.immutable: false], ofItemAtPath: folder.path)
  guard case .failed(let unsavedText, _) = unsavedOutcome else { throw CheckFailure(description: "An unsaved Re-pair must fail") }
  let unsaved = fake.deviceList.last
  try expect(unsavedText == SignInCopy.saveFailed && (try? Data(contentsOf: file)) == beforeSave
    && session.connection?.deviceToken == fourth.deviceToken && unsaved?.token != fourth.deviceToken
    && unsaved?.revoked == "self" && active() == [fourth.deviceToken ?? ""],
    "A Re-pair that cannot save keeps the file and the working key, and revokes the new key")

  fake.with { $0.pairDelay = 0.4 }
  let issuedBefore = fake.deviceList.count
  let running = Task { @MainActor in await session.pair(url: url, username: "owner", password: "fixture-pass-1") }
  var spins = 0
  while fake.deviceList.count == issuedBefore && spins < 400 { try await Task.sleep(nanoseconds: 5_000_000); spins += 1 }
  let inFlight = session.isPairing
  session.cancelCheck()
  let cancelled = await running.value
  fake.with { $0.pairDelay = 0 }
  let dropped = fake.deviceList.last
  guard case .cancelled = cancelled else { throw CheckFailure(description: "Cancel during the pair call must cancel it") }
  try expect(inFlight && (try? Data(contentsOf: file)) == beforeSave && session.connection?.deviceToken == fourth.deviceToken
    && dropped?.token != fourth.deviceToken && dropped?.revoked == "self" && active() == [fourth.deviceToken ?? ""],
    "Cancel during the pair call saves nothing, revokes the issued key and keeps the working key")
  guard case .paired(let fifth, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Re-pair must pair after a cancel")
  }
  await session.finishRetiring()
  try expect(fifth.installId != dropped?.installId && active() == [fifth.deviceToken ?? ""],
    "After a cancel the next attempt uses a new install id")

  fake.with { $0.failures = 5 }
  guard case .rateLimited(let until) = await session.pair(url: url, username: "owner", password: "x") else {
    throw CheckFailure(description: "429 must be state 7")
  }
  try expect(until.timeIntervalSinceNow > 590 && until.timeIntervalSinceNow <= 601, "The countdown follows retryAfterSeconds")
  fake.with { $0.failures = 0 }

  let olderFile = directory.appendingPathComponent("older/accounts-connection.json")
  let older = ConnectionSession(fileURL: olderFile, makeTransport: { FakeDashboardTransport(fake) })
  fake.with { $0.supportsPairing = false }
  guard case .unsupported = await older.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "A dashboard without pairing must fall back to the password login")
  }
  fake.with { $0.supportsPairing = true }
  try expect((try? BarConnection.load(from: olderFile))?.hasPassword == true, "The fallback saves a verified version 1 login")
}

@MainActor private func checkSetupFlow() async throws {
  let directory = try pairingDirectory("setup")
  defer { try? FileManager.default.removeItem(at: directory) }
  let fake = FakeDashboard()
  fake.with { $0.accessMode = "setup"; $0.username = ""; $0.password = "" }
  let file = directory.appendingPathComponent("accounts-connection.json")
  let session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  let url = URL(string: "http://192.168.10.10:3000")!
  guard case .setupCode(let tries) = await session.setupAndPair(url: url, username: "owner", password: "summit-ledger-42",
    setupCode: "WRON-GCOD") else { throw CheckFailure(description: "A wrong setup code must be refused") }
  try expect(tries == 4, "A wrong setup code says the tries left")
  guard case .failed(let weak, let field) = await session.setupAndPair(url: url, username: "owner", password: "short",
    setupCode: "K7QF-2MXD") else { throw CheckFailure(description: "A weak password must be refused") }
  try expect(weak == SignInCopy.passwordShort && field == "pass", "weak_password names the password field")
  guard case .paired(let connection, _) = await session.setupAndPair(url: url, username: "owner", password: "summit-ledger-42",
    setupCode: "k7qf-2mxd") else { throw CheckFailure(description: "A right setup code must create the sign-in and pair") }
  try expect(connection.isPaired && (try? BarConnection.load(from: file))?.isPaired == true, "Setup then pairs and saves the key")
  guard case .alreadyConfigured = await session.setupAndPair(url: url, username: "owner", password: "summit-ledger-42",
    setupCode: "K7QF-2MXD") else { throw CheckFailure(description: "A configured dashboard refuses setup") }
  try expect(PasswordStrength.setupProblem(username: "1x", password: "summit-ledger-42", confirm: "summit-ledger-42", code: "K7QF-2MXD", codeRequired: true)?.field == "user"
    && PasswordStrength.setupProblem(username: "owner", password: "short", confirm: "short", code: "K7QF-2MXD", codeRequired: true)?.field == "pass"
    && PasswordStrength.setupProblem(username: "owner", password: String(repeating: "é", count: 40), confirm: String(repeating: "é", count: 40), code: "K7QF-2MXD", codeRequired: true)?.message == SignInCopy.passwordLong
    && PasswordStrength.setupProblem(username: "owner", password: "summit-ledger-42", confirm: "summit-ledger-43", code: "K7QF-2MXD", codeRequired: true)?.field == "confirm"
    && PasswordStrength.setupProblem(username: "owner", password: "summit-ledger-42", confirm: "summit-ledger-42", code: "", codeRequired: true)?.field == "code"
    && PasswordStrength.setupProblem(username: "owner", password: "summit-ledger-42", confirm: "summit-ledger-42", code: "K7QF", codeRequired: true)?.field == "code"
    && PasswordStrength.setupProblem(username: "owner", password: "summit-ledger-42", confirm: "summit-ledger-42", code: "", codeRequired: false) == nil,
    "The setup form checks username, length, bytes, confirmation and the code before sending")
  try expect(PasswordStrength.evaluate("").level == 0 && PasswordStrength.evaluate("abc").word == "Too short"
    && PasswordStrength.evaluate("password123").word == "Weak" && PasswordStrength.evaluate("summit-ledger-42").level >= 3
    && PasswordStrength.evaluate("a-long-and-mixed-Passphrase-2026").word == "Strong",
    "The strength meter follows the concept's levels")
}

@MainActor private func checkMigrationFlow() async throws {
  let directory = try pairingDirectory("migrate")
  defer { try? FileManager.default.removeItem(at: directory) }
  let fake = FakeDashboard()
  let file = directory.appendingPathComponent("bar/accounts-connection.json")
  let url = URL(string: "http://192.168.10.10:3000")!
  func seedV1(_ password: String = "fixture-pass-1") throws -> Data {
    try? FileManager.default.removeItem(at: directory)
    try ConnectionStore.save(BarConnection(baseURL: url, username: "owner", password: password), to: file)
    return try Data(contentsOf: file)
  }

  let v1 = try seedV1()
  var session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  let outcome = await session.migrate()
  let text = try String(contentsOf: file, encoding: .utf8)
  try expect(outcome == .secured && !session.hasPendingRollback && (try? BarConnection.load(from: file))?.isPaired == true
    && !text.contains("fixture-pass-1") && session.connection?.password == nil,
    "A migration that pairs and checks the key deletes the password and the rollback copy")
  let leftovers = try FileManager.default.contentsOfDirectory(atPath: file.deletingLastPathComponent().path)
  try expect(leftovers == ["accounts-connection.json"], "Only the version 2 file remains")

  _ = try seedV1()
  session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  fake.with { $0.meFails = true }
  let pending = await session.migrate()
  let rollback = BarConnection.rollbackURL(for: file)
  try expect(pending == .pending && session.hasPendingRollback && (try? Data(contentsOf: rollback)) == v1
    && permissions(rollback) == 0o600 && (try? BarConnection.load(from: file))?.isPaired == true,
    "Without an answer the rollback copy (the version 1 bytes, 0600) and the new key both stay")
  fake.with { $0.meFails = false }
  try await session.maintain()
  try expect(!session.hasPendingRollback, "The next poll's 200 deletes the rollback copy")

  _ = try seedV1()
  session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  fake.with { $0.meFails = true }
  _ = await session.migrate()
  fake.with { $0.meFails = false }
  if let index = fake.deviceList.firstIndex(where: { $0.token == session.connection?.deviceToken }) { fake.revoke(index, "dashboard") }
  let restored = await session.confirmMigration()
  try expect(restored == .keptPassword && (try? Data(contentsOf: file)) == v1 && !session.hasPendingRollback
    && session.connection?.hasPassword == true,
    "A 401 device code on the first check restores version 1 exactly and keeps the password login")

  _ = try seedV1()
  session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  fake.with { $0.meFails = true }
  _ = await session.migrate()
  try FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-25 * 3600)], ofItemAtPath: rollback.path)
  _ = await session.confirmMigration()
  fake.with { $0.meFails = false }
  try expect(!session.hasPendingRollback && (try? BarConnection.load(from: file))?.isPaired == true,
    "A rollback copy older than 24 hours is deleted")

  _ = try seedV1()
  session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  fake.with { $0.supportsPairing = false }
  let kept = await session.migrate()
  let attempts = fake.requests.filter { $0.contains("/devices/pair") }.count
  _ = await session.migrate()
  try expect(kept == .keptPassword && (try? Data(contentsOf: file)) == v1 && !session.migrationDue
    && fake.requests.filter { $0.contains("/devices/pair") }.count == attempts,
    "Without pairing the version 1 login stays, and pairing is not retried within the hour")
  fake.with { $0.supportsPairing = true }

  _ = try seedV1()
  session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  var clock = Date()
  session.now = { clock }
  fake.with { $0.trustLocalNetwork = false; $0.peerTrusted = false }
  let refused = await session.migrate()
  let blockedNow = !session.migrationDue
  fake.with { $0.trustLocalNetwork = true; $0.peerTrusted = true }
  clock = clock.addingTimeInterval(30 * 60)
  let stillBlocked = await session.migrate()
  clock = clock.addingTimeInterval(31 * 60)
  let dueLater = session.migrationDue
  let later = await session.migrate()
  try expect(refused == .keptPassword && blockedNow && stillBlocked == .keptPassword && dueLater && later == .secured
    && (try? BarConnection.load(from: file))?.isPaired == true && !session.hasPendingRollback,
    "A migration refused with trust off is retried after an hour and pairs once trust is on, without a restart")

  _ = try seedV1("stale-password")
  session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  try session.load()
  guard case .needsPassword = await session.migrate() else { throw CheckFailure(description: "A stale stored password needs the pairing screen") }
  try expect(!session.hasPendingRollback && (try? BarConnection.load(from: file))?.hasPassword == true, "A refused migration changes nothing")
  fake.with { $0.failures = 0 }
}

@MainActor private func checkSignOutAndDisconnect() async throws {
  let directory = try pairingDirectory("signout")
  defer { try? FileManager.default.removeItem(at: directory) }
  let fake = FakeDashboard()
  let file = directory.appendingPathComponent("accounts-connection.json")
  let url = URL(string: "http://192.168.10.10:3000")!
  let session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  guard case .paired(let connection, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Pairing must work for the sign-out checks")
  }
  session.signOut(SignedOutNote(reason: "device_revoked", at: "2026-10-02T16:00:00Z", revokedReason: "dashboard", revokedBy: "owner"))
  let out = try BarConnection.load(from: file)
  try expect(out.isSignedOut && out.username == "owner" && out.baseURL == url && out.installId == connection.installId
    && out.signedOut?.revokedBy == "owner" && session.client == nil,
    "A sign-out deletes the key, keeps the address, username and install id, and stops the client")
  try session.load()
  try expect(session.client == nil && session.connection?.isSignedOut == true, "After a restart the signed-out file feeds only the sign-in screen")

  guard case .paired = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Pair again must work after a sign-out")
  }
  let mark = fake.requests.count
  let told = await session.disconnect()
  let gone = try BarConnection.load(from: file)
  try expect(told && Array(fake.requests.dropFirst(mark)) == ["DELETE 192.168.10.10/api/auth/devices/me 204"]
    && gone.isSignedOut && gone.signedOut?.reason == "disconnected" && gone.baseURL == url && session.client == nil
    && fake.deviceList.last?.revoked == "self",
    "Disconnect revokes this key on the dashboard, then forgets it and keeps the address")

  guard case .paired = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Pairing must work again")
  }
  let offline = ConnectionSession(fileURL: file, makeTransport: { MockTransportThrowing() })
  try offline.load()
  let notTold = await offline.disconnect()
  try expect(!notTold && (try? BarConnection.load(from: file))?.isSignedOut == true, "An unreachable dashboard still loses the key here")
}

private actor MockTransportThrowing: BarHTTPTransport {
  func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) { throw URLError(.cannotConnectToHost) }
}

@MainActor private func checkRotation() async throws {
  let directory = try pairingDirectory("rotate")
  defer { try? FileManager.default.removeItem(at: directory) }
  let fake = FakeDashboard()
  let file = directory.appendingPathComponent("accounts-connection.json")
  let url = URL(string: "http://192.168.10.10:3000")!
  let session = ConnectionSession(fileURL: file, makeTransport: { FakeDashboardTransport(fake) })
  guard case .paired(let first, _) = await session.pair(url: url, username: "owner", password: "fixture-pass-1") else {
    throw CheckFailure(description: "Pairing must work for the rotation checks")
  }
  var clock = Date()
  session.now = { clock }
  let mark = fake.requests.count
  try await session.maintain()
  try expect(fake.requests.count == mark, "Within six hours of the last devices/me, maintenance sends nothing")
  fake.with { $0.rotateAfter = "2020-01-01T00:00:00Z" }
  clock = clock.addingTimeInterval(7 * 3600)
  try await session.maintain()
  let saved = try BarConnection.load(from: file)
  try expect(saved.deviceToken != first.deviceToken && saved.deviceId == first.deviceId && saved.installId == first.installId
    && session.connection?.deviceToken == saved.deviceToken,
    "Rotation saves the new key over the old one in the same pairing")
  _ = try await session.client?.dashboard()
  try expect(fake.auths.last == "Bearer \(saved.deviceToken ?? "")", "The next request uses the saved new key")
  fake.with { $0.rotateAfter = "2020-01-01T00:00:00Z"; $0.refuseRotate = true }
  clock = clock.addingTimeInterval(7 * 3600)
  try await session.maintain()
  let refusedAt = fake.requests.filter { $0.contains("/rotate") }.count
  clock = clock.addingTimeInterval(10 * 60)
  try await session.maintain()
  try expect(fake.requests.filter { $0.contains("/rotate") }.count == refusedAt
    && (try? BarConnection.load(from: file))?.deviceToken == saved.deviceToken,
    "A refused rotation keeps the current key and waits an hour before trying again")
  fake.with { $0.refuseRotate = false }
  if let index = fake.deviceList.firstIndex(where: { $0.token == saved.deviceToken }) { fake.revoke(index, "dashboard") }
  clock = clock.addingTimeInterval(7 * 3600)
  do {
    try await session.maintain()
    throw CheckFailure(description: "A revoked key must surface from maintenance")
  } catch BarClientError.signedOut(let note) {
    try expect(note.reason == "device_revoked", "Maintenance reports the dashboard's sign-out")
  }
}

private func checkResetPassedField() throws {
  func window(_ extra: [String: Any]) throws -> AccountQuotaWindow {
    var object: [String: Any] = ["key": "five_hour", "label": "Five-hour", "usedPercent": 87.5, "remainingPercent": 12.5,
      "resetAt": "2026-10-02T11:00:00.000Z", "windowMinutes": 300, "used": NSNull(), "limit": NSNull(), "unit": NSNull()]
    for (key, value) in extra { object[key] = value }
    return try JSONDecoder().decode(AccountQuotaWindow.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let before = AccountFormatting.date("2026-10-02T10:00:00.000Z")!
  let marked = try window(["resetPassed": true])
  try expect(TrayReset.pending(marked, accountSampledAt: "2026-10-02T10:30:00.000Z", now: before) != nil,
    "resetPassed from the dashboard shows new reading pending even when this Mac's clock is behind")
  let plain = try window([:])
  try expect(TrayReset.pending(plain, accountSampledAt: "2026-10-02T10:30:00.000Z", now: before) == nil,
    "Without the mark, a reset still ahead stands")
  let after = AccountFormatting.date("2026-10-02T12:00:00.000Z")!
  try expect(TrayReset.pending(plain, accountSampledAt: "2026-10-02T10:30:00.000Z", now: after) != nil,
    "The tray's own rule still applies without the mark")
  let amount = try window(["resetPassed": true, "kind": "balance"])
  try expect(TrayReset.pending(amount, accountSampledAt: nil, now: after) == nil, "Amounts are left alone")
  try expect(marked.meterUsedPercent == 87.5, "The old reading stays as history; nothing is zeroed")
}

private func checkPlanClassGate() throws {
  func account(plan: String, planClass: Any?, provider: String = "claude", fable: Bool = true) throws -> DashboardAccount {
    let core: [[String: Any]] = [
      ["key": "five_hour", "label": "Five-hour", "usedPercent": 10, "remainingPercent": 90,
       "resetAt": "2026-11-04T09:43:00Z", "windowMinutes": 300, "used": 10, "limit": 100, "unit": "requests"],
      ["key": "seven_day", "label": "Weekly", "usedPercent": 20, "remainingPercent": 80,
       "resetAt": "2026-11-09T09:43:00Z", "windowMinutes": 10080, "used": 20, "limit": 100, "unit": "requests"],
    ]
    let fableWindow: [String: Any] = ["key": "seven_day_fable", "label": "Fable", "usedPercent": 5, "remainingPercent": 95,
      "resetAt": "2026-11-09T09:43:00Z", "windowMinutes": 10080, "used": 5, "limit": 100, "unit": "requests"]
    var object: [String: Any] = [
      "id": "claude-gate", "provider": provider, "providerLabel": "Claude", "label": "Gate",
      "email": NSNull(), "plan": plan, "platform": "mac", "source": "Fixture", "status": "ok",
      "message": NSNull(), "fetchedAt": NSNull(), "sampledAt": NSNull(), "isActive": false,
      "capabilities": ["codexProfile": NSNull(), "claudeProfileId": NSNull(), "claudePlatforms": []],
      "windows": fable ? core + [fableWindow] : core,
    ]
    object["planClass"] = planClass ?? NSNull()
    return try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let ultraMax = try account(plan: "Ultra", planClass: "max")
  try expect(ultraMax.isMaxPlan, "A Max-class Ultra gates on the class, not the name")
  try expect(ultraMax.compactWindows.last?.key == "seven_day_fable",
    "The compact Max row gives the reported Fable window its own slot")
  let maxNamedPro = try account(plan: "Max 20x", planClass: "pro")
  try expect(!maxNamedPro.isMaxPlan, "A Pro class is decisive even when the name says Max")
  guard case .notOnPlan = try account(plan: "Max 20x", planClass: "pro", fable: false).fableCell,
        case .notOnPlan = try account(plan: "Claude Pro", planClass: nil, fable: false).fableCell,
        case .notApplicable = try account(plan: "Future plan", planClass: nil, fable: false).fableCell else {
    throw CheckFailure(description: "The Fable column labels confirmed Pro entitlements and keeps unknown plans blank")
  }
  guard case .window(let proWindow) = maxNamedPro.fableCell, proWindow.usedPercent == 5,
        case .window = try account(plan: "Claude Pro", planClass: nil).fableCell,
        case .window = try account(plan: "Future plan", planClass: nil).fableCell else {
    throw CheckFailure(description: "A reported Fable window wins over the plan gate on any Claude plan")
  }
  let maxNamedNoClass = try account(plan: "claude-max-20x", planClass: nil)
  try expect(maxNamedNoClass.isMaxPlan, "Without a class the display name still gates")
  let malformed = try account(plan: "Ultra", planClass: 42)
  try expect(malformed.planClass == nil && !malformed.isMaxPlan,
    "A malformed class decodes as absent; a name without a Max token is not Max")
  let nonClaudeClass = try account(plan: "Pro", planClass: "max", provider: "codex")
  try expect(!nonClaudeClass.isMaxPlan,
    "A plan class on another provider's row never counts as Max")
  let nonClaudeName = try account(plan: "Max 20x", planClass: nil, provider: "codex")
  try expect(!nonClaudeName.isMaxPlan,
    "A Max display name on another provider's row never counts as Max either")
}

private func checkApiCreditsDetails() throws {
  let original = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  let prototype = (original["accounts"] as! [[String: Any]])[0]
  func decode(_ provider: String, _ windows: [[String: Any]]) throws -> DashboardAccount {
    var obj = prototype
    obj["id"] = "\(provider):credits"
    obj["provider"] = provider
    obj["windows"] = windows
    return try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: obj))
  }
  let expiringWin: [String: Any] = [
    "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD",
    "used": 12.5, "limit": 200.0, "remaining": 187.5,
    "resetAt": "2027-01-01T00:00:00Z", "expiresAt": "2027-01-01T00:00:00Z",
    "usedPercent": NSNull(), "remainingPercent": NSNull(), "windowMinutes": NSNull(),
  ]
  let rollingWin: [String: Any] = [
    "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD",
    "used": 0.0, "limit": 100.0, "remaining": 100.0,
    "resetAt": "2027-01-01T00:00:00Z",
    "usedPercent": NSNull(), "remainingPercent": NSNull(), "windowMinutes": NSNull(),
  ]
  for provider in ["claude", "codex", "antigravity", "muse"] {
    let meterKey = provider == "antigravity" ? "cli-gemini-5h" : provider == "muse" ? "weekly" : "seven_day"
    var wins: [[String: Any]] = [
      ["key": meterKey, "label": "Quota", "kind": "rate_limit", "usedPercent": 15.0,
       "remainingPercent": 85.0, "resetAt": NSNull(), "windowMinutes": NSNull(),
       "used": NSNull(), "limit": NSNull(), "unit": NSNull()],
      provider == "antigravity" ? rollingWin : expiringWin,
    ]
    if provider == "antigravity" {
      wins.append(["key": "google-ai-credits", "label": "Google AI credits", "kind": "balance",
                   "remaining": 250.0, "unit": "credits", "usedPercent": NSNull(),
                   "remainingPercent": NSNull(), "resetAt": NSNull(), "windowMinutes": NSNull(),
                   "used": NSNull(), "limit": NSNull()])
    }
    let account = try decode(provider, wins)
    try expect(account.visibleWindows.contains { $0.key == "api_credits" },
      "\(provider): api_credits must stay visible in details")
    try expect(!account.compactWindows.contains { $0.key == "api_credits" },
      "\(provider): api_credits must never appear in compact rows")
    try expect(!account.glanceWindows.contains { $0.key == "api_credits" },
      "\(provider): api_credits must never appear in glance meters")
    if provider == "antigravity" {
      try expect(!account.visibleWindows.contains { $0.key == "google-ai-credits" },
        "antigravity: google-ai-credits must remain hidden")
    }
    guard let cred = account.visibleWindows.first(where: { $0.key == "api_credits" }) else {
      try expect(false, "\(provider) api_credits missing")
      return
    }
    try expect(!cred.isMeter, "\(provider): api_credits must render as an amount row in details")

    let onlyCredits = try decode(provider, [expiringWin])
    try expect(!onlyCredits.compactWindows.contains { $0.key == "api_credits" },
      "\(provider): api_credits must not leak into compactWindows when meters are empty")
  }

  guard let now = AccountFormatting.date("2026-12-09T18:00:00Z") else {
    try expect(false, "fixed test clock")
    return
  }
  let claude = try decode("claude", [expiringWin])
  let agy = try decode("antigravity", [rollingWin])
  guard let cWin = claude.visibleWindows.first(where: { $0.key == "api_credits" }),
        let aWin = agy.visibleWindows.first(where: { $0.key == "api_credits" }) else {
    try expect(false, "missing decoded api_credits windows")
    return
  }
  try expect(cWin.apiCreditsValue == "$187.50 of $200.00 left", "expiring value: \(cWin.apiCreditsValue)")
  let cSub = cWin.apiCreditsSub(now: now) ?? ""
  try expect(cSub.contains("$12.50 used") && cSub.contains("Resets ") && !cSub.contains("Expires "),
    "expiring sub must show used + reset without duplicate expiry: \(cSub)")
  try expect(aWin.apiCreditsValue == "$100.00 of $100.00 left", "rolling value: \(aWin.apiCreditsValue)")
  let aSub = aWin.apiCreditsSub(now: now) ?? "" 
  try expect(!aSub.contains("used") && aSub.contains("Resets ") && !aSub.contains("No expiration"),
    "rolling sub must omit 0 used and No expiration: \(aSub)")

  let estimatedWin: [String: Any] = [
    "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD",
    "used": 40.26, "limit": 200.0, "remaining": 159.74, "estimated": true,
    "resetAt": "2027-01-01T00:00:00Z",
    "usedPercent": NSNull(), "remainingPercent": NSNull(), "windowMinutes": NSNull(),
  ]
  let exhaustedWin: [String: Any] = [
    "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD",
    "used": NSNull(), "limit": 200.0, "remaining": 0.0, "estimated": false, "exhausted": true,
    "resetAt": "2027-01-01T00:00:00Z",
    "usedPercent": NSNull(), "remainingPercent": NSNull(), "windowMinutes": NSNull(),
  ]
  let unknownWin: [String: Any] = [
    "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD",
    "usedPercent": NSNull(), "remainingPercent": NSNull(), "resetAt": NSNull(), "windowMinutes": NSNull(),
  ]
  let estimatedAcc = try decode("claude", [estimatedWin])
  let exhaustedAcc = try decode("claude", [exhaustedWin])
  let unknownAcc = try decode("claude", [unknownWin])
  guard let eWin = estimatedAcc.visibleWindows.first(where: { $0.key == "api_credits" }),
        let xWin = exhaustedAcc.visibleWindows.first(where: { $0.key == "api_credits" }),
        let uWin = unknownAcc.visibleWindows.first(where: { $0.key == "api_credits" }) else {
    try expect(false, "missing api_credits states")
    return
  }
  let eSub = eWin.apiCreditsSub(now: now) ?? ""
  let xSub = xWin.apiCreditsSub(now: now) ?? ""
  let uSub = uWin.apiCreditsSub(now: now) ?? ""
  try expect(eWin.apiCreditsValue == "$159.74 of $200.00 left" && eSub.contains("Estimate"),
    "estimated credits: \(eWin.apiCreditsValue) || \(eSub)")
  try expect(xWin.apiCreditsValue == "Exhausted" && !xSub.contains("$0") && !xSub.contains("Estimate"),
    "exhausted credits: \(xWin.apiCreditsValue) || \(xSub)")
  try expect(uWin.apiCreditsValue == "Not reported",
    "unknown credits: \(uWin.apiCreditsValue) || \(uSub)")
  let legacyWin: [String: Any] = [
    "key": "api_credits", "label": "API credits", "kind": "balance", "unit": "USD",
    "used": NSNull(), "limit": 200.0, "remaining": 0.0, "resetAt": "2027-01-01T00:00:00Z",
    "usedPercent": NSNull(), "remainingPercent": NSNull(), "windowMinutes": NSNull(),
  ]
  let legacyAcc = try decode("claude", [legacyWin])
  let legacy = legacyAcc.visibleWindows.first(where: { $0.key == "api_credits" })
  try expect(legacy?.apiCreditsValue == "$0.00 of $200.00 left",
    "legacy tray form reads used up: \(legacy?.apiCreditsValue ?? "missing")")
  print("mac api credits estimated: \(eWin.apiCreditsValue) || \(eSub)")
  print("mac api credits exhausted: \(xWin.apiCreditsValue) || \(xSub)")
  print("mac api credits unknown: \(uWin.apiCreditsValue) || \(uSub)")
}

private func checkDynamicClaudeWindows() throws {
  func window(_ key: String, _ label: String, _ values: [String: Any] = [:]) throws -> AccountQuotaWindow {
    var object: [String: Any] = ["key": key, "label": label]
    for (name, value) in values { object[name] = value }
    return try JSONDecoder().decode(AccountQuotaWindow.self, from: JSONSerialization.data(withJSONObject: object))
  }
  func account(_ id: String, _ provider: String, plan: String?, windows: [[String: Any]],
               planClass: Any? = nil, status: String = "ok") throws -> DashboardAccount {
    let base: [String: Any] = [
      "id": id, "provider": provider, "providerLabel": provider, "label": id, "email": NSNull(),
      "plan": plan.map { $0 as Any } ?? NSNull(), "platform": "mac", "source": "Fixture", "status": status,
      "message": NSNull(), "fetchedAt": NSNull(), "sampledAt": "2026-10-01T10:00:00Z", "isActive": false,
      "windows": windows, "capabilities": ["codexProfile": NSNull(), "claudeProfileId": NSNull(), "claudePlatforms": []],
    ]
    var value = base
    value["planClass"] = planClass ?? NSNull()
    return try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: value))
  }
  func rawWindow(_ key: String, _ label: String, _ values: [String: Any] = [:]) -> [String: Any] {
    var result: [String: Any] = ["key": key, "label": label]
    for (k, v) in values { result[k] = v }
    return result
  }

  let exactFable = try window("seven_day_fable", "Weekly Fable usage", ["usedPercent": 10])
  let surfaceMonthly = try window("seven_day_fable_monthly", "Weekly Fable Monthly usage", ["usedPercent": 15])
  let surfaceIncluded = try window("seven_day_fable_included", "Weekly Fable Included usage", ["usedPercent": 7])
  let opusScoped = try window("seven_day_opus", "Weekly Opus usage", ["usedPercent": 20, "windowMinutes": 10080])
  let sonnetScoped = try window("seven_day_sonnet", "Weekly Sonnet usage", ["usedPercent": 30, "windowMinutes": 10080])
  try expect(exactFable.isFable == true, "Exact seven_day_fable is global Fable")
  try expect(surfaceMonthly.isFable == false && surfaceIncluded.isFable == false && opusScoped.isFable == false,
    "Surface seven_day_fable_* and other scoped keys are not global Fable (substring bug)")
  try expect(exactFable.weeklyScopedKey == "fable" && opusScoped.weeklyScopedKey == "opus"
    && surfaceMonthly.weeklyScopedKey == "fable_monthly",
    "Weekly-scoped keys report their slug")
  try expect(opusScoped.isWeeklyScoped && surfaceMonthly.isWeeklyScoped && !exactFable.isWeeklyScopedMeter
    && opusScoped.isWeeklyScopedMeter == true,
    "Scoped meter classification excludes exact Fable via isWeeklyScopedMeter")

  try expect(opusScoped.scopedModelLabel == "Opus", "Weekly Opus usage -> Opus")
  try expect(sonnetScoped.scopedModelLabel == "Sonnet", "Weekly Sonnet usage -> Sonnet")
  try expect(surfaceMonthly.scopedModelLabel == "Fable Monthly", "Surface label suffix preserved")
  let oauthScoped = try window("seven_day_oauth_apps", "Weekly OAuth Apps usage", ["windowMinutes": 10080])
  try expect(oauthScoped.scopedModelLabel == "OAuth Apps", "OAuth Apps label preserved")
  let fallbackScoped = try window("seven_day_cowork", "Some other label", ["windowMinutes": 10080])
  try expect(fallbackScoped.scopedModelLabel == "Cowork", "Non-matching label falls back to key slug")
  try expect(TrayColumns.shortLabel(provider: "claude", opusScoped) == "Opus"
    && TrayColumns.shortLabel(provider: "claude", exactFable) == "Fable"
    && TrayColumns.shortLabel(provider: "claude", surfaceMonthly) == "Fable Monthly",
    "Short captions: scoped shows model, exact Fable shows Fable, surface never shows bare Fable")
  try expect(TrayColumns.fullLabel(provider: "claude", opusScoped) == "Opus"
    && TrayColumns.fullLabel(provider: "claude", exactFable) == "Weekly Fable usage",
    "Details titles: scoped shows short model label")

  let onlyScoped = try account("claude-only-scoped", "claude", plan: "Max", windows: [
    rawWindow("seven_day_opus", "Weekly Opus usage", ["usedPercent": 44, "windowMinutes": 10080]),
  ])
  try expect(onlyScoped.weeklyWindow == nil, "Claude weekly must be nil when only a scoped meter is reported")
  try expect(onlyScoped.fiveHourWindow == nil, "Claude 5-hour must be nil when absent")
  let fiveAndScoped = try account("claude-five-scoped", "claude", plan: "Max", windows: [
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day_opus", "Weekly Opus usage", ["usedPercent": 55, "windowMinutes": 10080]),
  ])
  try expect(fiveAndScoped.fiveHourWindow?.key == "five_hour" && fiveAndScoped.weeklyWindow == nil,
    "Missing seven_day must not be filled by a scoped weekly meter")
  let weeklyAndScoped = try account("claude-week-scoped", "claude", plan: "Max", windows: [
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("seven_day_sonnet", "Weekly Sonnet usage", ["usedPercent": 61, "windowMinutes": 10080]),
  ])
  try expect(weeklyAndScoped.fiveHourWindow == nil && weeklyAndScoped.weeklyWindow?.key == "seven_day",
    "Missing five_hour must not be filled by a scoped meter")

  let maxWithExact = try account("claude-max-exact", "claude", plan: "Max", windows: [
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": 0]),
  ])
  guard case .window(let fw) = maxWithExact.fableCell, fw.key == "seven_day_fable" else {
    throw CheckFailure(description: "Max with exact Fable shows the Fable cell")
  }
  let maxSurfaceOnly = try account("claude-max-surface", "claude", plan: "Max", windows: [
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("seven_day_fable_monthly", "Weekly Fable Monthly usage", ["usedPercent": 9, "windowMinutes": 10080]),
  ])
  guard case .notReported = maxSurfaceOnly.fableCell else {
    throw CheckFailure(description: "Max with only a surface window must read Not reported yet")
  }
  for status in ["ok", "cached", "error", "unavailable", "needs_sign_in"] {
    let row = try account("claude-max-missing", "claude", plan: "Max", windows: [], status: status)
    let healthy = status == "ok" || status == "cached"
    switch row.fableCell {
    case .notReported where healthy, .unavailable where !healthy: break
    default: throw CheckFailure(description: "A missing Fable window must reflect the read status: \(status)")
    }
  }
  let maxBothOrders = try account("claude-max-both", "claude", plan: "Max", windows: [
    rawWindow("seven_day_fable_monthly", "Weekly Fable Monthly usage", ["usedPercent": 9, "windowMinutes": 10080]),
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": 0]),
  ])
  guard case .window(let bw) = maxBothOrders.fableCell, bw.key == "seven_day_fable" else {
    throw CheckFailure(description: "Surface before exact still selects the exact Fable window")
  }
  let maxBothReversed = try account("claude-max-rev", "claude", plan: "Max", windows: [
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": 0]),
    rawWindow("seven_day_fable_monthly", "Weekly Fable Monthly usage", ["usedPercent": 9, "windowMinutes": 10080]),
  ])
  guard case .window(let rw) = maxBothReversed.fableCell, rw.key == "seven_day_fable" else {
    throw CheckFailure(description: "Exact first still selects exact Fable, not surface")
  }
  let proWithFable = try account("claude-pro-fable", "claude", plan: "Pro", windows: [
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": 7]),
  ])
  guard case .window(let pw) = proWithFable.fableCell, pw.meterUsedPercent == 7 else {
    throw CheckFailure(description: "A reported Fable window outranks the Pro placeholder")
  }
  let proFailedFable = try account("claude-pro-failed-fable", "claude", plan: "Pro", windows: [
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": NSNull(), "status": "error"]),
  ])
  guard case .window(let failed) = proFailedFable.fableCell, failed.meterUsedPercent == nil else {
    throw CheckFailure(description: "A failed Fable window on Pro is an unavailable meter, never Not on plan")
  }
  let proWithoutFable = try account("claude-pro-none", "claude", plan: "Pro", windows: [
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
  ])
  guard case .notOnPlan = proWithoutFable.fableCell else {
    throw CheckFailure(description: "Not on plan only for a Pro row with no Fable window")
  }
  try expect(TrayColumns.claudeShowsFable([proWithFable]) && TrayColumns.claudeShowsFable([proWithoutFable, proWithFable])
    && TrayColumns.claudeShowsFable([proWithoutFable, maxSurfaceOnly]) && !TrayColumns.claudeShowsFable([proWithoutFable]),
    "The Fable column shows for a Max row or any reported Fable window, with or without a Max row")

  let compactScrambled = try account("claude-compact", "claude", plan: "Max", windows: [
    rawWindow("seven_day_opus", "Weekly Opus usage", ["usedPercent": 56, "windowMinutes": 10080]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": 0]),
  ])
  try expect(compactScrambled.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_fable"],
    "Compact core-first with Fable last, scoped spill goes to details (Max 3)")
  let compactSurface = try account("claude-compact-surface", "claude", plan: "Max", windows: [
    rawWindow("seven_day_fable_monthly", "Weekly Fable Monthly usage", ["usedPercent": 9, "windowMinutes": 10080]),
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
  ])
  try expect(compactSurface.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_fable_monthly"]
    && !compactSurface.compactWindows.contains { $0.key == "seven_day_fable" },
    "Surface-only Max compact shows the surface meter as ordinary, never the Fable cell")
  try expect(compactSurface.fiveHourWindow?.key == "five_hour" && compactSurface.weeklyWindow?.key == "seven_day",
    "Core columns stay exact even when surface is present")
  let compactPro = try account("claude-pro-compact", "claude", plan: "Pro", windows: [
    rawWindow("seven_day_opus", "Weekly Opus usage", ["usedPercent": 56, "windowMinutes": 10080]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
    rawWindow("seven_day_fable", "Weekly Fable usage", ["usedPercent": 5]),
  ])
  try expect(compactPro.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_fable"],
    "Pro compact is core-first and keeps a reported Fable window last")
  let compactProNoFable = try account("claude-pro-compact-none", "claude", plan: "Pro", windows: [
    rawWindow("seven_day_opus", "Weekly Opus usage", ["usedPercent": 56, "windowMinutes": 10080]),
    rawWindow("seven_day", "Weekly usage", ["usedPercent": 34]),
    rawWindow("five_hour", "Five-hour usage", ["usedPercent": 12]),
  ])
  try expect(compactProNoFable.compactWindows.map(\.key) == ["five_hour", "seven_day", "seven_day_opus"],
    "Pro compact without a Fable window is core-first with the scoped meter")

  let withClears = try window("rate_limit_resets", "Rate-limit resets", ["used": 2, "limit": 5, "unit": "resets", "kind": "balance",
    "clears": ["five_hour", "seven_day"]])
  try expect(withClears.clears == ["five_hour", "seven_day"], "clears decodes as an array")
  try expect(withClears.clearsText == "refills session + weekly", "Refill text joins session + weekly")
  let overageGrant = try window("rgr","Grants",["kind":"balance","clears":["seven_day_overage_included"]])
  try expect(overageGrant.clearsText == "refills Fable included usage", "Overage target shows Fable included usage")
  let scopedGrant = try window("rgr2","Grants",["kind":"balance","clears":["seven_day_opus","seven_day_sonnet"]])
  try expect(scopedGrant.clearsText == "refills Opus weekly + Sonnet weekly", "Scoped targets show Model weekly")
  let coworkGrant = try window("rgr3","Grants",["kind":"balance","clears":["seven_day_cowork"]])
  try expect(coworkGrant.clearsText == "refills Cowork weekly", "Cowork target")
  let omeletteGrant = try window("rgr4","Grants",["kind":"balance","clears":["seven_day_omelette"]])
  try expect(omeletteGrant.clearsText == "refills Omelette weekly", "Omelette target")
  let oauthGrant = try window("rgr5","Grants",["kind":"balance","clears":["seven_day_oauth_apps"]])
  try expect(oauthGrant.clearsText == "refills Oauth Apps weekly", "OAuth apps target")
  let fableIgnored = try window("rgr6","Grants",["kind":"balance","clears":["seven_day_fable"]])
  try expect(fableIgnored.clearsText == "", "A grant never refills Fable itself")
  let mixed = try window("rgr7","Grants",["kind":"balance","clears":["seven_day_opus","five_hour","seven_day_fable","seven_day_future"]])
  try expect(mixed.clearsText == "refills Opus weekly + session + Future weekly",
    "Mixed clears keep reported order, Fable filtered, unknown humanized")
  let noClears = try window("five_hour","Five-hour usage",["usedPercent":10])
  try expect(noClears.clears == nil && noClears.clearsText == "", "Missing clears is nil, not an error")
  let malformedClears = try JSONDecoder().decode(AccountQuotaWindow.self, from: Data("""
    {"key":"g","label":"Grant","kind":"balance","clears":["five_hour",123,null]}
    """.utf8))
  try expect(malformedClears.clears == ["five_hour"], "Malformed clears items are skipped")
  let malformedClears2 = try JSONDecoder().decode(AccountQuotaWindow.self, from: Data("""
    {"key":"g","label":"Grant","kind":"balance","clears":42}
    """.utf8))
  try expect(malformedClears2.clears == nil || malformedClears2.clears == [],
    "Non-array clears is nil/empty, dashboard still decodes")

  let allowance = try window("session_reset_allowance","Session reset allowance",
    ["used": 2, "limit": 5, "remaining": 3, "unit": "resets", "kind": "balance", "resetAt": "2026-10-09T09:43:00Z"])
  try expect(allowance.isMeter == false, "Session allowance is an amount, not a meter")
  try expect(TrayFormat.nextAvailable(allowance.resetAt).hasPrefix("Next available "), "Allowance shows Next available for details")
  try expect(TrayFormat.nextAvailable(nil) == "", "Missing resetAt yields no Next available text")
  let past = "2026-10-01T10:00:00Z"
  let pastAllowance = try window("session_reset_allowance","Allowance",["resetAt": past, "kind": "balance"])
  let now = AccountFormatting.date("2026-10-02T12:00:00Z")!
  try expect(TrayReset.pending(pastAllowance, accountSampledAt: "2026-10-01T09:00:00Z", now: now) == nil,
    "Session allowance never treats a passed resetAt as pending")
  let noKindAllowance = try window("session_reset_allowance","Allowance",["resetAt": past])
  try expect(noKindAllowance.isMeter == false && TrayReset.pending(noKindAllowance, accountSampledAt: nil, now: now) == nil,
    "Allowance without kind is still an amount")
}

private func checkClaudeOpenPartialCopy() throws {
  func operation(_ state: String, _ confirmed: Int?, _ total: Int?) throws -> ClaudeOpenOperation {
    var object: [String: Any] = ["id": "op", "platform": "mac", "state": state, "message": NSNull()]
    object["confirmedCount"] = confirmed ?? NSNull()
    object["totalCount"] = total ?? NSNull()
    return try JSONDecoder().decode(ClaudeOpenOperation.self, from: JSONSerialization.data(withJSONObject: object))
  }
  let partial = try operation("opened", 3, 18), whole = try operation("opened", 18, 18), uncounted = try operation("opened", nil, nil)
  try expect(ClaudeOpenFlow.text(for: partial) == "Opened · copied 3 of 18"
    && ClaudeOpenFlow.text(for: whole) == "Opened"
    && ClaudeOpenFlow.text(for: uncounted) == "Opened",
    "An Open that ended with part of the history copied says how much")
}

private struct RefusedTransport: BarHTTPTransport {
  let error: TransportSafetyError
  func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) { throw error }
}

private func checkReviewR2() async throws {
  let outside = BarSessionTransport(resolver: { _ in ["192.168.1.5", "203.0.113.4"] })
  for path in ["api/auth/devices/pair", "api/auth/setup", "api/auth/login", "api/accounts/dashboard", "api/auth/devices/me"] {
    var request = URLRequest(url: URL(string: "http://dashboard.local/" + path)!)
    request.setValue("Bearer fixture-only", forHTTPHeaderField: "Authorization")
    do { _ = try await outside.send(request); throw CheckFailure(description: "HTTP DNS guard sent " + path) }
    catch TransportSafetyError.notLocal { }
  }
  for addresses in [["192.168.1.5"], ["::1", "10.0.0.1"]] {
    try LocalNetwork.requireLocalHTTP(URL(string: "http://dashboard.local")!, resolver: { _ in addresses })
  }
  do {
    try LocalNetwork.requireLocalHTTP(URL(string: "http://dashboard.internal")!, resolver: { _ in [] })
    throw CheckFailure(description: "Unresolved HTTP name accepted")
  } catch TransportSafetyError.notLocal { }
  for url in ["https://dashboard.example", "http://192.168.1.5", "http://[::1]"] {
    try LocalNetwork.requireLocalHTTP(URL(string: url)!, resolver: { _ in fatalError("Unexpected DNS lookup") })
  }
  for status in [301, 302, 303, 307, 308] {
    do {
      try BarSessionTransport.requireCanonicalResponse(HTTPURLResponse(url: testConnection().baseURL, statusCode: status, httpVersion: nil, headerFields: nil)!)
      throw CheckFailure(description: "Redirect accepted")
    } catch TransportSafetyError.redirect { }
  }
  let refusedURL = URL(string: "http://dashboard.local")!
  for safety in [TransportSafetyError.notLocal, .redirect] {
    let expected: AddressCheck = safety == .notLocal ? .notLocal(refusedURL, seenAs: nil) : .canonicalAddress(refusedURL)
    let probe = DashboardProbe(baseURL: refusedURL, transport: RefusedTransport(error: safety))
    let address = await probe.checkAddress(resolver: { _ in ["192.168.1.1"] })
    try expect(address == expected, "Address probe retains transport safety guidance")
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("aac-r2-unused-\(UUID().uuidString)/connection.json")
    let session = await MainActor.run { ConnectionSession(fileURL: file, makeTransport: { RefusedTransport(error: safety) }) }
    let paired = await session.pair(url: refusedURL, username: "fixture", password: "fixture-only")
    let setup = await session.setupAndPair(url: refusedURL, username: "fixture", password: "fixture-only", setupCode: nil)
    guard case .refused(let pairAddress) = paired, case .refused(let setupAddress) = setup else {
      throw CheckFailure(description: "Pair/setup discarded transport safety guidance")
    }
    try expect(pairAddress == expected && setupAddress == expected && !FileManager.default.fileExists(atPath: file.path),
      "Pair/setup safety refusals save nothing")
  }
  let paired = BarConnection(baseURL: testConnection().baseURL, username: "fixture", deviceId: "dev_0000000000000001",
    deviceToken: "aacd_" + String(repeating: "A", count: 43), installId: UUID().uuidString, pairedAt: "2026-10-15T12:00:00Z")
  let signedOut = MockTransport(replies: [
    "POST /api/claude/desktop-profiles/fixture/open": [MockReply(202, Data("{\"operationId\":\"op\",\"state\":\"copying\"}".utf8))],
    "GET /api/claude/desktop-profiles": [MockReply(401, Data("{\"code\":\"device_revoked\"}".utf8))],
  ])
  do {
    _ = try await ClaudeOpenFlow.run(client: AccountsClient(connection: paired, transport: signedOut),
      coordinator: ClaudeOpenCoordinator(), profile: "fixture", platform: "mac", sleep: { _ in }, progress: { _ in })
    throw CheckFailure(description: "Claude poll swallowed signed-out error")
  } catch BarClientError.signedOut { }
  let openCalls = await signedOut.recorded()
  try expect(openCalls.filter { $0.method == "POST" }.count == 1 && openCalls.count == 2, "Signed-out Open has one POST and stops polling")

  let note = SignedOutNote(reason: "disconnected", at: "2026-10-15T12:00:00Z", disconnectTold: false, credentialKind: "password")
  let decoded = try JSONDecoder().decode(SignedOutNote.self, from: JSONEncoder().encode(note))
  try expect(decoded.disconnectTold == false && decoded.credentialKind == "password", "Disconnect outcome and credential kind persist")
  var object = try JSONSerialization.jsonObject(with: dashboardJSON) as! [String: Any]
  var accounts = object["accounts"] as! [[String: Any]]
  accounts[0]["host"] = "nas1"
  accounts[0]["provider"] = "zai"
  accounts[0]["windows"] = [
    ["key": "pack-empty", "label": "Pack", "used": 0, "limit": 0, "remaining": 0, "usedPercent": 0],
    ["key": "pack-record", "label": "Pack", "remaining": 0],
    ["key": "pack-dated", "label": "Pack", "remaining": 0, "resetAt": "2026-10-16T12:00:00Z"],
    ["key": "weekly", "label": "Weekly", "usedPercent": 0],
  ]
  object["accounts"] = accounts
  let sample = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  try expect(sample.accounts[0].provenance == "nas1" && sample.accounts[0].platform == "mac", "Host provenance leaves platform intact")
  try expect(sample.accounts[0].provenanceLabel == "Nas1", "A host without a registry label is title-cased")
  var labelledObject = object
  var labelledAccounts = accounts
  labelledAccounts[0]["host"] = "alexis"
  labelledAccounts[0]["hostLabel"] = "Alexis PC"
  labelledObject["accounts"] = labelledAccounts
  let labelled = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: labelledObject))
  try expect(labelled.accounts[0].provenanceLabel == "Alexis PC" && labelled.accounts[0].provenance == "alexis",
    "A fallback computer is named by its registry label, and its id stays the provenance")
  labelledAccounts[0]["host"] = nil
  labelledObject["accounts"] = labelledAccounts
  let hostless = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: labelledObject))
  try expect(hostless.accounts[0].host == nil && hostless.accounts[0].provenanceLabel == "Mac",
    "A label without a host never renames the row's own platform")
  try expect(sample.accounts[0].visibleWindows.map(\.key) == ["pack-record", "pack-dated", "weekly"], "Only empty undated unidentified packs disappear; genuine zero meters remain")
  for (expiry, usable) in [("2020-01-01T00:00:00Z", false), ("2099-01-01T00:00:00Z", true), ("unknown", true)] {
    let data = try JSONSerialization.data(withJSONObject: ["key": "pack", "label": "Pack", "remaining": 4, "expiresAt": expiry])
    let pack = try JSONDecoder().decode(AccountQuotaWindow.self, from: data)
    try expect(pack.hasUsableCredit() == usable, "Expired Qwen packs cannot contribute usable credit")
  }
  let app = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent().appendingPathComponent("CCSBar")
  guard FileManager.default.isExecutableFile(atPath: app.path) else { throw CheckFailure(description: "Run swift build before native view checks") }
  let refused = try refusedCommand(app, arguments: ["--check-tray-cards"], timeout: 10)
  try expect(refused.finished && refused.status != 0 && refused.message.contains("--check-tray-cards"),
    "An unknown flag must print its name and exit non-zero before the app starts (finished: \(refused.finished), status: \(refused.status), message: \(refused.message))")
}

private func checkNativeViews() throws {
  let process = Process()
  process.executableURL = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent().appendingPathComponent("CCSBar")
  process.arguments = ["--check-review-r2"]
  let pipe = Pipe()
  process.standardOutput = pipe
  try process.run()
  let output = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
  process.waitUntilExit()
  try expect(process.terminationReason == .exit && process.terminationStatus == 0,
    "Native view and view-model regression checks:\n" + output)
}

private func checkAntigravityCLIOnly() throws {
  let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Tests/Fixtures/antigravity-cli-services.json")
  let dashboard = try JSONDecoder().decode(AccountDashboard.self, from: Data(contentsOf: fixture))
  let saved = TrayFormat.referenceNow
  defer { TrayFormat.referenceNow = saved }
  TrayFormat.referenceNow = AccountFormatting.date(dashboard.updatedAt)
  func only(_ id: String, active: Bool = true) throws -> (AccountDashboard, DashboardAccount) {
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
    object["accounts"] = (object["accounts"] as! [[String: Any]]).filter { $0["id"] as? String == id }
      .map { account in var account = account; account["isActive"] = active; return account }
    let single = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
    return (single, single.accounts[0])
  }
  let cliKeys = ["cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly"]
  let appNumbers: Set<Double> = [11.11, 0.09, 22.22, 37.83, 44.44, 55.55, 66.66, 77.77, 88.88, 99.99, 51.51, 61.61, 71.71, 81.81, 91.91]
  func shown(_ account: DashboardAccount, _ key: String) -> Double? {
    account.visibleWindows.first { $0.key == key }?.meterUsedPercent
  }
  func trayNumbers(_ account: DashboardAccount, _ columns: [(key: String, label: String)]) -> [Double] {
    columns.compactMap { shown(account, $0.key) }
      + TrayColumns.detailsMeterOrder(provider: "antigravity", account.visibleWindows.filter(\.isMeter)).compactMap(\.meterUsedPercent)
  }
  let agy = dashboard.accounts.filter { $0.provider == "antigravity" }
  let columns = TrayColumns.antigravity(agy)
  var failed: [String] = []
  func scenario(_ name: String, _ body: () throws -> Void) {
    do { try body() } catch { failed.append("\(name): \(error)") }
  }

  scenario("CLI-only rows") {
    try expect(columns.map(\.key) == cliKeys + ["cli-gemini-argon-wtu-weekly"],
      "The Antigravity columns are T3's CLI pools only, in panel order, with T3's Argon pool after them")
    try expect(Array(columns.prefix(4)).map(\.label) == ["T3 Gemini 5hr", "T3 Gemini wk", "T3 Claude GPT 5hr", "T3 Claude GPT wk"],
      "T3's four columns use Home's short captions")
    let (bothDashboard, both) = try only("antigravity:t3-both")
    try expect(cliKeys.map { shown(both, $0) } == [29.68, 8.48, 3.5, 6.25] && shown(both, "cli-gemini-argon-wtu-weekly") == 12.5,
      "Each T3 cell shows T3's own reading, never the app's and never a sum")
    try expect(!both.visibleWindows.contains { $0.isMeter && !$0.key.hasPrefix("cli-") }
      && !both.visibleWindows.contains { $0.key == "google-ai-credits" },
      "No app pool is a tray window (Details included) and there is no credits row")
    try expect(TrayColumns.detailsMeterOrder(provider: "antigravity", both.visibleWindows.filter(\.isMeter)).map(\.key)
      == cliKeys + ["cli-gemini-argon-wtu-weekly"], "Details lists T3's pools in the row's order")
    let firstDetails = both.visibleWindows.first { $0.key == "cli-gemini-5h" }.map { TrayColumns.fullLabel(provider: "antigravity", $0) }
    try expect(firstDetails == "Gemini Models · 5-hour" && TrayColumns.labelParts(firstDetails ?? "")?.subtitle == "5-hour",
      "Details titles T3's pools without the service suffix, so the period subtitle stays whole")
    try expect(both.fiveHourWindow?.key == "cli-gemini-5h" && both.weeklyWindow?.key == "cli-gemini-weekly"
      && both.antigravityHeadlineWindow?.key == "cli-gemini-5h", "The headline windows are T3's")
    let bothReading = MenuBarReading.make(dashboard: bothDashboard, provider: "antigravity", mode: .used)
    try expect(bothReading?.value == 29.68 && bothReading?.detail == "Antigravity · agy-both@example.com · 5-hour used",
      "The menu bar shows T3's Gemini 5-hour reading")
  }

  scenario("CLI unavailable") {
    let (downDashboard, down) = try only("antigravity:t3-down")
    let downColumns = TrayColumns.antigravity([down])
    try expect(downColumns.map(\.key) == cliKeys + ["cli-gemini-argon-wtu-weekly"],
      "A failed T3 service keeps T3's columns")
    try expect(trayNumbers(down, downColumns).isEmpty,
      "A failed T3 service shows no number in the row or in Details: not 0 and not the app's")
    try expect(downColumns.allSatisfy { column in
        shown(down, column.key) == nil && (down.visibleWindows.contains { $0.key == column.key }
          || down.antigravityMissingCell(column.key) == .unavailable)
      }, "Every T3 cell of a failed service reads Unavailable")
    try expect(MenuBarReading.make(dashboard: downDashboard, provider: "antigravity", mode: .used) == nil
      && down.antigravityHeadlineWindow?.meterUsedPercent == nil, "The menu bar shows the icon alone, never the app's number")
    try expect(down.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .unavailable,
      "Without a live T3 reading an extra T3 pool never reads Not reported (the app's live reading does not count)")
  }

  scenario("app-only older dashboard") {
    let (oldDashboard, old) = try only("antigravity:app-only")
    let oldColumns = TrayColumns.antigravity([old])
    try expect(oldColumns.isEmpty, "An app-only dashboard with no T3 pool reading brings no columns")
    try expect(old.antigravityMissingCell("cli-gemini-5h") == .unavailable
      && old.antigravityMissingCell("cli-3p-weekly") == .unavailable,
      "T3's missing pools still read Unavailable")
    try expect(trayNumbers(old, oldColumns).isEmpty && old.antigravityHeadlineWindow == nil && old.fiveHourWindow == nil
      && MenuBarReading.make(dashboard: oldDashboard, provider: "antigravity", mode: .remaining) == nil,
      "No app number reaches the row, Details or the menu bar")
    try expect(!agy.flatMap { trayNumbers($0, columns) }.contains(where: appNumbers.contains),
      "No app number appears anywhere in the tray")
    try expect(old.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .unavailable,
      "An app-only dashboard's live app reading never makes a T3 pool read Not reported")
  }

  scenario("old plan keys ignored on T3's columns") {
    var weekly = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
    weekly["accounts"] = (weekly["accounts"] as! [[String: Any]]).filter { $0["id"] as? String == "antigravity:app-only" }
      .map { account in
        var account = account
        account["antigravityPlan"] = ["class": "free", "quotaPolicy": "weekly", "summary": "Weekly.", "models": [],
          "thirdPartyModels": false, "creditsOverage": false]
        return account
      }
    let free = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: weekly)).accounts[0]
    try expect(free.antigravityMissingCell("cli-gemini-5h") == .unavailable && free.antigravityMissingCell("cli-3p-weekly") == .unavailable
      && free.antigravityMissingCell("cli-gemini-weekly") == .unavailable,
      "An old server's plan object never reword a missing T3 pool")
  }
  scenario("legacy cached flag") {
    let object = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
    var account = (object["accounts"] as! [[String: Any]])[0]
    account["status"] = "ok"
    account["windows"] = [["key": "cli-gemini-weekly", "label": "Gemini Models · Weekly", "usedPercent": 0, "cached": true]]
    let cached = try JSONDecoder().decode(DashboardAccount.self, from: JSONSerialization.data(withJSONObject: account))
    try expect(cached.antigravityMissingCell("cli-gemini-argon-wtu-weekly") == .unavailable,
      "A cached reading cannot say that a missing extra pool is Not reported")
  }
  if !failed.isEmpty { throw CheckFailure(description: failed.joined(separator: "; ")) }
}

private func refusedCommand(_ executable: URL, arguments: [String], timeout: TimeInterval)
  -> (finished: Bool, status: Int32, message: String) {
  let process = Process()
  process.executableURL = executable
  process.arguments = arguments
  let pipe = Pipe()
  process.standardError = pipe
  let exited = DispatchSemaphore(value: 0)
  process.terminationHandler = { _ in exited.signal() }
  do { try process.run() } catch { return (false, -1, "") }
  var finished = exited.wait(timeout: .now() + timeout) == .success
  if !finished {
    process.terminate()
    finished = exited.wait(timeout: .now() + 5) == .success
  }
  let message = finished ? String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self) : ""
  return (finished, finished ? process.terminationStatus : -1, message)
}

private func checkTrayCommandLine() throws {
  let valid: [([String], TrayLaunch)] = [
    ([], .gui),
    (["--check-review-r2"], .reviewR2),
    (["--check-signin"], .checkSignIn),
    (["--check-menu-bar-prefs"], .checkMenuBarPrefs),
    (["--check-native-tooltips", "fixture.json"], .checkNativeTooltips("fixture.json")),
    (["--check-hover-occlusion", "fixture.json"], .checkHoverOcclusion("fixture.json")),
    (["--check-meter-geometry", "fixture.json"], .checkMeterGeometry("fixture.json")),
    (["--check-native-packs", "fixture.json", "packs.png"], .checkNativePacks("fixture.json", "packs.png")),
    (["--self-test", "fixture.json"], .selfTest("fixture.json")),
    (["--toggle-test", "fixture.json"], .toggleTest("fixture.json")),
    (["--render-preview", "fixture.json", "panel.png"], .renderPreview("fixture.json", "panel.png", [])),
    (["--render-preview", "fixture.json", "panel.png", "--dark", "--settings", "--plain", "--connect",
      "--width=760", "--details=alpha", "--signin=first-run", "--hover=alpha", "--reduce-transparency",
      "--increase-contrast"],
     .renderPreview("fixture.json", "panel.png", ["--dark", "--settings", "--plain", "--connect",
      "--width=760", "--details=alpha", "--signin=first-run", "--hover=alpha", "--reduce-transparency",
      "--increase-contrast"])),
    (["-AppleLanguages", "(de)"], .gui),
    (["-NSDocumentRevisionsDebugMode", "YES", "--check-signin"], .checkSignIn),
    (["--check-signin", "-AppleLanguages", "(de)"], .checkSignIn),
    (["--e2e", "http://127.0.0.1:3901"], .e2e(["http://127.0.0.1:3901"])),
    (["--e2e", "http://127.0.0.1:3901", "main"], .e2e(["http://127.0.0.1:3901", "main"])),
    (["--click-at", "10", "20"], .clickAt(10, 20)),
  ]
  for (arguments, expected) in valid {
    guard case .success(let parsed) = TrayCommandLine.parse(arguments), parsed == expected else {
      throw CheckFailure(description: "\(arguments) must parse as \(expected)")
    }
  }
  let refused: [([String], String)] = [
    (["--check-tray-cards"], "--check-tray-cards"),
    (["--launch"], "--launch"),
    (["--self-test"], "--self-test"),
    (["--check-signin", "--old-flag"], "--old-flag"),
    (["--render-preview", "fixture.json", "panel.png", "--old-flag"], "--old-flag"),
    (["--render-preview", "fixture.json", "panel.png", "--width=wide"], "--width=wide"),
    (["--e2e", "http://127.0.0.1:3901", "main", "--old-flag"], "--old-flag"),
    (["--click-at", "10", "x"], "--click-at"),
    (["-AppleLanguages"], "-AppleLanguages"),
    (["-NSDocumentRevisionsDebugMode"], "-NSDocumentRevisionsDebugMode"),
    (["-NSUnknown"], "-NSUnknown"),
    (["-some-other", "value"], "-some-other"),
    (["-AppleLanguages", "(de)", "--check-tray-cards"], "--check-tray-cards"),
  ]
  for (arguments, needle) in refused {
    guard case .failure(let error) = TrayCommandLine.parse(arguments), error.description.contains(needle) else {
      throw CheckFailure(description: "\(arguments) must be refused with \(needle)")
    }
  }
}

private func checkNoTrayCards() throws {
  let root = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
  let menu = try String(contentsOf: root.appendingPathComponent("Sources/CCSBarApp/AccountsMenuView.swift"), encoding: .utf8)
  let model = try String(contentsOf: root.appendingPathComponent("Sources/CCSBarApp/AccountsViewModel.swift"), encoding: .utf8)
  let client = try String(contentsOf: root.appendingPathComponent("Sources/CCSBarCore/AccountsClient.swift"), encoding: .utf8)
  let appFiles = try FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent("Sources/CCSBarApp").path)
  let coreFiles = try FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent("Sources/CCSBarCore").path)
  try expect(!menu.contains("TrayCardsView") && !menu.contains("Needs you"), "The tray menu must not have a cards section")
  try expect(!model.contains("TrayCard") && !model.contains("cardRead"), "The tray model must not load cards")
  try expect(!client.contains("api/status/cards"), "The tray client must not read the status cards route")
  try expect(!(appFiles + coreFiles).contains { $0.contains("TrayCards") }, "The tray targets must not carry card view files")
}

if CommandLine.arguments.contains("--check-live") {
  await checkLive()
} else {
let steps: [(name: String, run: () async throws -> Void)] = [
  ("tray menu has no cards section or status cards read",
    checkNoTrayCards),
  ("tray command line accepts Cocoa default pairs and refuses unknown flags",
    checkTrayCommandLine),
  ("review R2 transport, sign-out and native views",
    checkReviewR2),
  ("native review rows, tooltips, sign-out and Antigravity views",
    checkNativeViews),
  ("session sharing and Mac dashboard queries",
    checkSessionAndQueries),
  ("Origin, JSON, and Claude launch contract",
    checkWrites),
  ("rejected profile identifiers and Claude allowlist",
    checkRejectedProfileIdentifiers),
  ("bounded expired-session retry",
    checkExpiredSession),
  ("failed-login backoff and malformed payload handling",
    checkLoginBackoffAndBadPayload),
  ("29 private-error canary cases and local action isolation",
    checkSafeHTTPFailures),
  ("unknown quota and exact reset timestamps",
    checkUnknownQuotaAndExactReset),
  ("optional usage metadata, balances, and independent expiration",
    checkUsageMetadata),
  ("retained optional-window Cached labels and original sample timestamps",
    checkCachedWindowProvenance),
  ("provider grouping preserves accounts, actual active quota, and all detail windows",
    checkProviderGrouping),
  ("provider-scoped visible windows, real zero quota, reset packs, and distinct Go accounts",
    checkVisibleUsageWindows),
  ("private connection file and origin validation",
    checkPrivateConnectionFile),
  ("complete Codex dashboard DTO, exact compact cores, no aliases, raw Details, and provider isolation",
    checkCodexCompactFullDashboardDTO),
  ("Claude Sign-in needed per computer before Open, read loosely",
    checkClaudeSignInNeeded),
  ("retired switching fields ignored, tray order, and tray-hidden providers and accounts",
    checkDashboardAdditions),
  ("Fable plan labels, exact Codex cells, menu-bar reading, two-decimal numbers, and no-overshoot motion",
    checkTrayPresentation),
  ("account rows head with the Label and carry the email on their second line",
    checkAccountHeading),
  ("Antigravity four-column order, muted missing cells, and pool labels",
    checkAntigravityColumns),
  ("shared table: every row the dashboard sends shows Home's columns, cells, notes and amounts",
    checkSharedTrayTable),
  ("Home's compact words over the list it printed for the bars",
    checkCompactList),
  ("Home's number writers, over the reviewer's 120,024 numbers",
    checkNumberWords),
  ("The percent count-up keeps the target's precision, frame by frame",
    checkCountingPercent),
  ("The packs button and its popup write Home's words through the one writer",
    checkPackWords),
  ("Antigravity rows show no plan, credits or project line; other providers keep their plan",
    checkAntigravityHasNoPlanDisplay),
  ("Antigravity CLI only: T3's pools alone, a failed T3 service and an app-only dashboard keep no invented columns or app numbers",
    checkAntigravityCLIOnly),
  ("menu-bar provider, account, window and value selection with pending hiding the number",
    checkMenuBarSelection),
  ("sign-in and Change verify before saving: wrong address, wrong login, cancel, timeout, success, first run",
    checkConnectionChange),
  ("readings from before their reset show as new reading pending, never 0%",
    checkResetPending),
  ("status-item presses toggle instead of dismissing; presses elsewhere still dismiss",
    checkStatusItemToggle),
  ("Claude Open progress: 200, 202 polling with counts, failed, blocked_uncertain, 409, deadline, one POST",
    checkClaudeOpenProgress),
  ("Claude Open that ends with part of the history copied says how much",
    checkClaudeOpenPartialCopy),
  ("connection file versions 1 and 2 and signed out: one shape, 0600 in 0700, never a password next to a key",
    checkConnectionVersions),
  ("device key as Bearer on every tray route, no login, 401 device codes as sign-outs with who and when, 503 kept",
    checkBearerClient),
  ("local-network check: private, loopback and fc00::/7 local; public, CGNAT, link-local and unknown refused",
    checkLocalNetwork),
  ("address check states: not local (tray and dashboard), pairing off, setup code, sign-in off, unreachable, wrong address, numeric address for plain HTTP",
    checkAddressStates),
  ("pairing: wrong password with tries, refusals, verify before saving, Re-pair under a new install id (unconfirmed, unsaved, cancelled), one install id per session, rate limit, password fallback",
    checkPairingFlow),
  ("first-run setup code, form checks and strength meter, then pairing",
    checkSetupFlow),
  ("migration from a stored password: rollback copy until the first 200, restore on a device code, 24-hour rollback limit, hourly retry after a refusal",
    checkMigrationFlow),
  ("sign-out keeps the address and username without the key; Disconnect revokes on the dashboard, then forgets it",
    checkSignOutAndDisconnect),
  ("rotation after rotateAfter: saved before first use, refusals keep the key and wait, revocation surfaces",
    checkRotation),
  ("dashboard resetPassed mark honoured with the tray's own F6 rule",
    checkResetPassedField),
  ("plan class gate: Max-class Ultra shows Fable, Pro class beats a Max name, absent class falls back to the name, malformed class degrades",
    checkPlanClassGate),
  ("dynamic Claude windows: exact Fable vs surface, no scoped substitution, clears refill text, session allowance amount",
    checkDynamicClaudeWindows),
  ("API credits detail rows: visible for Claude/Codex/Antigravity/Muse, hidden from compact rows, clean USD formatting",
    checkApiCreditsDetails),
]
var failures: [String] = []
for step in steps {
  do {
    try await step.run()
    print("PASS \(step.name)")
  } catch {
    print("FAIL \(step.name)")
    failures.append("\(step.name): \(error)")
  }
}
if failures.isEmpty {
  print("AI Account Center core checks passed (offline; no real credentials or network)")
} else {
  fputs("AI Account Center core check failed in \(failures.count) of \(steps.count) checks:\n"
    + failures.joined(separator: "\n") + "\n", stderr)
  exit(1)
}
}
