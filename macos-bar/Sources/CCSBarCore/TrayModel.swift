import Foundation


public enum QuotaPeriod: String, Sendable { case fiveHour, week, month, other }

public enum MeterSeverity: String, Sendable {
  case calm, warn, crit, over, unavailable

  public static func of(_ used: Double?) -> MeterSeverity {
    guard let used, used.isFinite else { return .unavailable }
    if used > 100 { return .over }
    if used >= 95 { return .crit }
    if used >= 80 { return .warn }
    return .calm
  }
}

extension AccountQuotaWindow {
  public var isMoney: Bool { ["balance", "extra_usage", "spend"].contains(kind ?? "rate_limit") }

  public var isRate: Bool { key != "session_reset_allowance" && !isMoney }

  public var isOff: Bool { enabled == false }

  public var isUnlimited: Bool { unlimited == true && !isOff }

  public var isUnlimitedMoney: Bool { isMoney && isUnlimited && !isApiCredits }

  public var meterUsedPercent: Double? { isOff ? nil : knownUsedPercent }

  private var knownUsedPercent: Double? {
    if let used = clampedUsedPercent { return used }
    if let remaining = clampedRemainingPercent { return 100 - remaining }
    return nil
  }

  public var isMeter: Bool { isRate && !isUnlimited }

  public var amountLine: String? {
    guard let used, used.isFinite, let limit, limit.isFinite, limit > 0 else { return nil }
    if limit == 100, (unit ?? "").isEmpty { return nil }
    return TrayFormat.usedOf(used, of: limit, unit: unit)
  }

  public var isFable: Bool { key == "seven_day_fable" }

  public var isApiCredits: Bool { key == "api_credits" }

  public var apiCreditsValue: String {
    if exhausted == true { return "Exhausted" }
    if enabled == false { return "Disabled" }
    if unlimited == true { return "Unlimited" }
    if let remaining, remaining.isFinite, remaining >= 0 {
      if let limit, limit.isFinite, limit > 0 {
        return "\(quantity(remaining)) of \(quantity(limit)) left"
      }
      return "\(quantity(remaining)) left"
    }
    if let used, used.isFinite, used >= 0 {
      if let limit, limit.isFinite, limit > 0 {
        return "\(quantity(used)) of \(quantity(limit)) used"
      }
      return "\(quantity(used)) used"
    }
    if let limit, limit.isFinite, limit >= 0 {
      return "Limit \(quantity(limit))"
    }
    return "Not reported"
  }

  public func apiCreditsSub(now: Date = TrayFormat.now) -> String? {
    var parts: [String] = []
    if let cached = AccountFormatting.cachedSample(status: status, sampledAt: sampledAt) { parts.append(cached) }
    if estimated == true { parts.append("Estimate") }
    let hasRemaining = remaining.map { $0.isFinite && $0 >= 0 } == true
    if hasRemaining, let used, used.isFinite, used > 0 { parts.append("\(quantity(used)) used") }
    if resetAt != nil { parts.append(TrayFormat.longReset(resetAt, now: now)) }
    if let expiresAt,
       AccountFormatting.date(expiresAt) != AccountFormatting.date(resetAt) {
      parts.append(AccountFormatting.expiration(expiresAt))
    }
    return parts.isEmpty ? nil : parts.joined(separator: " · ")
  }

  private func quantity(_ value: Double) -> String {
    TrayFormat.quantity(value, unit: unit)
  }

  private func isRolledUpPacks(_ provider: String) -> Bool {
    provider == "zai" && ["reset-packs-5h", "reset-packs-weekly"].contains(key)
  }

  private struct MoneyWords {
    let value: String
    var beside: [String] = []
  }

  private func known(_ number: Double?) -> Double? {
    number.flatMap { $0 == 0 || (1e-22...1e15).contains(abs($0)) ? $0 : nil }
  }

  private func countedWords(_ provider: String) -> MoneyWords? {
    let packs = isRolledUpPacks(provider) || (label.localizedCaseInsensitiveContains("pack") && limit != nil)
    guard packs || unit == "resets" else { return nil }
    let used = known(self.used), left = known(remaining), limit = known(self.limit)
    if packs {
      let whole = left.flatMap { rest in limit.map { "\(TrayFormat.decimal2(rest)) of \(quantity($0)) left" } }
      let restValue = left.map { "\(quantity($0)) left" }
      guard let value = whole ?? restValue else { return nil }
      let spent = used.flatMap { $0 > 0 ? $0 : nil }
      let beside = isRolledUpPacks(provider) ? (spent.map { ["\(TrayFormat.decimal2($0)) used"] } ?? []) : []
      return MoneyWords(value: value, beside: beside)
    }
    var counted: String?
    if let left {
      counted = "\(quantity(left)) left"
    } else if let used, let limit {
      counted = "\(TrayFormat.decimal2(used)) of \(quantity(limit)) used"
    } else if let used {
      counted = "\(quantity(used)) used"
    } else if let limit {
      counted = "Limit \(quantity(limit))"
    }
    guard let counted else { return nil }
    var beside: [String] = []
    if key != "session_reset_allowance", left != nil, let used, let limit {
      beside.append("\(TrayFormat.decimal2(used)) of \(quantity(limit)) used")
    }
    return MoneyWords(value: counted, beside: beside)
  }

  private func moneyWords() -> MoneyWords? {
    let used = known(self.used), left = known(remaining), limit = known(self.limit)
    let spent = used.flatMap { $0 > 0 ? $0 : nil }
    let verb = kind == "spend" ? "spent" : "used"
    let percentWords = unlimited == true ? nil : knownUsedPercent.map { "\(TrayFormat.percent($0)) used" }
    let percentBeside: String? = limit.map { $0 > 0 } == true ? nil : percentWords
    let leftWords = left.map { "\(quantity($0)) left" }
    if let left, let leftWords, kind == "balance" || (used == nil && percentWords == nil) {
      let whole = limit.flatMap { $0 > 0 ? "\(quantity(left)) of \(quantity($0)) left" : nil }
      return MoneyWords(value: whole ?? leftWords,
        beside: [spent.map { "\(quantity($0)) \(verb)" }, percentBeside].compactMap { $0 })
    }
    if let used {
      let whole = limit.map { kind == "extra_usage"
        ? "\(quantity(used)) \(verb) of \(quantity($0))"
        : "\(quantity(used)) of \(quantity($0)) \(verb)" }
      return MoneyWords(value: whole ?? "\(quantity(used)) \(verb)", beside: [leftWords, percentBeside].compactMap { $0 })
    }
    if let percentWords {
      return MoneyWords(value: limit.map { "\(percentWords) of \(quantity($0))" } ?? percentWords,
        beside: [leftWords].compactMap { $0 })
    }
    return limit.map { MoneyWords(value: "Limit \(quantity($0))") }
  }

  private var leadsWithOff: Bool { isOff && isMoney && kind != "balance" }

  public func amountValue(provider: String) -> String {
    if isApiCredits { return apiCreditsValue }
    if isUnlimited && !isMoney { return "Unlimited" }
    if leadsWithOff { return Self.offWord }
    return (countedWords(provider) ?? moneyWords())?.value ?? (isOff && isMoney ? Self.offWord : "Not reported")
  }

  public func amountSub(provider: String) -> String? {
    if isApiCredits { return apiCreditsSub() }
    var parts: [String] = []
    if let cached = AccountFormatting.cachedSample(status: status, sampledAt: sampledAt) { parts.append(cached) }
    if isUnlimitedMoney { parts.append("Unlimited") }
    if let words = countedWords(provider) ?? (isMoney ? moneyWords() : nil) {
      if leadsWithOff { parts.append(words.value) }
      parts += words.beside
      if isOff && !leadsWithOff { parts.append(Self.offWord) }
    }
    if isRolledUpPacks(provider) {
      if expiresAt != nil {
        parts.append(AccountFormatting.expiration(expiresAt, prefix: (remaining ?? 0) > 1 ? "Next expires" : "Expires"))
      }
      return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
    if key == "session_reset_allowance" {
      if !TrayFormat.nextAvailable(resetAt).isEmpty { parts.append(TrayFormat.nextAvailable(resetAt)) }
      if !clearsText.isEmpty { parts.append(clearsText) }
      return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
    if resetAt != nil { parts.append(TrayFormat.longReset(resetAt)) }
    if expiresAt != nil || (kind == "balance" && clearsText.isEmpty) { parts.append(AccountFormatting.expiration(expiresAt)) }
    if !clearsText.isEmpty { parts.append(clearsText) }
    if enabled == true && kind == "extra_usage" { parts.append("Extra usage enabled") }
    return parts.isEmpty ? nil : parts.joined(separator: " · ")
  }

  public func glanceText(provider: String) -> String? {
    guard isMoney, !isApiCredits else { return isUnlimited ? amountValue(provider: provider) : nil }
    let state = isOff ? Self.offWord : isUnlimited ? "Unlimited" : nil
    let shown = [(countedWords(provider) ?? moneyWords())?.value, state].compactMap { $0 }
    return shown.isEmpty ? "Not reported" : shown.joined(separator: " · ")
  }

  public var showsMoneyGlance: Bool {
    guard isMoney, !isApiCredits else { return false }
    return isOff || isUnlimitedMoney || (countedWords("") ?? moneyWords()) != nil
  }

  public static let offWord = "Disabled"

  public var weeklyScopedKey: String? {
    guard key.hasPrefix("seven_day_") else { return nil }
    let slug = String(key.dropFirst("seven_day_".count))
    return slug.isEmpty ? nil : slug
  }

  public var isWeeklyScoped: Bool { weeklyScopedKey != nil }

  public var isWeeklyScopedMeter: Bool { weeklyScopedKey != nil && !isFable }

  private static func wordsOf(_ value: String) -> [String] {
    value.replacingOccurrences(of: "_", with: " ")
      .replacingOccurrences(of: "-", with: " ")
      .split(whereSeparator: { $0.isWhitespace })
      .map(String.init)
      .filter { !$0.isEmpty }
  }

  private static func titleWord(_ word: String) -> String {
    guard !word.isEmpty else { return word }
    return word.prefix(1).uppercased() + word.dropFirst()
  }

  public var scopedModelLabel: String {
    let trimmed = label.trimmingCharacters(in: .whitespaces)
    if let match = trimmed.range(of: "^weekly\\s+(.+?)\\s+usage$", options: [.regularExpression, .caseInsensitive]) {
      let middle = String(trimmed[match].dropFirst(6).dropLast(6))
      let words = Self.wordsOf(middle).map(Self.titleWord)
      if !words.isEmpty { return words.joined(separator: " ") }
    }
    let slug = weeklyScopedKey ?? key
    let words = Self.wordsOf(slug).map(Self.titleWord)
    if !words.isEmpty { return words.joined(separator: " ") }
    let fallback = trimmed.isEmpty ? "Usage" : trimmed
    return fallback
  }

  public static func clearWord(_ target: String) -> String {
    if target == "five_hour" { return "session" }
    if target == "seven_day" { return "weekly" }
    if target == "seven_day_overage_included" { return "Fable included usage" }
    if target == "seven_day_fable" { return "" }
    if let slug = target.hasPrefix("seven_day_") ? String(target.dropFirst("seven_day_".count)) : nil,
      !slug.isEmpty {
      let words = Self.wordsOf(slug).map(Self.titleWord)
      return "\(words.joined(separator: " ")) weekly"
    }
    return Self.wordsOf(target).joined(separator: " ")
  }

  public var clearsText: String {
    let words = (clears ?? []).map(AccountQuotaWindow.clearWord).filter { !$0.isEmpty }
    return words.isEmpty ? "" : "refills \(words.joined(separator: " + "))"
  }

  public var period: QuotaPeriod {
    if windowMinutes == 300 { return .fiveHour }
    if windowMinutes == 10080 { return .week }
    let text = "\(key) \(label)".lowercased()
    if text.range(of: "five.?hour|5.?hour|\\b5h\\b|5 hours|rolling", options: .regularExpression) != nil { return .fiveHour }
    if text.range(of: "seven.?day|weekly|\\bweek\\b|7.?day", options: .regularExpression) != nil { return .week }
    if text.contains("month") { return .month }
    return .other
  }
}

public enum TrayReset {
  public static func pending(_ window: AccountQuotaWindow, accountSampledAt: String?, now: Date = TrayFormat.now) -> Date? {
    guard window.key != "session_reset_allowance", window.isMeter, window.enabled != false,
      let reset = AccountFormatting.date(window.resetAt) else { return nil }
    if window.resetPassed == true { return reset }
    guard reset <= now else { return nil }
    if let sampled = AccountFormatting.date(window.sampledAt ?? accountSampledAt), sampled >= reset { return nil }
    return reset
  }

  public static func when(_ reset: Date, now: Date = TrayFormat.now) -> String {
    Calendar.current.isDate(reset, inSameDayAs: now)
      ? reset.formatted(date: .omitted, time: .shortened)
      : reset.formatted(.dateTime.month(.abbreviated).day().hour().minute())
  }

  public static func at(_ reset: Date, now: Date = TrayFormat.now) -> String { "Reset at \(when(reset, now: now))" }

  public static func long(_ reset: Date) -> String {
    "Reset at \(reset.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day().hour().minute())) · new reading pending"
  }

  public static func forms(_ reset: Date, now: Date = TrayFormat.now) -> [String] {
    let time = when(reset, now: now)
    return ["Reset at \(time) · new reading pending", "Reset at \(time) · pending", "Reset \(time) · pending",
      "Reset at \(time)", "New reading pending", "Pending"]
  }
}

extension DashboardAccount {
  public func pendingReset(_ window: AccountQuotaWindow, now: Date = TrayFormat.now) -> Date? {
    TrayReset.pending(window, accountSampledAt: sampledAt, now: now)
  }

  public func amountLine(_ window: AccountQuotaWindow, now: Date = TrayFormat.now) -> String? {
    if let status = window.status, status != "ok", status != "cached" { return nil }
    if pendingReset(window, now: now) != nil { return nil }
    return window.amountLine
  }
}

extension AccountDashboard {
  public func pendingResetKeys(now: Date = TrayFormat.now) -> Set<String> {
    Set(accounts.flatMap { account in
      account.windows.filter { account.pendingReset($0, now: now) != nil }.map { "\(account.id)|\($0.key)" }
    })
  }
}

public enum FableCell: Sendable {
  case notApplicable
  case unavailable
  case notReported
  case window(AccountQuotaWindow)
  case notOnPlan
}

extension DashboardAccount {
  public var isMaxPlan: Bool {
    guard provider == "claude" else { return false }
    if planClass != nil { return planClass == "max" }
    let plan = (plan ?? "").lowercased().replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
    return plan.range(of: "(^|\\s)max(\\s*(5|20)x)?($|\\s)", options: .regularExpression) != nil
  }

  fileprivate var meterWindows: [AccountQuotaWindow] { visibleWindows.filter(\.isMeter) }

  public var fiveHourWindow: AccountQuotaWindow? {
    if provider == "codex" { return compactWindows.first { $0.key == "five_hour" } }
    if provider == "antigravity" { return poolWindow(fiveHour: true) }
    if provider == "claude" { return meterWindows.first { $0.key == "five_hour" } }
    return meterWindows.first { $0.key == "five_hour" }
      ?? meterWindows.first { !$0.isFable && !$0.isWeeklyScopedMeter && $0.period == .fiveHour }
  }

  public var weeklyWindow: AccountQuotaWindow? {
    if provider == "codex" { return compactWindows.first { $0.key == "seven_day" } }
    if provider == "antigravity" { return poolWindow(fiveHour: false) }
    if provider == "claude" { return meterWindows.first { $0.key == "seven_day" } }
    return meterWindows.first { $0.key == "seven_day" }
      ?? meterWindows.first { !$0.isFable && !$0.isWeeklyScopedMeter && $0.period == .week }
  }

  private func poolWindow(fiveHour: Bool) -> AccountQuotaWindow? {
    for key in TrayColumns.antigravityKeys(for: self) where key.hasSuffix(fiveHour ? "-5h" : "-weekly") {
      if let window = meterWindows.first(where: { $0.key == key }) { return window }
    }
    let period: QuotaPeriod = fiveHour ? .fiveHour : .week
    return meterWindows.first { !$0.isFable && !$0.isWeeklyScopedMeter && $0.period == period }
  }

  public var antigravityHeadlineWindow: AccountQuotaWindow? {
    for key in TrayColumns.antigravityKeys(for: self) {
      if let window = meterWindows.first(where: { $0.key == key }) { return window }
    }
    return meterWindows.first
  }

  public var reportedFableWindow: AccountQuotaWindow? {
    guard provider == "claude" else { return nil }
    return visibleWindows.first(where: \.isFable)
  }

  public var fableCell: FableCell {
    guard provider == "claude" else { return .notApplicable }
    if let window = reportedFableWindow { return .window(window) }
    let planName = plan?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
      .replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
    if planClass == "pro" || (planClass == nil && (planName == "pro" || planName == "claude pro")) {
      return .notOnPlan
    }
    guard isMaxPlan else { return .notApplicable }
    return status == "ok" || status == "cached" ? .notReported : .unavailable
  }

  public var glanceWindows: [AccountQuotaWindow] {
    let rates = visibleWindows.filter(\.isRate)
    let shown = rates.isEmpty ? visibleWindows.filter(\.showsMoneyGlance) : rates
    return Array(shown.prefix(3))
  }

  public var creditPacks: [AccountQuotaWindow] { visibleWindows.filter { $0.key.hasPrefix("addon-pack-") } }
}

public enum TrayColumns {
  public static func claudeShowsFable(_ accounts: [DashboardAccount]) -> Bool {
    accounts.contains { $0.isMaxPlan || $0.reportedFableWindow != nil }
  }

  public static let antigravityCLIPrefix = "cli-"

  public static func isAntigravityCLI(_ key: String) -> Bool { key.hasPrefix(antigravityCLIPrefix) }

  public static let antigravityKeys = ["cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly"]

  public static let agyKeys = antigravityKeys.map { String($0.dropFirst(antigravityCLIPrefix.count)) }

  static func antigravityKeys(for account: DashboardAccount) -> [String] {
    account.usesAgyQuota ? agyKeys + antigravityKeys : antigravityKeys
  }

  public struct AntigravityColumn: Sendable {
    public let key: String
    public let label: String
    public let legacyEligible: Bool
  }

  public static func antigravity(_ accounts: [DashboardAccount]) -> [(key: String, label: String)] {
    antigravityProjection(accounts).map { ($0.key, $0.label) }
  }

  public static func antigravityProjection(_ accounts: [DashboardAccount]) -> [AntigravityColumn] {
    let accounts = accounts.filter { $0.status != "no_quota" && $0.status != "needs_sign_in" }
    guard !accounts.isEmpty else { return [] }
    if accounts.allSatisfy(\.meterWindows.isEmpty)
      && accounts.contains(where: { $0.status == "error" || $0.status == "unavailable" }) {
      return agyKeys.map { AntigravityColumn(key: $0, label: antigravityLabel($0), legacyEligible: true) }
    }
    let legacy = accounts.filter { !$0.usesAgyQuota }
    let legacyColumns = antigravityColumns(legacy, agy: false, legacyKeys: [])
    guard accounts.contains(where: \.usesAgyQuota) else { return legacyColumns }
    return antigravityColumns(accounts, agy: true, legacyKeys: Set(legacyColumns.map(\.key)))
  }

  private static func antigravityColumns(_ accounts: [DashboardAccount], agy: Bool,
    legacyKeys: Set<String>) -> [AntigravityColumn] {
    let markedMeters = accounts.filter(\.usesAgyQuota).flatMap(\.meterWindows)
    let legacyMeters = accounts.filter { !$0.usesAgyQuota }.flatMap(\.meterWindows)
    let keys = Set((markedMeters + legacyMeters).map(\.key))
    let hasLegacy = antigravityKeys.contains { keys.contains($0) }
    let canonical = agy ? agyKeys.filter { hasLegacy || keys.contains($0) }
      : (hasLegacy ? antigravityKeys : [])
    var columns = canonical.map { AntigravityColumn(key: $0, label: antigravityLabel($0), legacyEligible: true) }
    var included = Set(canonical)
    if agy { included.formUnion(canonical.map { antigravityCLIPrefix + $0 }) }
    for (meters, marked) in [(markedMeters, true), (legacyMeters, false)] {
      for window in meters {
        if agy && !marked && !legacyKeys.contains(window.key) { continue }
        guard included.insert(window.key).inserted else { continue }
        let label = window.label.isEmpty ? "Usage" : window.label
        columns.append(AntigravityColumn(key: window.key, label: label, legacyEligible: !agy || legacyKeys.contains(window.key)))
      }
    }
    return columns
  }

  public static func antigravityLabel(_ key: String) -> String {
    switch key {
    case "gemini-5h": return "Gemini 5hr"
    case "gemini-weekly": return "Gemini wk"
    case "3p-5h": return "Claude GPT 5hr"
    case "3p-weekly": return "Claude GPT wk"
    case "cli-gemini-5h": return "T3 Gemini 5hr"
    case "cli-gemini-weekly": return "T3 Gemini wk"
    case "cli-3p-5h": return "T3 Claude GPT 5hr"
    case "cli-3p-weekly": return "T3 Claude GPT wk"
    default: return key
    }
  }

  public static func fullLabel(provider: String, _ window: AccountQuotaWindow) -> String {
    if window.isFable { return window.label.isEmpty ? "Weekly Fable usage" : window.label }
    if window.isWeeklyScoped { return window.scopedModelLabel }
    if provider == "codex" { return ["week": "Weekly", "5h": "5-hour"][window.label] ?? window.label }
    if provider == "claude" { return ["Five-hour usage": "5-hour usage"][window.label] ?? window.label }
    if provider == "antigravity", isAntigravityCLI(window.key), window.label.hasSuffix(antigravityCLIWhere) {
      return String(window.label.dropLast(antigravityCLIWhere.count))
    }
    return window.label.isEmpty ? "Usage" : window.label
  }

  public static let antigravityCLIWhere = " · In T3 (Antigravity CLI)"

  public static func detailsMeterOrder(provider: String, _ windows: [AccountQuotaWindow]) -> [AccountQuotaWindow] {
    guard provider == "antigravity" else { return windows }
    let order = agyKeys + antigravityKeys
    return windows.enumerated()
      .sorted { left, right in
        let leftRank = order.firstIndex(of: left.element.key) ?? order.count
        let rightRank = order.firstIndex(of: right.element.key) ?? order.count
        return leftRank == rightRank ? left.offset < right.offset : leftRank < rightRank
      }
      .map(\.element)
  }

  public static func labelParts(_ label: String) -> (title: String, subtitle: String)? {
    guard let separator = label.range(of: " · ") else { return nil }
    let title = String(label[..<separator.lowerBound]).trimmingCharacters(in: .whitespaces)
    let subtitle = String(label[separator.upperBound...]).trimmingCharacters(in: .whitespaces)
    guard !title.isEmpty, !subtitle.isEmpty else { return nil }
    return (title, subtitle)
  }

  public static func shortLabel(provider: String, _ window: AccountQuotaWindow) -> String {
    if window.isFable { return "Fable" }
    if window.isWeeklyScoped { return window.scopedModelLabel }
    let periodLabel: String? = [.fiveHour: "5-hour", .week: "Weekly", .month: "Monthly"][window.period]
    switch provider {
    case "antigravity":
      if antigravityKeys.contains(window.key) || agyKeys.contains(window.key) { return antigravityLabel(window.key) }
      if isAntigravityCLI(window.key), let pool = labelParts(window.label)?.title.split(separator: " ").last,
        let periodLabel {
        return "\(pool) \(periodLabel.lowercased())"
      }
      return periodLabel ?? window.label
    case "cursor":
      return ["plan-reported": "Included", "autoPercentUsed": "Cursor models", "apiPercentUsed": "Other models"][window.key] ?? window.label
    case "zai":
      return ["usage-1": "5-hour tokens", "usage-2": "Weekly tokens", "usage-3": "Monthly requests"][window.key] ?? window.label
    case "opencode-go" where window.key.lowercased().hasPrefix("console"):
      return "Console " + (periodLabel ?? window.label).lowercased()
    case "mistral":
      return window.label
    default:
      return periodLabel ?? window.label
    }
  }
}

public enum AntigravityMissingCell: Sendable, Equatable {
  case blank
  case notReported
  case unavailable

  public var text: String {
    switch self {
    case .blank: return ""
    case .notReported: return "Not reported"
    case .unavailable: return "Unavailable"
    }
  }

  public var help: String {
    switch self {
    case .blank:
      return ""
    case .notReported:
      return "Google reports no such quota for this account."
    case .unavailable:
      return "Unavailable: no reading was reported, which is not the same as zero."
    }
  }
}

public enum AntigravityCell: Sendable {
  case blank
  case reading(AccountQuotaWindow)
  case missing(AntigravityMissingCell)
}

extension DashboardAccount {
  public func antigravityCell(_ columnKey: String, legacyEligible: Bool) -> AntigravityCell {
    if status == "no_quota" { return .blank }
    let answered = status == "ok" || status == "cached"
    if answered && !usesAgyQuota && !legacyEligible { return .blank }
    if let window = antigravityWindow(for: columnKey) { return .reading(window) }
    return answered && usesAgyQuota ? .blank : .missing(antigravityMissingCell(columnKey))
  }

  public static let antigravitySignInLine = "No readings until the supervised CLI login finishes"

  public func antigravityWindow(for columnKey: String) -> AccountQuotaWindow? {
    let meters = visibleWindows.filter(\.isMeter)
    return meters.first { $0.key == columnKey }
      ?? (TrayColumns.agyKeys.contains(columnKey)
        ? meters.first { $0.key == TrayColumns.antigravityCLIPrefix + columnKey } : nil)
  }

  public func antigravityMissingCell(_ columnKey: String) -> AntigravityMissingCell {
    if provider == "antigravity", status == "no_quota" { return .blank }
    if !TrayColumns.antigravityKeys.contains(columnKey), !TrayColumns.agyKeys.contains(columnKey),
      status == "ok", antigravityCLILive {
      return .notReported
    }
    return .unavailable
  }

  public var antigravityCLILive: Bool {
    visibleWindows.contains { window in
      window.isMeter && TrayColumns.isAntigravityCLI(window.key) && window.cached != true
        && !["unavailable", "cached"].contains(window.status ?? "")
    }
  }

  public var antigravityCLINotice: String? {
    guard provider == "antigravity", !usesAgyQuota, status != "needs_sign_in" else { return nil }
    let cli = windows.filter { $0.isMeter && TrayColumns.isAntigravityCLI($0.key) }
    if cli.contains(where: { $0.status == "unavailable" }) && !antigravityCLILive {
      return "T3 (Antigravity CLI) quota could not be read this time, so its pools show Unavailable."
    }
    if cli.isEmpty && windows.contains(where: { $0.isMeter }) {
      return "This dashboard does not report T3 (Antigravity CLI) quota yet. "
        + "The Antigravity app's quota is in the dashboard's Details."
    }
    return nil
  }

}

public struct TrayStatusSummary: Sendable, Equatable {
  public let reporting: Int
  public let providers: Int
  public let allCached: Bool

  public init(dashboard: AccountDashboard) {
    let groups = Dictionary(grouping: dashboard.visibleAccounts, by: \.provider)
    providers = groups.count
    reporting = groups.values.filter { $0.contains { ["ok", "cached"].contains($0.status) } }.count
    allCached = !dashboard.visibleAccounts.contains { $0.status == "ok" }
  }
}

public enum MenuBarMode: String, CaseIterable, Sendable { case remaining = "left", used = "used" }

public struct MenuBarReading: Sendable, Equatable {
  public let value: Double
  public let text: String
  public let accountName: String
  public let detail: String
  public static let nothingProvider = "none"

  public static func providerName(_ provider: String) -> String {
    [
      "claude": "Claude", "codex": "Codex", "antigravity": "Antigravity", "cursor": "Cursor", "muse": "Muse Code",
      "kimi-code": "Kimi Code", "qwen": "Qwen Token Plan", "zai": "Z.ai Coding Plan", "opencode-go": "OpenCode Go",
      "mistral": "Mistral Vibe",
    ][provider] ?? provider
  }

  public static func make(dashboard: AccountDashboard?, provider: String, mode: MenuBarMode,
    claudeAccountID: String? = nil) -> MenuBarReading? {
    guard provider != nothingProvider,
      let pick = pickAccount(dashboard: dashboard, provider: provider, claudeAccountID: claudeAccountID) else { return nil }
    let account = pick.account
    let window: AccountQuotaWindow?
    if provider == "antigravity" {
      window = account.antigravityHeadlineWindow
    } else {
      let fiveHour = account.fiveHourWindow
      window = fiveHour ?? account.weeklyWindow
    }
    guard let window else { return nil }
    guard account.pendingReset(window) == nil, let used = window.meterUsedPercent else { return nil }
    let value = mode == .used ? used : max(0, 100 - used)
    let text = TrayFormat.percent(value)
    let who = account.identity
    let span: String?
    if provider == "antigravity" {
      span = window.period == .fiveHour ? "5-hour" : window.period == .week ? "Weekly" : nil
    } else {
      span = window.key == account.fiveHourWindow?.key ? "5-hour" : "Weekly"
    }
    let cadence = span.map { "\($0) " } ?? ""
    return MenuBarReading(value: value, text: text, accountName: who,
      detail: "\(providerName(provider)) · \(who) · \(cadence)\(mode == .used ? "used" : "remaining")")
  }

  public static func pickAccount(dashboard: AccountDashboard?, provider: String,
    claudeAccountID: String? = nil) -> (accounts: [DashboardAccount], account: DashboardAccount)? {
    guard let dashboard else { return nil }
    let accounts = dashboard.visibleAccounts.filter { $0.provider == provider }
    let account: DashboardAccount?
    switch provider {
    case "claude":
      account = claudeAccountID.flatMap { id in accounts.first { $0.id == id } } ?? accounts.first
    case "codex", "antigravity":
      account = accounts.first { $0.isActive }
    default:
      account = accounts.first
    }
    guard let account else { return nil }
    return (accounts, account)
  }

  public static let showHelp = "Choose which provider's usage number appears in the menu bar."

  public static func showHelp(for reading: MenuBarReading?) -> String {
    guard let reading else { return "\(showHelp) Now showing the logo only." }
    return "\(showHelp) Now showing \(reading.accountName)."
  }

  public static func showHelp(dashboard: AccountDashboard?, provider: String, mode: MenuBarMode,
    claudeAccountID: String? = nil) -> String {
    showHelp(for: make(dashboard: dashboard, provider: provider, mode: mode, claudeAccountID: claudeAccountID))
  }

  public static let claudeAccountHelp = "Choose which Claude account the menu bar number comes from."

  public static let valueHelpHidden = "Whether the menu bar would show Used or Remaining."

  public static func valueHelp(dashboard: AccountDashboard?, provider: String, mode: MenuBarMode,
    claudeAccountID: String? = nil) -> String {
    valueHelp(for: make(dashboard: dashboard, provider: provider, mode: mode, claudeAccountID: claudeAccountID))
  }

  public static func valueHelp(for reading: MenuBarReading?) -> String {
    guard let reading else { return valueHelpHidden }
    return "Whether the menu bar shows Used or Remaining for \(reading.accountName)."
  }
}

public enum TrayFormat {
  nonisolated(unsafe) public static var referenceNow: Date?
  public static var now: Date { referenceNow ?? Date() }

  public static func usd(_ value: Double) -> String {
    let negative = value.sign == .minus
    if !value.isFinite { return (negative ? "-" : "") + (value.isNaN ? "$NaN" : "$∞") }
    let (int, fraction) = roundedDigits(abs(value), places: 2)
    let cents = fraction + String(repeating: "0", count: max(0, 2 - fraction.count))
    return (negative ? "-" : "") + "$" + grouped(int) + "." + cents
  }

  private static func roundedDigits(_ value: Double, places: Int) -> (String, String) {
    let (int, fraction) = shortestDigits(value)
    return roundedDigits(int, fraction, places: places)
  }

  private static func roundedDigits(_ int: String, _ fraction: String, places: Int) -> (String, String) {
    guard fraction.count > places else { return (int, fraction) }
    let point = fraction.index(fraction.startIndex, offsetBy: places)
    var digits = Array(int) + Array(fraction[..<point])
    if fraction[point] >= "5" {
      var index = digits.count
      while true {
        if index == 0 { digits.insert("1", at: 0); break }
        index -= 1
        if digits[index] == "9" { digits[index] = "0"; continue }
        digits[index] = Character(String(Int(String(digits[index]))! + 1))
        break
      }
    }
    let text = String(digits)
    let cut = text.count - places
    let head = String(text[..<text.index(text.startIndex, offsetBy: cut)]).drop(while: { $0 == "0" })
    let tail = String(text[text.index(text.startIndex, offsetBy: cut)...])
    return (head.isEmpty ? "0" : String(head), tail)
  }

  private static func shortestDigits(_ value: Double) -> (String, String) {
    let text = "\(value)"
    var mantissa = text
    var exponent = 0
    if let marker = text.firstIndex(where: { $0 == "e" || $0 == "E" }) {
      mantissa = String(text[..<marker])
      exponent = Int(text[text.index(after: marker)...]) ?? 0
    }
    var whole = mantissa, fraction = ""
    if let point = mantissa.firstIndex(of: ".") {
      whole = String(mantissa[..<point])
      fraction = String(mantissa[mantissa.index(after: point)...])
    }
    let digits = Array(whole + fraction)
    let places = whole.count + exponent
    if places <= 0 {
      return ("0", String(repeating: "0", count: -places) + String(digits))
    }
    if places >= digits.count {
      return (String(digits) + String(repeating: "0", count: places - digits.count), "")
    }
    return (String(digits[..<places]), String(digits[places...]))
  }

  private static func grouped(_ int: String, from digits: Int = 1) -> String {
    if int.count < 3 + digits { return int }
    var out = ""
    for (index, digit) in int.enumerated() {
      if index > 0 && (int.count - index) % 3 == 0 { out += "," }
      out.append(digit)
    }
    return out
  }

  public static func compact(_ value: Double) -> String {
    let negative = value.sign == .minus
    if !value.isFinite { return (negative ? "-" : "") + (value.isNaN ? "NaN" : "∞") }
    let (start, startFraction) = shortestDigits(abs(value))
    let magnitude = magnitude(start, startFraction)
    var multiplier = multiplierFor(magnitude)
    var (int, fraction) = shifted(start, startFraction, by: multiplier)
    (int, fraction) = roundedDigits(int, fraction, places: 2)
    let zero = int == "0" && fraction.allSatisfy { $0 == "0" }
    if !zero && int.count - 1 != magnitude - multiplier {
      let next = multiplierFor(magnitude + 1)
      if next != multiplier {
        (int, fraction) = shifted(int, fraction, by: next - multiplier)
        (int, fraction) = roundedDigits(int, fraction, places: 2)
        multiplier = next
      }
    }
    var part = fraction
    while part.hasSuffix("0") { part.removeLast() }
    return (negative ? "-" : "") + grouped(int, from: 2) + (part.isEmpty ? "" : "." + part) + suffix(multiplier)
  }

  public static func decimal2(_ value: Double) -> String {
    let negative = value.sign == .minus
    if !value.isFinite { return (negative ? "-" : "") + (value.isNaN ? "NaN" : "∞") }
    let (int, fraction) = roundedDigits(abs(value), places: 2)
    var part = fraction
    while part.hasSuffix("0") { part.removeLast() }
    return (negative ? "-" : "") + grouped(int) + (part.isEmpty ? "" : "." + part)
  }

  private static func magnitude(_ int: String, _ fraction: String) -> Int {
    if int != "0" { return int.count - 1 }
    guard let first = fraction.firstIndex(where: { $0 != "0" }) else { return 0 }
    return -(fraction.distance(from: fraction.startIndex, to: first)) - 1
  }

  private static func multiplierFor(_ magnitude: Int) -> Int {
    switch magnitude {
    case ...2: return 0
    case 3...5: return 3
    case 6...8: return 6
    case 9...11: return 9
    default: return 12
    }
  }

  private static func suffix(_ multiplier: Int) -> String {
    switch multiplier {
    case 3: return "K"
    case 6: return "M"
    case 9: return "B"
    case 12: return "T"
    default: return ""
    }
  }

  private static func shifted(_ int: String, _ fraction: String, by places: Int) -> (String, String) {
    var whole = int
    if whole.count <= places { whole = String(repeating: "0", count: places - whole.count + 1) + whole }
    let cut = whole.count - places
    let point = whole.index(whole.startIndex, offsetBy: cut)
    let head = String(whole[..<point]).drop(while: { $0 == "0" })
    return (head.isEmpty ? "0" : String(head), String(whole[point...]) + fraction)
  }

  public static func quantity(_ value: Double, unit: String?) -> String {
    if unit?.caseInsensitiveCompare("USD") == .orderedSame { return usd(value) }
    let word = unit.map { value == 1 && $0.count > 2 && $0.hasSuffix("s") ? String($0.dropLast()) : $0 }
    return decimal2(value) + (word.map { " \($0)" } ?? "")
  }

  public static func percent(_ value: Double) -> String {
    decimal2(value) + "%"
  }

  public static func counting(_ value: Double, to target: Double) -> String {
    let places = places(in: percent(target))
    return padded(percent(roundedToPlaces(value, places: places)), toWidth: places)
  }

  public static func packButtonWords(count: Int, withCredit: Int) -> String {
    quantity(Double(count), unit: "packs") + " · \(withCredit) with credit"
  }

  public static func packUsedWords(used: Double, limit: Double, unit: String?) -> String {
    decimal2(used) + " " + (unit ?? "") + " of " + decimal2(limit) + " " + (unit ?? "") + " used"
  }

  public static func packAmountWords(remaining: Double?, used: Double?, limit: Double?, unit: String?) -> String {
    if let remaining { return decimal2(remaining) + " " + (unit ?? "") + " remaining" }
    if let used, let limit { return packUsedWords(used: used, limit: limit, unit: unit) }
    if let limit { return quantity(limit, unit: unit) + " total" }
    if let used { return quantity(used, unit: unit) + " used" }
    return "Amount not supplied"
  }

  private static func padded(_ words: String, toWidth width: Int) -> String {
    guard width > 0, words.hasSuffix("%") else { return words }
    let have = places(in: String(words.dropLast()))
    guard have < width else { return words }
    var padded = words
    let at = padded.index(padded.endIndex, offsetBy: -1)
    padded.insert(contentsOf: (have == 0 ? "." : "") + String(repeating: "0", count: width - have), at: at)
    return padded
  }

  public static func places(in words: String) -> Int {
    guard let dot = words.firstIndex(of: ".") else { return 0 }
    var places = 0
    for character in words[words.index(after: dot)...] {
      guard character.isNumber else { break }
      places += 1
    }
    return places
  }

  private static func roundedToPlaces(_ value: Double, places: Int) -> Double {
    if !value.isFinite {
      return value
    }
    let (whole, fraction) = roundedDigits(abs(value), places: places)
    let text = fraction.isEmpty ? whole : whole + "." + fraction
    let magnitude = Double(text) ?? abs(value)
    return value.sign == .minus ? -magnitude : magnitude
  }

  public static func usedOf(_ used: Double, of limit: Double, unit: String?) -> String {
    let shown = abs(limit) >= 1_000_000 ? compact(limit) : decimal2(limit)
    return compact(used) + " of " + shown + (unit.map { " \($0)" } ?? "")
  }

  public static func duration(_ seconds: TimeInterval) -> String {
    let total = max(0, seconds)
    let minutes = Int(total / 60), hours = minutes / 60, days = hours / 24
    if days >= 1 { return "\(days)d \(hours % 24)h" }
    if hours >= 1 { return "\(hours)h \(minutes % 60)m" }
    if minutes >= 1 { return "\(minutes)m" }
    return "\(max(1, Int(total)))s"
  }

  public static func relative(_ date: Date?, now: Date = TrayFormat.now) -> String {
    guard let date else { return "time unavailable" }
    let elapsed = now.timeIntervalSince(date)
    return elapsed < 10 ? "just now" : "\(duration(elapsed)) ago"
  }

  public static func shortReset(_ iso: String?, now: Date = TrayFormat.now) -> String? {
    guard let date = AccountFormatting.date(iso) else { return nil }
    let remaining = date.timeIntervalSince(now)
    if remaining <= 0 { return "due" }
    if remaining < 86_400 { return date.formatted(date: .omitted, time: .shortened) }
    return duration(remaining)
  }

  public static func shortestReset(_ iso: String?, now: Date = TrayFormat.now) -> String? {
    guard let date = AccountFormatting.date(iso) else { return nil }
    let remaining = date.timeIntervalSince(now)
    if remaining <= 0 { return "due" }
    return duration(remaining).split(separator: " ").first.map(String.init)
  }

  public static func longReset(_ iso: String?, now: Date = TrayFormat.now) -> String {
    guard let date = AccountFormatting.date(iso) else { return "No reset reported" }
    let remaining = date.timeIntervalSince(now)
    let stamp = date.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day().hour().minute())
    return "Resets \(stamp) · \(remaining <= 0 ? "due" : duration(remaining))"
  }

  public static func nextAvailable(_ iso: String?) -> String {
    guard let date = AccountFormatting.date(iso) else { return "" }
    return "Next available \(date.formatted(.dateTime.month(.abbreviated).day().hour().minute()))"
  }

  public static func isSoon(_ iso: String?, now: Date = TrayFormat.now) -> Bool {
    guard let date = AccountFormatting.date(iso) else { return false }
    return date.timeIntervalSince(now) < 7200
  }

  public static func planLabel(_ plan: String?, provider: String) -> String {
    guard provider != "antigravity", let plan, !plan.isEmpty else { return "" }
    if provider == "cursor" {
      return [
        "plus": "X Plus", "premium": "X Premium", "super": "X Super", "unified_ultra": "X Ultra",
        "free": "Free", "pro": "Pro", "pro_plus": "Pro+", "ultra": "Cursor Ultra",
        "team": "Team", "enterprise": "Enterprise",
      ][plan] ?? plan
    }
    return plan.count <= 5 ? plan.prefix(1).uppercased() + plan.dropFirst() : plan
  }

  public static func platformName(_ platform: String) -> String {
    ["mac": "Mac", "windows": "Windows", "ubuntu": "Ubuntu", "linux": "Linux"][platform]
      ?? (platform.isEmpty ? "Unknown" : platform.prefix(1).uppercased() + platform.dropFirst())
  }

  public static func statusWord(_ status: String) -> String {
    ["ok": "Live", "cached": "Cached", "needs_sign_in": "Sign-in needed", "error": "Refresh failed",
     "no_quota": "No quota"][status] ?? "Unavailable"
  }
}

public enum TrayMotion {
  public static let valueCurve = (x1: 0.2, y1: 0.8, x2: 0.2, y2: 1.0)
  public static let meterDuration = 0.9
  public static let platterDuration = 0.44
  public static let checkDuration = 0.38
  public static let settingsDuration = 0.34
  public static let firstOpenStagger = 0.026
  public static let laterOpenStagger = 0.007

  public static func progress(_ t: Double) -> Double {
    let c = valueCurve
    func bezier(_ s: Double, _ p1: Double, _ p2: Double) -> Double {
      let u = 1 - s
      return 3 * u * u * s * p1 + 3 * u * s * s * p2 + s * s * s
    }
    let target = min(1, max(0, t))
    var low = 0.0, high = 1.0
    for _ in 0..<40 {
      let mid = (low + high) / 2
      if bezier(mid, c.x1, c.x2) < target { low = mid } else { high = mid }
    }
    return bezier((low + high) / 2, c.y1, c.y2)
  }

  public static func fillFraction(_ used: Double?) -> Double {
    guard let used, used.isFinite else { return 0 }
    return min(100, max(0, used)) / 100
  }
}
