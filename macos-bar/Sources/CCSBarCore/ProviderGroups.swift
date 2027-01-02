import Foundation

public struct ProviderGroup: Identifiable, Sendable {
  public let id: String
  public let label: String
  public let accounts: [DashboardAccount]
  public let representative: DashboardAccount
  public let primaryWindows: [AccountQuotaWindow]
  public let supplementaryWindows: [AccountQuotaWindow]
  public let statusLabel: String
  public var provider: String = ""
  public var isAccountRow = false
  public var trayRows: [ProviderGroup] = []

  public func accountMeta(now: Date = TrayFormat.now) -> (who: String, state: String)? {
    guard isAccountRow else { return nil }
    let rep = representative
    var short = rep.identity.split(separator: "@").first.map(String.init) ?? rep.identity
    if short.count > label.count + 1, short.hasPrefix(label + " ") { short = String(short.dropFirst(label.count + 1)) }
    if short.count == 12, short.hasPrefix("Key "), short.dropFirst(4).allSatisfy({ $0.isHexDigit && !$0.isUppercase }) {
      short = String(short.dropFirst(4))
    }
    let read = TrayFormat.relative(AccountFormatting.date(rep.sampledAt ?? rep.fetchedAt), now: now)
    let state = rep.status == "ok" || rep.status == "cached" ? "\(rep.badgeWord) \(read)"
      : rep.badgeWord
    return (short, state)
  }

  public var accountHelp: String {
    let rep = representative
    let plan = TrayFormat.planLabel(rep.plan, provider: provider)
    return "\(label) \(rep.identity)\(plan.isEmpty ? "" : " (\(plan))") usage details: windows, balances and reset times"
  }

  public func meta(now: Date = TrayFormat.now) -> String {
    let rep = representative
    let read = TrayFormat.relative(AccountFormatting.date(rep.sampledAt ?? rep.fetchedAt), now: now)
    let short = rep.identity.split(separator: "@").first.map(String.init) ?? rep.identity
    if let parts = accountMeta(now: now) {
      return [parts.who, parts.state].filter { !$0.isEmpty }.joined(separator: " · ")
    }
    if accounts.count > 1 {
      return "\(short) · 1 of \(accounts.count)"
    }
    return "\(rep.badgeWord) \(read)"
  }
}

enum ProviderGroupBuilder {
  static func build(shown: [DashboardAccount]) -> [ProviderGroup] {
    let grouped = Dictionary(grouping: shown, by: \.provider)
    let preferredOrder = [
      "claude", "codex", "antigravity", "cursor", "muse", "kimi-code", "qwen", "zai", "opencode-go", "mistral", "nexus",
    ]
    var providers = preferredOrder.filter { grouped[$0] != nil }
    for account in shown where !providers.contains(account.provider) {
      providers.append(account.provider)
    }

    return providers.compactMap { provider in
      guard let providerAccounts = grouped[provider],
        let representative = providerAccounts.enumerated().min(by: { left, right in
          if provider == "codex", left.element.isActive != right.element.isActive {
            return left.element.isActive
          }
          let leftRank = Self.statusRank(left.element.status)
          let rightRank = Self.statusRank(right.element.status)
          if leftRank != rightRank { return leftRank < rightRank }
          let leftDate = Self.sampleDate(left.element)
          let rightDate = Self.sampleDate(right.element)
          if leftDate != rightDate {
            guard let leftDate else { return false }
            guard let rightDate else { return true }
            return leftDate > rightDate
          }
          return left.offset < right.offset
        })?.element
      else { return nil }

      var group = Self.group(id: provider, provider: provider, accounts: providerAccounts, representative: representative)
      group.trayRows = Self.perAccountProviders.contains(provider)
        ? providerAccounts.map { account in
          var row = Self.group(id: "\(provider)|\(account.id)", provider: provider, accounts: [account], representative: account)
          row.isAccountRow = true
          return row
        }
        : [group]
      return group
    }
  }

  static let perAccountProviders: Set<String> = ["opencode-go", "mistral", "nexus"]

  private static func group(
    id: String, provider: String, accounts: [DashboardAccount], representative: DashboardAccount
  ) -> ProviderGroup {
    let visible = representative.visibleWindows
    let primary = visible.filter { !Self.isSupplementary($0) }
    var group = ProviderGroup(
      id: id,
      label: Self.groupLabel(provider, fallback: representative.providerLabel),
      accounts: accounts,
      representative: representative,
      primaryWindows: Array((primary.isEmpty ? visible : primary).prefix(3)),
      supplementaryWindows: visible.filter { Self.isSupplementary($0) },
      statusLabel: Self.statusLabel(representative)
    )
    group.provider = provider
    return group
  }

  private static func statusRank(_ status: String) -> Int {
    switch status {
    case "ok": return 0
    case "cached": return 1
    case "needs_sign_in": return 2
    case "unavailable": return 3
    case "error": return 4
    default: return 5
    }
  }

  private static func sampleDate(_ account: DashboardAccount) -> Date? {
    AccountFormatting.date(account.sampledAt) ?? AccountFormatting.date(account.fetchedAt)
  }

  private static func isSupplementary(_ window: AccountQuotaWindow) -> Bool {
    window.kind == "balance" || window.kind == "extra_usage"
  }

  private static func groupLabel(_ provider: String, fallback: String) -> String {
    switch provider {
    case "muse": return "Muse Code"
    case "antigravity": return "Antigravity"
    case "qwen": return "Qwen Token Plan"
    case "zai": return "Z.ai Coding Plan"
    case "opencode-go": return "OpenCode Go"
    case "mistral": return "Mistral Vibe"
    case "nexus": return "Nexus"
    default: return fallback
    }
  }

  private static func statusLabel(_ account: DashboardAccount) -> String {
    if let badge = account.badge, !badge.isEmpty { return badge }
    return Self.statusWord(account.status)
  }

  private static func statusWord(_ status: String) -> String {
    switch status {
    case "ok": return "Live"
    case "cached": return "Cached"
    case "needs_sign_in": return "Sign-in needed"
    case "error": return "Error"
    default: return "Usage unavailable"
    }
  }
}
