import AppKit
import SwiftUI
import CCSBarCore

@MainActor
enum AntigravityTrayCheck {
  static let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Tests/Fixtures/antigravity-cli-services.json")
  static let appNumbers = ["11.11", "0.09", "22.22", "37.83", "44.44", "55.55", "66.66", "77.77", "88.88", "99.99",
    "51.51", "61.61", "71.71", "81.81", "91.91"]

  static func dashboard(_ edit: ([[String: Any]]) -> [[String: Any]] = { $0 }) throws -> AccountDashboard {
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
    object["accounts"] = edit(object["accounts"] as! [[String: Any]])
    return try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  }

  static func panelText(_ sample: AccountDashboard) throws -> String {
    AlignmentProbe.frames = [:]
    let (host, _, window) = PreviewRenderer.host(sample, options: PreviewRenderer.Options([]))
    defer { window.orderOut(nil) }
    return try PreviewRenderer.recognizedText(host).joined(separator: " ")
  }

  static func detailsText(_ sample: AccountDashboard, _ id: String) throws -> String {
    let host = try PreviewRenderer.detailsHost(sample, accountID: id, options: PreviewRenderer.Options([]))
    defer { host.window?.orderOut(nil) }
    return try PreviewRenderer.recognizedText(host).joined(separator: " ")
  }

  static func count(_ text: String, _ word: String) -> Int { text.components(separatedBy: word).count - 1 }

  static func run(_ check: (Bool, String) -> Void) throws {
    func noAppNumber(_ text: String) -> Bool { !appNumbers.contains { text.contains($0) } }
    let all = try dashboard()

    let agy = try dashboard { rows in
      let keys = ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]
      let labels = ["Gemini Models · 5-hour", "Gemini Models · Weekly",
        "Claude and GPT models · 5-hour", "Claude and GPT models · Weekly"]
      let quotas = zip(keys, labels).enumerated().map { index, pair -> [String: Any] in
        ["key": pair.0, "label": pair.1, "kind": "rate_limit", "usedPercent": 21 + index * 11,
          "windowMinutes": index.isMultiple(of: 2) ? 300 : 10080]
      }
      return rows.filter { $0["provider"] as? String == "antigravity" }.prefix(2).enumerated().map { index, row in
        var row = row
        row["status"] = "ok"
        row["quotaMethod"] = "agy-usage"
        row["windows"] = index == 0 ? quotas : [quotas[1]]
        return row
      }
    }
    let agyAccounts = agy.accounts
    let agyColumns = TrayColumns.antigravity(agyAccounts)
    check(agyColumns.map(\.label) == ["Gemini 5hr", "Gemini wk", "Claude GPT 5hr", "Claude GPT wk"],
      "agy usage gets four labeled columns")
    check(agyAccounts.first?.antigravityHeadlineWindow?.meterUsedPercent == 21
      && agyAccounts.last?.antigravityHeadlineWindow?.meterUsedPercent == 32
      && agyAccounts.last?.fiveHourWindow == nil, "agy usage drives the headline for both account shapes")
    let agyPanel = try panelText(agy)
    check(["21%", "43%", "54%"].allSatisfy(agyPanel.contains) && count(agyPanel, "32%") == 2,
      "agy tray rows show the four full readings and the weekly-only reading")

    let failedAgy = try dashboard { rows in
      rows.filter { $0["id"] as? String == "antigravity:t3-down" }.map { row in
        var row = row
        row["status"] = "error"
        row["quotaMethod"] = "agy-usage"
        row["windows"] = [[String: Any]]()
        return row
      }
    }
    let failedAgyPanel = try panelText(failedAgy)
    let failedAgyKeys = TrayColumns.antigravity(failedAgy.accounts).map(\.key)
    let unavailableCells = count(failedAgyPanel, "Unavailable")
    check(failedAgyKeys == ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"] && unavailableCells == 4,
      "a failed first agy read shows four Unavailable cells (read \(unavailableCells), keys \(failedAgyKeys))")

    let mixedAgy = try dashboard { rows in
      rows.filter { $0["provider"] as? String == "antigravity" }.prefix(2).enumerated().map { index, row in
        var row = row
        row["status"] = "ok"
        row["quotaMethod"] = index == 0 ? "agy-usage" : nil
        row["windows"] = [["key": index == 0 ? "gemini-weekly" : "cli-gemini-weekly", "label": "Gemini Models · Weekly",
          "kind": "rate_limit", "usedPercent": index == 0 ? 32 : 63, "windowMinutes": 10080]]
        return row
      }
    }
    let mixedAgyPanel = try panelText(mixedAgy)
    let mixedWeeklyKeys = TrayColumns.antigravity(mixedAgy.accounts).map(\.key)
      .filter { $0 == "gemini-weekly" || $0 == "cli-gemini-weekly" }
    check(mixedWeeklyKeys == ["gemini-weekly"]
      && mixedAgy.accounts.compactMap { $0.antigravityWindow(for: "gemini-weekly")?.meterUsedPercent } == [32, 63]
      && count(mixedAgyPanel, "32%") == 1 && count(mixedAgyPanel, "63%") == 1 && !mixedAgyPanel.contains("95%"),
      "live and legacy Gemini weekly readings share one column without summing")

    let panel = try panelText(all)
    check(panel.contains("29.68%") && panel.contains("8.48%") && panel.contains("6.25%"), "CLI rows show T3's readings")
    check(noAppNumber(panel), "no app number renders in the panel")
    check(panel.contains("In T3"), "the Antigravity section says its quota is T3's")
    let bothDetails = try detailsText(all, "antigravity:t3-both")
    check(bothDetails.contains("29.68%") && noAppNumber(bothDetails), "Details shows T3's pools and no app number")
    check(!bothDetails.contains("Refreshes every") && !bothDetails.lowercased().contains("credits"),
      "Details shows no Antigravity plan summary or credits line")

    let down = try dashboard { $0.filter { $0["provider"] as? String != "antigravity" || $0["id"] as? String == "antigravity:t3-down" } }
    let downPanel = try panelText(down)
    check(noAppNumber(downPanel) && count(downPanel, "Unavailable") >= 5,
      "a failed T3 service reads Unavailable, never the app's number (read \(count(downPanel, "Unavailable")) Unavailable: \(downPanel))")
    let downDetails = try detailsText(down, "antigravity:t3-down")
    check(noAppNumber(downDetails) && downDetails.contains("could not be read"), "Details names the failed T3 service, no app number")

    let old = try dashboard { $0.filter { $0["provider"] as? String != "antigravity" || $0["id"] as? String == "antigravity:app-only" } }
    let oldPanel = try panelText(old)
    check(noAppNumber(oldPanel) && count(oldPanel, "Unavailable") >= 4, "an app-only dashboard reads Unavailable, never the app's numbers")
    let oldDetails = try detailsText(old, "antigravity:app-only")
    check(noAppNumber(oldDetails) && oldDetails.contains("does not report"), "Details says an older dashboard does not report T3's quota")

    func oldPlanKeys(_ status: String) throws -> AccountDashboard {
      try dashboard { accounts in
        accounts.filter { $0["provider"] as? String != "antigravity" || $0["id"] as? String == "antigravity:t3-down" }
          .map { account in
            var account = account
            if account["provider"] as? String == "antigravity" {
              account["status"] = status
              account["windows"] = [[String: Any]]()
              account["antigravityPlan"] = ["class": "workspace", "quotaPolicy": "none", "summary": "summary",
                "models": ["Gemini 3.8 Flash"]]
            }
            return account
          }
      }
    }
    for status in ["ok", "cached", "error", "unavailable"] {
      let text = try panelText(oldPlanKeys(status))
      check(!text.contains("No Antigravity quota") && count(text, "Unavailable") >= 4,
        "a \(status) read with an old plan key reads Unavailable, never a plan line (read \(text))")
    }

    let none = try dashboard { $0.map { account in var account = account; account["isActive"] = false; return account } }
    let noneText = try panelText(none)
    let single = try dashboard { accounts in
      accounts.filter { $0["provider"] as? String != "antigravity" || $0["id"] as? String == "antigravity:t3-both" }
        .map { account in var account = account; account["isActive"] = false; return account }
    }
    let singleText = try panelText(single)
    for (name, text) in [("two accounts", noneText), ("one account", singleText)] {
      let lower = text.lowercased()
      check(!lower.contains("activate") && !lower.contains("switch") && !lower.contains("active account")
        && !lower.contains("as active"),
        "\(name), none active: no switch control, auto-switch fact or active-account prompt renders")
    }
    let switchProbes = AlignmentProbe.frames.keys.filter { key in
      key.lowercased().contains("activate") || key.contains("-auto|") || key.lowercased().contains("autoswitch")
    }.sorted()
    check(switchProbes.isEmpty, "no switch control is laid out \(switchProbes)")
    let active = try dashboard { accounts in
      accounts.map { account in
        var account = account
        if account["provider"] as? String == "antigravity" { account["isActive"] = account["id"] as? String == "antigravity:t3-both" }
        return account
      }
    }
    let activeText = try panelText(active)
    check(!activeText.contains("agy-both active") && !activeText.lowercased().contains("switch"),
      "an active Antigravity account adds no header switch prompt")
    check(count(activeText, "Active") >= 2, "the dashboard's Active mark stays on the live Codex and Antigravity logins")
  }
}
