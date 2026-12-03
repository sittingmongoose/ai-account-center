import Foundation

public struct SignedOutNote: Codable, Sendable, Equatable {
  public let reason: String
  public let at: String
  public let revokedReason: String?
  public let revokedBy: String?
  public let disconnectTold: Bool?
  public let credentialKind: String?

  public init(reason: String, at: String, revokedReason: String? = nil, revokedBy: String? = nil,
    disconnectTold: Bool? = nil, credentialKind: String? = nil) {
    self.reason = reason
    self.at = at
    self.revokedReason = revokedReason
    self.revokedBy = revokedBy
    self.disconnectTold = disconnectTold
    self.credentialKind = credentialKind
  }
}

public struct BarConnection: Codable, Sendable {
  public let version: Int?
  public let baseURL: URL
  public let username: String
  public let password: String?
  public let deviceId: String?
  public let deviceToken: String?
  public let installId: String?
  public let pairedAt: String?
  public let signedOut: SignedOutNote?

  public init(baseURL: URL, username: String, password: String) {
    self.init(version: nil, baseURL: baseURL, username: username, password: password, deviceId: nil,
      deviceToken: nil, installId: nil, pairedAt: nil, signedOut: nil)
  }

  public init(baseURL: URL, username: String, deviceId: String, deviceToken: String, installId: String, pairedAt: String) {
    self.init(version: 2, baseURL: baseURL, username: username, password: nil, deviceId: deviceId,
      deviceToken: deviceToken, installId: installId, pairedAt: pairedAt, signedOut: nil)
  }

  private init(version: Int?, baseURL: URL, username: String, password: String?, deviceId: String?,
    deviceToken: String?, installId: String?, pairedAt: String?, signedOut: SignedOutNote?) {
    self.version = version
    self.baseURL = baseURL
    self.username = username
    self.password = password
    self.deviceId = deviceId
    self.deviceToken = deviceToken
    self.installId = installId
    self.pairedAt = pairedAt
    self.signedOut = signedOut
  }

  public func signingOut(_ note: SignedOutNote) -> BarConnection {
    BarConnection(version: 2, baseURL: baseURL, username: username, password: nil, deviceId: nil, deviceToken: nil,
      installId: installId, pairedAt: nil, signedOut: note)
  }

  public func rotating(to token: String) -> BarConnection {
    BarConnection(version: 2, baseURL: baseURL, username: username, password: nil, deviceId: deviceId,
      deviceToken: token, installId: installId, pairedAt: pairedAt, signedOut: nil)
  }

  public var isPaired: Bool { deviceToken != nil }
  public var hasPassword: Bool { !(password ?? "").isEmpty }
  public var isSignedOut: Bool { !isPaired && !hasPassword }

  public static var stateDirectory: URL {
    if let custom = ProcessInfo.processInfo.environment["AAC_TRAY_STATE_DIR"], !custom.isEmpty {
      return URL(fileURLWithPath: custom, isDirectory: true)
    }
    return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".ccs/bar", isDirectory: true)
  }

  public static var configURL: URL { stateDirectory.appendingPathComponent("accounts-connection.json") }

  public static func rollbackURL(for url: URL = configURL) -> URL {
    url.deletingLastPathComponent().appendingPathComponent("accounts-connection.v1-rollback.json")
  }

  public static func load(from url: URL = configURL) throws -> BarConnection {
    let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
    let permissions = (attrs[.posixPermissions] as? NSNumber)?.intValue ?? 0o777
    guard permissions & 0o077 == 0 else { throw BarClientError.privateConfigRequired }
    let config: BarConnection
    do { config = try JSONDecoder().decode(BarConnection.self, from: Data(contentsOf: url)) }
    catch { throw BarClientError.invalidConnection }
    guard config.isValid else { throw BarClientError.invalidConnection }
    return config
  }

  public var isValid: Bool {
    guard Self.isDashboardURL(baseURL), !username.isEmpty else { return false }
    if let installId, !DeviceToken.isInstallId(installId) { return false }
    if version == 2 {
      guard password == nil else { return false }
      if let deviceToken {
        return DeviceToken.isWellFormed(deviceToken) && DeviceToken.isDeviceId(deviceId ?? "") && signedOut == nil
      }
      return signedOut != nil && deviceId == nil
    }
    return version == nil && hasPassword && deviceToken == nil && deviceId == nil && signedOut == nil
  }

  public static func isDashboardURL(_ url: URL) -> Bool {
    ["http", "https"].contains(url.scheme ?? "") && url.host != nil && url.user == nil && url.password == nil
      && url.query == nil && url.fragment == nil && (url.path.isEmpty || url.path == "/")
  }
}

public enum DeviceToken {
  public static func isWellFormed(_ token: String) -> Bool {
    token.range(of: "^aacd_[A-Za-z0-9_-]{43}\\z", options: .regularExpression) != nil
  }
  public static func isDeviceId(_ id: String) -> Bool {
    id.range(of: "^dev_[0-9a-f]{16}\\z", options: .regularExpression) != nil
  }
  public static func isInstallId(_ id: String) -> Bool { UUID(uuidString: id) != nil }
}

public enum BarClientError: LocalizedError {
  case privateConfigRequired
  case invalidConnection
  case missingConnection
  case authentication
  case rateLimited
  case status(Int, String?)
  case nonHTTPResponse
  case decoding
  case signedOut(SignedOutNote)

  public var errorDescription: String? {
    switch self {
    case .privateConfigRequired: return "The AI Account Center connection file must be readable only by your user."
    case .invalidConnection: return "The AI Account Center connection configuration is invalid."
    case .missingConnection: return "The AI Account Center connection is not configured."
    case .authentication: return "The AI Account Center dashboard login was rejected."
    case .rateLimited: return "AI Account Center login is temporarily limited. Try again in 15 minutes."
    case .status(let code, let message): return message ?? "AI Account Center returned HTTP \(code)."
    case .nonHTTPResponse: return "AI Account Center did not return an HTTP response."
    case .decoding: return "The AI Account Center account data could not be read."
    case .signedOut: return "This tray was signed out. Pair it again to see usage."
    }
  }
}
