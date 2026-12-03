import Foundation

// Presentation rules for the tray panel, kept free of SwiftUI so the check harness can exercise them.
// They follow the approved tray concept (redesign-concepts-20261001/trays): the same visibility rules as
// the dashboard, no invented usage, at most two decimals, and value motion that never overshoots.

public enum QuotaPeriod: String, Sendable { case fiveHour, week, month, other }

public enum MeterSeverity: String, Sendable {
  case calm, warn, crit, over, unavailable

  /// Calm below 80 % used, warning from 80, critical from 95, over above 100.
  public static func of(_ used: Double?) -> MeterSeverity {
    guard let used, used.isFinite else { return .unavailable }
    if used > 100 { return .over }
    if used >= 95 { return .crit }
    if used >= 80 { return .warn }
    return .calm
  }
}

extension AccountQuotaWindow {
  /// Percent used as reported, or the exact complement of a reported remaining percent. Nil when the
  /// provider reported neither: a missing reading is unavailable, never zero.
  public var meterUsedPercent: Double? {
    if let used = clampedUsedPercent { return used }
    if let remaining = clampedRemainingPercent { return 100 - remaining }
    return nil
  }

  /// Balances, extra usage and spend are amounts, not meters. The session reset allowance is an amount even if
  /// its legacy `kind` were absent.
  public var isMeter: Bool { key != "session_reset_allowance" && !["balance", "extra_usage", "spend"].contains(kind ?? "rate_limit") }

  /// Global Fable is the exact `seven_day_fable` window only. Surface windows `seven_day_fable_*`
  /// are ordinary scoped meters, never the Fable cell (substring "fable" must not misclassify them).
  public var isFable: Bool { key == "seven_day_fable" }

  /// Weekly-scoped meter slug: `seven_day_opus` -> `opus`, `seven_day_fable_monthly` -> `fable_monthly`, nil else.
  /// The exact `seven_day_fable` also yields `fable`, but callers handle isFable before scoped handling.
  public var weeklyScopedKey: String? {
    guard key.hasPrefix("seven_day_") else { return nil }
    let slug = String(key.dropFirst("seven_day_".count))
    return slug.isEmpty ? nil : slug
  }

  /// Weekly-scoped (model-family) meter, including the exact Fable window; callers check isFable first.
  public var isWeeklyScoped: Bool { weeklyScopedKey != nil }

  /// Scoped meter excluding the exact global Fable, for borrowed-window guards.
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

  /// The short model name of a scoped window, label-derived like the dashboard's `scopedModelLabel`:
  /// "Weekly Opus usage" -> "Opus", surface suffix preserved; else from the key slug.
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

  /// Dashboard clear-word mapping for refill targets; `seven_day_fable` never refills Fable itself.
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

  /// "refills session + weekly", "" without valid `clears`.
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

/// F6: once a window's reset has passed, a reading sampled before it no longer describes the window. The tray then
/// shows "Reset at <time> · new reading pending" with no number and no fill, never 0%.
public enum TrayReset {
  /// The reset time when `resetAt` is in the past and the reading was sampled before it (the window's own
  /// `sampledAt`, else the account's), or when its sample time is unknown. Nil when the reading stands. Amounts,
  /// unlimited and disabled windows are left alone. The session reset allowance is an amount ("Next available"),
  /// never a passed-reset meter.
  /// The dashboard's own `resetPassed: true` counts as well, so a Mac clock running behind the server never shows a
  /// reading the dashboard has already marked as from before its reset.
  public static func pending(_ window: AccountQuotaWindow, accountSampledAt: String?, now: Date = TrayFormat.now) -> Date? {
    guard window.key != "session_reset_allowance", window.isMeter, window.unlimited != true, window.enabled != false,
      let reset = AccountFormatting.date(window.resetAt) else { return nil }
    if window.resetPassed == true { return reset }
    guard reset <= now else { return nil }
    if let sampled = AccountFormatting.date(window.sampledAt ?? accountSampledAt), sampled >= reset { return nil }
    return reset
  }

  /// "10:15 AM" today, "Oct 1, 11:00 PM" on another day.
  public static func when(_ reset: Date, now: Date = TrayFormat.now) -> String {
    Calendar.current.isDate(reset, inSameDayAs: now)
      ? reset.formatted(date: .omitted, time: .shortened)
      : reset.formatted(.dateTime.month(.abbreviated).day().hour().minute())
  }

  /// "Reset at 10:15 AM".
  public static func at(_ reset: Date, now: Date = TrayFormat.now) -> String { "Reset at \(when(reset, now: now))" }

  /// Details and tooltips: "Reset at Thu, Oct 1, 10:15 AM · new reading pending".
  public static func long(_ reset: Date) -> String {
    "Reset at \(reset.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day().hour().minute())) · new reading pending"
  }

  /// Compact cells, longest first: the whole sentence, then shorter forms for a narrow cell. The tooltip always has
  /// the whole sentence.
  public static func forms(_ reset: Date, now: Date = TrayFormat.now) -> [String] {
    let time = when(reset, now: now)
    return ["Reset at \(time) · new reading pending", "Reset at \(time) · pending", "Reset \(time) · pending",
      "Reset at \(time)", "New reading pending", "Pending"]
  }
}

extension DashboardAccount {
  /// F6 for one of this account's windows (see `TrayReset.pending`).
  public func pendingReset(_ window: AccountQuotaWindow, now: Date = TrayFormat.now) -> Date? {
    TrayReset.pending(window, accountSampledAt: sampledAt, now: now)
  }
}

extension AccountDashboard {
  /// Every window now shown as "new reading pending", so a timer can tell when one flips.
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
    // Max is a Claude entitlement class: neither the class nor the name
    // fallback applies to another provider's row, exactly like the web
    // and Windows gates, so no caller has to scope it.
    guard provider == "claude" else { return false }
    if planClass != nil { return planClass == "max" }
    let plan = (plan ?? "").lowercased().replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
    return plan.range(of: "(^|\\s)max(\\s*(5|20)x)?($|\\s)", options: .regularExpression) != nil
  }

  private var meterWindows: [AccountQuotaWindow] { visibleWindows.filter(\.isMeter) }

  /// The 5-hour column: Claude returns the exact `five_hour` window or nil; never borrows a
  /// weekly-scoped meter via period inference. Codex returns its compact exact core; Antigravity its pool.
  public var fiveHourWindow: AccountQuotaWindow? {
    if provider == "codex" { return compactWindows.first { $0.key == "five_hour" } }
    if provider == "antigravity" { return poolWindow(fiveHour: true) }
    if provider == "claude" { return meterWindows.first { $0.key == "five_hour" } }
    return meterWindows.first { $0.key == "five_hour" }
      ?? meterWindows.first { !$0.isFable && !$0.isWeeklyScopedMeter && $0.period == .fiveHour }
  }

  /// The weekly column: Claude returns the exact `seven_day` window or nil; never borrows a scoped meter.
  public var weeklyWindow: AccountQuotaWindow? {
    if provider == "codex" { return compactWindows.first { $0.key == "seven_day" } }
    if provider == "antigravity" { return poolWindow(fiveHour: false) }
    if provider == "claude" { return meterWindows.first { $0.key == "seven_day" } }
    return meterWindows.first { $0.key == "seven_day" }
      ?? meterWindows.first { !$0.isFable && !$0.isWeeklyScopedMeter && $0.period == .week }
  }

  /// Antigravity's headline window for the menu bar and the compact row, by the spec's pool
  /// order (Gemini before Claude/GPT) instead of the reported order. Only T3's CLI pools are
  /// tray windows (`visibleWindows`), so the app's numbers never stand in for T3's. The provider moved its
  /// Gemini windows to the end of the sample when the per-model read began deriving them,
  /// and a first-5h-meter pick silently switched the menu bar to another pool's number.
  private func poolWindow(fiveHour: Bool) -> AccountQuotaWindow? {
    for key in TrayColumns.antigravityKeys where key.hasSuffix(fiveHour ? "-5h" : "-weekly") {
      if let window = meterWindows.first(where: { $0.key == key }) { return window }
    }
    let period: QuotaPeriod = fiveHour ? .fiveHour : .week
    return meterWindows.first { !$0.isFable && !$0.isWeeklyScopedMeter && $0.period == period }
  }

  /// The menu-bar headline window: the spec's pool order across both periods
  /// (Gemini 5-hour, Gemini weekly, Claude/GPT 5-hour, Claude/GPT weekly), then
  /// the first other meter. Not "any 5-hour before any weekly" — that let a
  /// Claude/GPT 5-hour window outrank the higher-ranked Gemini pool on a plan
  /// whose Gemini quota is weekly only.
  public var antigravityHeadlineWindow: AccountQuotaWindow? {
    for key in TrayColumns.antigravityKeys {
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

  /// Up to three meters for a one-row provider (Cursor, Muse Code, Kimi Code, Qwen, Z.ai, OpenCode Go).
  public var glanceMeters: [AccountQuotaWindow] { Array(meterWindows.prefix(3)) }

  /// Qwen add-on credit packs, listed one by one; credit is never summed across packs.
  public var creditPacks: [AccountQuotaWindow] { visibleWindows.filter { $0.key.hasPrefix("addon-pack-") } }
}

public enum TrayColumns {
  public static func claudeShowsFable(_ accounts: [DashboardAccount]) -> Bool {
    accounts.contains { $0.isMaxPlan || $0.reportedFableWindow != nil }
  }

  /// Google keeps two Antigravity quota services. The dashboard sends the one the Antigravity CLI in T3 spends as
  /// `cli-<bucket>` ("... · In T3 (Antigravity CLI)") and the Antigravity app's under the old keys. The tray shows
  /// T3's only (owner decision, 2026-11-20); the app's numbers are in the dashboard's Details.
  public static let antigravityCLIPrefix = "cli-"

  /// True for a window of T3's Antigravity CLI quota service.
  public static func isAntigravityCLI(_ key: String) -> Bool { key.hasPrefix(antigravityCLIPrefix) }

  /// T3's Antigravity pool windows, in panel order (ANTIGRAVITY-SPEC display rules): the Gemini pool's
  /// 5-hour and weekly windows, then the Claude/GPT pool's. Keys stay exactly as the dashboard sends them.
  public static let antigravityKeys = ["cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly"]

  /// Like Home, show the canonical group together when any of its pools is present, followed by extras in
  /// reported order. For an older dashboard with no T3 meters, keep the canonical placeholders in the tray.
  public static func antigravity(_ accounts: [DashboardAccount]) -> [(key: String, label: String)] {
    let known = Set(antigravityKeys)
    let meters = accounts.flatMap(\.visibleWindows).filter { $0.isMeter && isAntigravityCLI($0.key) }
    let showCanonical = meters.isEmpty || meters.contains { known.contains($0.key) }
    var columns = showCanonical ? antigravityKeys.map { (key: $0, label: antigravityLabel($0)) } : []
    for window in meters where !columns.contains(where: { $0.key == window.key }) {
      if columns.count == 5 { break } // Keep meter captions legible in the tray's fixed width.
      columns.append((key: window.key, label: shortLabel(provider: "antigravity", window)))
    }
    return columns
  }

  /// Home's short caption for one of T3's four pool columns. Tooltips and Details keep the full pool names.
  public static func antigravityLabel(_ key: String) -> String {
    switch key {
    case "cli-gemini-5h": return "T3 Gemini 5hr"
    case "cli-gemini-weekly": return "T3 Gemini wk"
    case "cli-3p-5h": return "T3 Claude GPT 5hr"
    case "cli-3p-weekly": return "T3 Claude GPT wk"
    default: return key
    }
  }

  /// Full window names for Details: the provider's label, with the terse Codex and Claude ones spelled out.
  /// Weekly-scoped meters show their short model label (dashboard `scopedModelLabel`); exact Fable keeps its
  /// own line; surface windows `seven_day_fable_*` show the scoped model label, never "Fable".
  public static func fullLabel(provider: String, _ window: AccountQuotaWindow) -> String {
    if window.isFable { return window.label.isEmpty ? "Weekly Fable usage" : window.label }
    if window.isWeeklyScoped { return window.scopedModelLabel }
    if provider == "codex" { return ["week": "Weekly", "5h": "5-hour"][window.label] ?? window.label }
    if provider == "claude" { return ["Five-hour usage": "5-hour usage"][window.label] ?? window.label }
    if provider == "antigravity", isAntigravityCLI(window.key), window.label.hasSuffix(antigravityCLIWhere) {
      // Every Antigravity window in the tray is T3's (the header says so), so Details drops the service suffix and
      // the period subtitle stays whole; the meter's tooltip keeps the dashboard's full label.
      return String(window.label.dropLast(antigravityCLIWhere.count))
    }
    return window.label.isEmpty ? "Usage" : window.label
  }

  /// The suffix the dashboard puts on each of T3's Antigravity window labels.
  public static let antigravityCLIWhere = " · In T3 (Antigravity CLI)"

  /// Details meter order: the Antigravity pools in the row's order (Gemini 5-hour, Gemini weekly,
  /// Claude/GPT 5-hour, Claude/GPT weekly), unknown extra windows after in reported order. Every other
  /// provider keeps the reported order.
  public static func detailsMeterOrder(provider: String, _ windows: [AccountQuotaWindow]) -> [AccountQuotaWindow] {
    guard provider == "antigravity" else { return windows }
    return windows.enumerated()
      .sorted { left, right in
        let leftRank = antigravityKeys.firstIndex(of: left.element.key) ?? antigravityKeys.count
        let rightRank = antigravityKeys.firstIndex(of: right.element.key) ?? antigravityKeys.count
        return leftRank == rightRank ? left.offset < right.offset : leftRank < rightRank
      }
      .map(\.element)
  }

  /// A Details title split at a pool label's " · " ("Claude and GPT models · 5-hour"): the full pool
  /// name stays whole as the title and the period becomes the subtitle, so a long pool name is never
  /// truncated. Nil for labels without the separator.
  public static func labelParts(_ label: String) -> (title: String, subtitle: String)? {
    guard let separator = label.range(of: " · ") else { return nil }
    let title = String(label[..<separator.lowerBound]).trimmingCharacters(in: .whitespaces)
    let subtitle = String(label[separator.upperBound...]).trimmingCharacters(in: .whitespaces)
    guard !title.isEmpty, !subtitle.isEmpty else { return nil }
    return (title, subtitle)
  }

  /// Short meter captions, as in the concept. Weekly-scoped meters show the short model label; exact
  /// Fable shows "Fable" and surface windows never do.
  public static func shortLabel(provider: String, _ window: AccountQuotaWindow) -> String {
    if window.isFable { return "Fable" }
    if window.isWeeklyScoped { return window.scopedModelLabel }
    let periodLabel: String? = [.fiveHour: "5-hour", .week: "Weekly", .month: "Monthly"][window.period]
    switch provider {
    case "antigravity":
      // T3's four pool windows use Home's short captions. An extra T3 pool ("Gemini 4 Argon · Weekly ·
      // In T3 (Antigravity CLI)") reads as the last word of its pool name and its period ("Argon weekly"), short
      // enough for a fifth column; Details keeps the full name. Anything else falls back to the generic path rather
      // than claiming a pool from a key prefix.
      if antigravityKeys.contains(window.key) { return antigravityLabel(window.key) }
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

  /// Amount rows in Details: the Antigravity credits window reads "AI credits (overage)" (the backend
  /// sends this label; samples cached before the change still carry "Google AI credits", so the known
  /// key maps to the spec's label here too). Every other amount keeps its reported label.
  public static func amountLabel(provider: String, _ window: AccountQuotaWindow) -> String {
    if provider == "antigravity" && window.key == "google-ai-credits" { return "AI credits (overage)" }
    return window.label
  }
}

/// What a missing Antigravity column cell says (ANTIGRAVITY-SPEC display rules): an honest muted reason
/// from the plan facts, never a fake 0%.
public enum AntigravityMissingCell: Sendable, Equatable {
  /// A weekly-only plan has no 5-hour refresh: "Weekly only".
  case weeklyOnly
  /// The plan has no Claude/GPT models at the sample time: "Not on plan".
  case notOnPlan
  /// An extra pool column (such as Gemini 4 Argon) that another account reports: this account's own
  /// reading arrived without it, so Google reported no such quota here. Not a failed reading.
  case notReported
  /// The plan facts do not explain the gap: the existing unavailable treatment.
  case unavailable

  /// The muted cell's text.
  public var text: String {
    switch self {
    case .weeklyOnly: return "Weekly only"
    case .notOnPlan: return "Not on plan"
    case .notReported: return "Not reported"
    case .unavailable: return "Unavailable"
    }
  }

  /// The cell's tooltip: why there is no meter here.
  public var help: String {
    switch self {
    case .weeklyOnly:
      return "This plan has a weekly quota only; there is no 5-hour window to report."
    case .notOnPlan:
      return "This plan has no Claude or GPT models, so this pool is not reported."
    case .notReported:
      return "Google reports no such quota for this account."
    case .unavailable:
      return "Unavailable: no reading was reported, which is not the same as zero."
    }
  }
}

extension DashboardAccount {
  /// Why one of the four Antigravity columns has no window on this account. The Claude/GPT rule comes
  /// first: on a plan with no third-party models at all, "Not on plan" is the honest reason for both of
  /// that pool's cells, where "Weekly only" would imply a weekly window exists.
  public func antigravityMissingCell(_ columnKey: String) -> AntigravityMissingCell {
    // Only a live reading of T3's own service can say Google reports no such pool there: a cached one is the last
    // good reading after a failed refresh, possibly from before the pool existed, a failed service's pools arrive
    // `unavailable`, and the app's live reading says nothing about T3's.
    if !TrayColumns.antigravityKeys.contains(columnKey), status == "ok", antigravityCLILive {
      return .notReported
    }
    guard let plan = antigravityPlan else { return .unavailable }
    if ["cli-3p-5h", "cli-3p-weekly"].contains(columnKey), plan.thirdPartyModels == false { return .notOnPlan }
    if ["cli-gemini-5h", "cli-3p-5h"].contains(columnKey), plan.weeklyOnly { return .weeklyOnly }
    return .unavailable
  }

  /// T3's Antigravity CLI service answered this read: a live (not cached, not unavailable) T3 meter.
  public var antigravityCLILive: Bool {
    visibleWindows.contains { window in
      window.isMeter && TrayColumns.isAntigravityCLI(window.key) && window.cached != true
        && !["unavailable", "cached"].contains(window.status ?? "")
    }
  }

  /// Details: why this account shows no T3 numbers, when that is the case. A failed T3 service is named (its pools read
  /// Unavailable); a dashboard that sends only the app's pools (one from before 2026-11-20) is said not to report
  /// T3's quota. Nil for a live T3 reading, another provider, a pending sign-in or a plan with no quota.
  public var antigravityCLINotice: String? {
    guard provider == "antigravity", status != "needs_sign_in", !antigravityNoQuota else { return nil }
    let cli = windows.filter { $0.isMeter && TrayColumns.isAntigravityCLI($0.key) }
    if cli.contains(where: { $0.status == "unavailable" }) && !antigravityCLILive {
      return "T3 (Antigravity CLI) quota could not be read this time, so its pools show Unavailable."
    }
    if cli.isEmpty && windows.contains(where: { $0.isMeter }) {
      return "This dashboard does not report T3 (Antigravity CLI) quota yet, so its pools show Unavailable. "
        + "The Antigravity app's quota is in the dashboard's Details."
    }
    return nil
  }

  /// The no-quota row line (ANTIGRAVITY-SPEC): `quotaPolicy == "none"` and nothing reported by either service (the
  /// dashboard's own rule, on the raw windows), shown as one line instead of meters, like the needs-sign-in line.
  public var antigravityNoQuota: Bool {
    provider == "antigravity" && antigravityPlan?.noQuota == true && windows.isEmpty
  }

  /// The hint under the Antigravity credits row in Details, from the plan's overage fact. Nil without the
  /// plan object: an older dashboard's credits row reads as it always has.
  public func antigravityCreditsHint(_ window: AccountQuotaWindow) -> String? {
    guard provider == "antigravity", window.key == "google-ai-credits",
      let overage = antigravityPlan?.creditsOverage else { return nil }
    return overage
      ? "Used only after the plan quota runs out, when AI Credit Overages is on."
      : "Not usable for Antigravity on this plan."
  }
}

/// One status string for the panel header: providers reporting, live or cached.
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

/// What the number means: % used, or % remaining (100 - used). Stored as "left"/"used" from the
/// earlier "% left" wording; the Settings labels read Used and Remaining.
public enum MenuBarMode: String, CaseIterable, Sendable { case remaining = "left", used = "used" }

/// What the menu bar shows next to the Apex glyph: one account's 5-hour window, or its weekly window
/// when no 5-hour window is reported.
public struct MenuBarReading: Sendable, Equatable {
  public let value: Double
  public let text: String
  /// The full identity (email, else label) of the account the number comes from. The tags
  /// always show this unshortened, so the tag names the account actually shown.
  public let accountName: String
  /// For the tooltip, e.g. "Codex · codex-2@example.invalid · Weekly used". The account
  /// is the full identity, the same string as `accountName`.
  public let detail: String
  /// The provider choice that shows the icon alone, with no number.
  public static let nothingProvider = "none"

  /// User-facing provider names, the same table the panel's provider marks use.
  public static func providerName(_ provider: String) -> String {
    [
      "claude": "Claude", "codex": "Codex", "antigravity": "Antigravity", "cursor": "Cursor", "muse": "Muse Code",
      "kimi-code": "Kimi Code", "qwen": "Qwen Token Plan", "zai": "Z.ai Coding Plan", "opencode-go": "OpenCode Go",
      "mistral": "Mistral Vibe",
    ][provider] ?? provider
  }

  /// - `provider`: a provider id, or "none" for the icon alone. Codex and Antigravity follow the ACTIVE
  ///   account automatically; Claude uses `claudeAccountID` (Claude has no active account), or its first
  ///   account when none is picked; any other provider uses its single account, or the first of several.
  /// - The window is the account's 5-hour window when reported, otherwise its weekly window.
  /// - A reset-pending (F6) or unavailable reading is nil: the icon with no number, never 0%.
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
    let text = "\(TrayFormat.number(value))%"
    let who = account.identity
    // A derived window whose cadence the provider never named reads without one
    // ("Antigravity · who · used") rather than inventing "Weekly".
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

  /// The provider's accounts and the one the menu bar number comes from, following the
  /// same selection rules as `make` (active Codex/Antigravity, picked-or-first Claude,
  /// single-or-first otherwise). Nil when there is no dashboard or no usable account.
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

  /// The first sentence of the Settings > Menu bar > Show hover tag: what the picker does.
  public static let showHelp = "Choose which provider's usage number appears in the menu bar."

  /// The full Settings > Menu bar > Show hover tag: what the picker does, then the account whose
  /// number the menu bar shows now, as the full identity (the same reading the Show preview and the
  /// Value tag use), or that the logo shows alone.
  public static func showHelp(for reading: MenuBarReading?) -> String {
    guard let reading else { return "\(showHelp) Now showing the logo only." }
    return "\(showHelp) Now showing \(reading.accountName)."
  }

  public static func showHelp(dashboard: AccountDashboard?, provider: String, mode: MenuBarMode,
    claudeAccountID: String? = nil) -> String {
    showHelp(for: make(dashboard: dashboard, provider: provider, mode: mode, claudeAccountID: claudeAccountID))
  }

  /// Hover tag for the Settings > Menu bar > Claude account picker.
  public static let claudeAccountHelp = "Choose which Claude account the menu bar number comes from."

  /// The Value hover tag when no number is shown (Nothing picked, no window reported,
  /// or the tray is mid-pairing and the menu bar shows the logo alone).
  public static let valueHelpHidden = "Whether the menu bar would show Used or Remaining."

  /// Hover tag for the Settings > Menu bar > Value picker. It names the account actually
  /// shown — the full identity from the same reading the Show row's Now preview uses,
  /// so the two can never name different accounts — or stays generic when no number is
  /// shown (Nothing picked, or no window reported).
  public static func valueHelp(dashboard: AccountDashboard?, provider: String, mode: MenuBarMode,
    claudeAccountID: String? = nil) -> String {
    valueHelp(for: make(dashboard: dashboard, provider: provider, mode: mode, claudeAccountID: claudeAccountID))
  }

  /// The Value hover tag for a reading already made (the one the Show row displays).
  public static func valueHelp(for reading: MenuBarReading?) -> String {
    guard let reading else { return valueHelpHidden }
    return "Whether the menu bar shows Used or Remaining for \(reading.accountName)."
  }
}

public enum TrayFormat {
  /// Offline renders pin "now" to the fixture's capture time so countdowns read as they did then.
  nonisolated(unsafe) public static var referenceNow: Date?
  public static var now: Date { referenceNow ?? Date() }

  /// Up to two decimals, never padded.
  public static func number(_ value: Double) -> String {
    value.formatted(.number.precision(.fractionLength(0...2)))
  }

  /// Decimal places the reading needs (0 to 2), so a count-up keeps one width.
  public static func decimals(_ value: Double) -> Int {
    let rounded = (value * 100).rounded() / 100
    if rounded == rounded.rounded() { return 0 }
    if (rounded * 10) == (rounded * 10).rounded() { return 1 }
    return 2
  }

  public static func number(_ value: Double, decimals: Int) -> String {
    value.formatted(.number.precision(.fractionLength(decimals)))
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

  /// Row form: a countdown, or the clock time once the reset is under a day away.
  public static func shortReset(_ iso: String?, now: Date = TrayFormat.now) -> String? {
    guard let date = AccountFormatting.date(iso) else { return nil }
    let remaining = date.timeIntervalSince(now)
    if remaining <= 0 { return "due" }
    if remaining < 86_400 { return date.formatted(date: .omitted, time: .shortened) }
    return duration(remaining)
  }

  /// Narrowest row form: the countdown's largest unit only ("6d", "5h", "47m"), for cells too tight
  /// even for the row form. A reset under a day away reads as its clock time when that fits; this is
  /// its countdown fallback.
  public static func shortestReset(_ iso: String?, now: Date = TrayFormat.now) -> String? {
    guard let date = AccountFormatting.date(iso) else { return nil }
    let remaining = date.timeIntervalSince(now)
    if remaining <= 0 { return "due" }
    return duration(remaining).split(separator: " ").first.map(String.init)
  }

  /// Details form: the date, time and countdown.
  public static func longReset(_ iso: String?, now: Date = TrayFormat.now) -> String {
    guard let date = AccountFormatting.date(iso) else { return "No reset reported" }
    let remaining = date.timeIntervalSince(now)
    let stamp = date.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day().hour().minute())
    return "Resets \(stamp) · \(remaining <= 0 ? "due" : duration(remaining))"
  }

  /// Session reset allowance: "Next available <time>" from `resetAt` (dashboard `exact` prefix), "" when unreported.
  public static func nextAvailable(_ iso: String?) -> String {
    guard let date = AccountFormatting.date(iso) else { return "" }
    return "Next available \(date.formatted(.dateTime.month(.abbreviated).day().hour().minute()))"
  }

  public static func isSoon(_ iso: String?, now: Date = TrayFormat.now) -> Bool {
    guard let date = AccountFormatting.date(iso) else { return false }
    return date.timeIntervalSince(now) < 7200
  }

  public static func planLabel(_ plan: String?, provider: String) -> String {
    guard let plan, !plan.isEmpty else { return "" }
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
    ["ok": "Live", "cached": "Cached", "needs_sign_in": "Sign-in needed", "error": "Refresh failed"][status] ?? "Unavailable"
  }
}

/// Value motion: the shared ease-out curve (cubic-bezier(.2, .8, .2, 1)) whose control points never
/// leave 0...1 in y, so a meter width, a count-up or the active platter never passes its target.
public enum TrayMotion {
  public static let valueCurve = (x1: 0.2, y1: 0.8, x2: 0.2, y2: 1.0)
  public static let meterDuration = 0.9
  public static let platterDuration = 0.44
  public static let checkDuration = 0.38
  public static let settingsDuration = 0.34
  public static let firstOpenStagger = 0.026
  public static let laterOpenStagger = 0.007

  /// The curve's progress at time fraction `t` (0...1), solved on x by bisection.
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

  /// The share of the track a reading fills. Readings above 100 % stay at the end of the track (their
  /// text still says the real value); a missing reading fills nothing.
  public static func fillFraction(_ used: Double?) -> Double {
    guard let used, used.isFinite else { return 0 }
    return min(100, max(0, used)) / 100
  }
}
