import Foundation

public struct AccountDashboard: Decodable, Sendable {
  public let schemaVersion: Int
  public let updatedAt: String
  public let accounts: [DashboardAccount]
  public let settings: AccountRefreshSettings?
  public let hiddenProviders: Set<String>
  public let trayHiddenProviders: Set<String>
  public let providers: [DashboardProvider]
  public let providerGroups: [ProviderGroup]

  private enum CodingKeys: String, CodingKey {
    case schemaVersion, updatedAt, accounts, settings, hiddenProviders, providers
  }

  public init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    schemaVersion = try container.decode(Int.self, forKey: .schemaVersion)
    updatedAt = try container.decode(String.self, forKey: .updatedAt)
    accounts = try container.decode([DashboardAccount].self, forKey: .accounts)
    settings = try container.decodeIfPresent(AccountRefreshSettings.self, forKey: .settings)
    let topLevel = (try? container.decodeIfPresent([String].self, forKey: .hiddenProviders)) ?? nil
    hiddenProviders = Set((topLevel ?? []) + (settings?.hiddenProviders ?? []))
    let rawProviders = (try? container.decodeIfPresent([FailableProvider].self, forKey: .providers)) ?? nil
    providers = (rawProviders ?? []).compactMap(\.value)
    trayHiddenProviders = Set(providers.filter { $0.trayVisible == false }.map(\.id) + (settings?.trayHiddenProviders ?? []))
    let allAccounts = accounts
    let hidden = trayHiddenProviders
    let shown = allAccounts.filter { !hidden.contains($0.provider) && $0.trayHidden != true }
    providerGroups = ProviderGroupBuilder.build(shown: shown)
  }

  public var visibleAccounts: [DashboardAccount] {
    accounts.filter { !trayHiddenProviders.contains($0.provider) && $0.trayHidden != true }
  }

  public var trayHiddenAccounts: [DashboardAccount] { accounts.filter { $0.trayHidden == true } }
}

extension AccountQuotaWindow {
  public func hasUsableCredit(now: Date = Date()) -> Bool {
    (remaining ?? 0) > 0 && (AccountFormatting.date(expiresAt).map { $0 > now } ?? true)
  }
}

public struct AccountRefreshSettings: Decodable, Sendable {
  public let refreshIntervalSeconds: Int
  public let hiddenProviders: [String]?
  public let trayHiddenProviders: [String]?
  public var validatedInterval: TimeInterval {
    TimeInterval((30...3600).contains(refreshIntervalSeconds) ? refreshIntervalSeconds : 60)
  }

  private enum CodingKeys: String, CodingKey { case refreshIntervalSeconds, hiddenProviders, trayHiddenProviders }

  public init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    refreshIntervalSeconds = try container.decode(Int.self, forKey: .refreshIntervalSeconds)
    hiddenProviders = (try? container.decodeIfPresent([String].self, forKey: .hiddenProviders)) ?? nil
    trayHiddenProviders = (try? container.decodeIfPresent([String].self, forKey: .trayHiddenProviders)) ?? nil
  }
}

public struct DashboardProvider: Decodable, Sendable, Equatable {
  public let id: String
  public let label: String?
  public let order: Int?
  public let visible: Bool?
  public let trayVisible: Bool?
}

private struct FailableProvider: Decodable {
  let value: DashboardProvider?
  init(from decoder: Decoder) throws { value = try? DashboardProvider(from: decoder) }
}

public struct AntigravityPlan: Decodable, Sendable, Equatable {
  public let planClass: String?
  public let quotaPolicy: String?
  public let summary: String?
  public let models: [String]
  public let thirdPartyModels: Bool?
  public let creditsOverage: Bool?

  private enum CodingKeys: String, CodingKey {
    case planClass = "class", quotaPolicy, summary, models, thirdPartyModels, creditsOverage
  }

  public init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    planClass = (try? container.decodeIfPresent(String.self, forKey: .planClass)) ?? nil
    quotaPolicy = (try? container.decodeIfPresent(String.self, forKey: .quotaPolicy)) ?? nil
    summary = (try? container.decodeIfPresent(String.self, forKey: .summary)) ?? nil
    models = ((try? container.decodeIfPresent(LenientStringList.self, forKey: .models)) ?? nil)?.values ?? []
    thirdPartyModels = (try? container.decodeIfPresent(Bool.self, forKey: .thirdPartyModels)) ?? nil
    creditsOverage = (try? container.decodeIfPresent(Bool.self, forKey: .creditsOverage)) ?? nil
  }

  public var sharesFamilyPool: Bool { ["pro", "ultra", "ultra-5x", "ultra-20x"].contains(planClass ?? "") }
  public var weeklyOnly: Bool { quotaPolicy == "weekly" }
  public var noQuota: Bool { quotaPolicy == "none" }
}

public struct DashboardAccount: Decodable, Identifiable, Sendable {
  public let id: String
  public let provider: String
  public let providerLabel: String
  public let label: String
  public let email: String?
  public let plan: String?
  public let planClass: String?
  public let platform: String
  public let host: String?
  public let hostLabel: String?
  public var provenance: String { host ?? platform }
  public var provenanceLabel: String {
    if host != nil, let hostLabel, !hostLabel.isEmpty { return hostLabel }
    return TrayFormat.platformName(provenance)
  }
  public let source: String
  public let status: String
  public let message: String?
  public let fetchedAt: String?
  public let sampledAt: String?
  public let isActive: Bool
  public let windows: [AccountQuotaWindow]
  public let capabilities: AccountCapabilities
  public let trayHidden: Bool?
  public let signInNeeded: LenientStringList?
  public let antigravityPlan: AntigravityPlan?

  private enum CodingKeys: String, CodingKey {
    case id, provider, providerLabel, label, email, plan, platform, host, hostLabel, source, status, message
    case fetchedAt, sampledAt, isActive, windows, capabilities, trayHidden, signInNeeded, antigravityPlan
    case planClass
  }

  public init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    id = try container.decode(String.self, forKey: .id)
    provider = try container.decode(String.self, forKey: .provider)
    providerLabel = try container.decode(String.self, forKey: .providerLabel)
    label = try container.decode(String.self, forKey: .label)
    email = try container.decodeIfPresent(String.self, forKey: .email)
    plan = try container.decodeIfPresent(String.self, forKey: .plan)
    planClass = (try? container.decodeIfPresent(String.self, forKey: .planClass)) ?? nil
    platform = try container.decode(String.self, forKey: .platform)
    host = try container.decodeIfPresent(String.self, forKey: .host)
    hostLabel = (try? container.decodeIfPresent(String.self, forKey: .hostLabel)) ?? nil
    source = try container.decode(String.self, forKey: .source)
    status = try container.decode(String.self, forKey: .status)
    message = try container.decodeIfPresent(String.self, forKey: .message)
    fetchedAt = try container.decodeIfPresent(String.self, forKey: .fetchedAt)
    sampledAt = try container.decodeIfPresent(String.self, forKey: .sampledAt)
    isActive = try container.decode(Bool.self, forKey: .isActive)
    windows = try container.decode([AccountQuotaWindow].self, forKey: .windows)
    capabilities = try container.decode(AccountCapabilities.self, forKey: .capabilities)
    trayHidden = try container.decodeIfPresent(Bool.self, forKey: .trayHidden)
    signInNeeded = try container.decodeIfPresent(LenientStringList.self, forKey: .signInNeeded)
    antigravityPlan = (try? container.decodeIfPresent(AntigravityPlan.self, forKey: .antigravityPlan)) ?? nil
  }

  public var identity: String { email ?? label }
  public var heading: String { label.isEmpty ? identity : label }
  public var emailLine: String? {
    guard let email, !email.isEmpty, email != heading else { return nil }
    return email
  }
  public var signInNeededPlatforms: [String] {
    guard provider == "claude", let listed = signInNeeded?.values else { return [] }
    return ["mac", "windows"].filter { listed.contains($0) && capabilities.claudePlatforms.contains($0) }
  }
  public var signInNeededText: String? {
    let names = signInNeededPlatforms.map { $0 == "mac" ? "Mac" : "Windows" }
    return names.isEmpty ? nil : "Sign-in needed on " + names.joined(separator: " and ")
  }
  public func claudeOpenHelp(_ platform: String) -> String {
    let name = platform == "mac" ? "Mac" : "Windows"
    return signInNeededPlatforms.contains(platform)
      ? "Claude Desktop needs a sign-in on \(name). Open shows the Claude Desktop sign-in window for \(identity); sign in once on that computer. Claude Code sign-ins are checked separately."
      : "Open \(identity) in Claude on \(name)"
  }
  public var canOpenOnMac: Bool {
    provider == "claude" && capabilities.claudeProfileId != nil && capabilities.claudePlatforms.contains("mac")
  }
}

public struct LenientStringList: Decodable, Sendable {
  public let values: [String]

  private struct Skip: Decodable { init(from decoder: Decoder) throws {} }

  public init(from decoder: Decoder) throws {
    var values: [String] = []
    if var items = try? decoder.unkeyedContainer() {
      while !items.isAtEnd {
        if let value = try? items.decode(String.self) { values.append(value) }
        else if (try? items.decode(Skip.self)) == nil { break }
      }
    }
    self.values = values
  }
}

public struct AccountCapabilities: Decodable, Sendable {
  public let codexProfile: String?
  public let claudeProfileId: String?
  public let claudePlatforms: [String]
  public let antigravityProfileId: String?
  public let antigravityHostIds: [String]?
}

public struct AccountQuotaWindow: Decodable, Identifiable, Sendable {
  public let key: String
  public let label: String
  public let usedPercent: Double?
  public let remainingPercent: Double?
  public let resetAt: String?
  public let windowMinutes: Double?
  public let used: Double?
  public let limit: Double?
  public let unit: String?
  public let kind: String?
  public let remaining: Double?
  public let expiresAt: String?
  public let unlimited: Bool?
  public let enabled: Bool?
  public let status: String?
  public let cached: Bool?
  public let sampledAt: String?
  public let poolId: String?
  public let resetPassed: Bool?
  public let clears: [String]?
  public var id: String { key }

  private enum CodingKeys: String, CodingKey {
    case key, label, usedPercent, remainingPercent, resetAt, windowMinutes, used, limit, unit, kind, remaining, expiresAt, unlimited, enabled, status, cached, sampledAt, poolId, resetPassed, clears
  }

  public init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    key = try container.decode(String.self, forKey: .key)
    label = try container.decode(String.self, forKey: .label)
    usedPercent = try container.decodeIfPresent(Double.self, forKey: .usedPercent)
    remainingPercent = try container.decodeIfPresent(Double.self, forKey: .remainingPercent)
    resetAt = try container.decodeIfPresent(String.self, forKey: .resetAt)
    windowMinutes = try container.decodeIfPresent(Double.self, forKey: .windowMinutes)
    used = try container.decodeIfPresent(Double.self, forKey: .used)
    limit = try container.decodeIfPresent(Double.self, forKey: .limit)
    unit = try container.decodeIfPresent(String.self, forKey: .unit)
    kind = try container.decodeIfPresent(String.self, forKey: .kind)
    remaining = try container.decodeIfPresent(Double.self, forKey: .remaining)
    expiresAt = try container.decodeIfPresent(String.self, forKey: .expiresAt)
    unlimited = try container.decodeIfPresent(Bool.self, forKey: .unlimited)
    enabled = try container.decodeIfPresent(Bool.self, forKey: .enabled)
    status = try container.decodeIfPresent(String.self, forKey: .status)
    cached = try? container.decodeIfPresent(Bool.self, forKey: .cached)
    sampledAt = try container.decodeIfPresent(String.self, forKey: .sampledAt)
    poolId = try container.decodeIfPresent(String.self, forKey: .poolId)
    resetPassed = try container.decodeIfPresent(Bool.self, forKey: .resetPassed)
    clears = (try? container.decodeIfPresent(LenientStringList.self, forKey: .clears))?.values
  }

  public var clampedUsedPercent: Double? {
    guard let value = usedPercent, value.isFinite, value >= 0 else { return nil }
    return value
  }
  public var clampedRemainingPercent: Double? {
    guard let value = remainingPercent, value.isFinite, value >= 0, value <= 100 else { return nil }
    return value
  }
}

public enum AccountFormatting {
  private static let isoFractional: ISO8601DateFormatter = {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    return formatter
  }()
  private static let isoPlain = ISO8601DateFormatter()

  private static func formatter(_ format: String) -> DateFormatter {
    let formatter = DateFormatter()
    formatter.dateFormat = format
    return formatter
  }

  private static let cachedSampleFormatter = formatter("MMM d, yyyy h:mm:ss a z")
  private static let resetSameDayFormatter = formatter("h:mm a")
  private static let resetFarDayFormatter = formatter("MMM d h:mm a")
  private static let resetWeekdayFormatter = formatter("EEE h:mm a")
  private static let expirationFormatter = formatter("MMM d, yyyy h:mm a")

  public static func iso8601(_ date: Date) -> String { isoPlain.string(from: date) }

  public static func cachedSample(status: String?, sampledAt: String?) -> String? {
    guard status == "cached" else { return nil }
    guard let sample = date(sampledAt) else { return "Cached · Sample time unavailable" }
    return "Cached · Sampled \(cachedSampleFormatter.string(from: sample))"
  }

  public static func date(_ iso: String?) -> Date? {
    guard let iso else { return nil }
    return isoFractional.date(from: iso) ?? isoPlain.date(from: iso)
  }

  public static func reset(_ iso: String?, now: Date = Date()) -> String {
    guard let date = date(iso) else { return "Reset time unavailable" }
    let daysAway = abs(date.timeIntervalSince(now)) / 86400
    let chosen = Calendar.current.isDate(date, inSameDayAs: now) ? resetSameDayFormatter
      : daysAway >= 7 ? resetFarDayFormatter : resetWeekdayFormatter
    let absolute = chosen.string(from: date)
    let seconds = date.timeIntervalSince(now)
    guard seconds > 0 else { return "Reset \(absolute)" }
    let minutes = Int(ceil(seconds / 60))
    let hours = minutes / 60
    let days = hours / 24
    let relative = days > 0 ? "\(days)d \(hours % 24)h" : hours > 0 ? "\(hours)h \(minutes % 60)m" : "\(minutes)m"
    return "Resets \(absolute) · \(relative)"
  }

  public static func expiration(_ iso: String?, prefix: String = "Expires") -> String {
    guard let date = date(iso) else { return "Expiration unavailable" }
    return "\(prefix) \(expirationFormatter.string(from: date))"
  }
}
