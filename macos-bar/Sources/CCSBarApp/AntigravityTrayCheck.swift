import AppKit
import SwiftUI
import CCSBarCore

@MainActor
enum AntigravityTrayCheck {
  static let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().appendingPathComponent("Tests/Fixtures/antigravity-cli-services.json")
  static let sharedFixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent("tests/fixtures/tray-shared-rows.json")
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

  private static func sharedTable() throws -> [String: Any] {
    try JSONSerialization.jsonObject(with: Data(contentsOf: sharedFixture)) as! [String: Any]
  }

  private static func sharedDashboard(_ table: [String: Any], _ names: [String]) throws -> AccountDashboard {
    let rows = table["rows"] as! [String: Any]
    let object: [String: Any] = [
      "schemaVersion": 1, "updatedAt": table["now"]!, "accounts": names.map { rows[$0]! },
    ]
    return try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
  }

  private static func drawnTracks(_ sample: AccountDashboard) -> Set<String> {
    AlignmentProbe.frames = [:]
    let (_, _, window) = PreviewRenderer.host(sample, options: PreviewRenderer.Options([]))
    defer { window.orderOut(nil) }
    return Set(AlignmentProbe.frames.keys.filter { $0.hasPrefix("meter|") && $0.hasSuffix("|track") })
  }

  private static func checkSharedTable(_ check: (Bool, String) -> Void) throws {
    let table = try sharedTable()
    let rows = table["rows"] as! [String: Any]
    for entry in table["antigravity"] as! [[String: Any]] {
      let names = entry["rows"] as! [String]
      let sample = try sharedDashboard(table, names)
      let columns = entry["columns"] as! [[String]]
      let cells = entry["cells"] as! [String: [String]]
      let expected = zip(names, names.map { name in sample.accounts[names.firstIndex(of: name)!] })
        .filter { $0.1.status != "needs_sign_in" }
        .flatMap { name, account -> [String] in
          let wire = Set(((rows[name] as? [String: Any])?["windows"] as? [[String: Any]] ?? [])
            .compactMap { $0["key"] as? String })
          return zip(columns, cells[name]!).compactMap { pair -> String? in
            let (column, text) = pair
            guard !text.isEmpty else { return nil }
            let key = wire.contains(column[0]) ? column[0]
              : wire.contains(TrayColumns.antigravityCLIPrefix + column[0]) ? TrayColumns.antigravityCLIPrefix + column[0]
              : column[0]
            return "meter|\(account.id)|\(key)|track"
          }
        }
      let drawn = drawnTracks(sample)
      check(drawn == Set(expected), "\(entry["name"]!): the panel draws the table's cells "
        + "(missing \(Set(expected).subtracting(drawn).sorted()), extra \(drawn.subtracting(expected).sorted()))")
    }
    for entry in table["usage"] as! [[String: Any]] {
      guard let row = entry["row"] as? [[String: Any]] else { continue }
      let name = entry["name"] as! String
      let sample = try sharedDashboard(table, [name])
      let meters = Set((entry["meters"] as! [[String: Any]]).map { $0["key"] as! String })
      let expected = Set(row.map { $0["key"] as! String }.filter(meters.contains)
        .map { "meter|\(sample.accounts[0].id)|\($0)|track" })
      let drawn = drawnTracks(sample)
      check(drawn == expected, "\(name): the collapsed row draws the table's meters (drew \(drawn.sorted()))")
    }
    let signedOut = try panelText(sharedDashboard(table, ["signed-out-credits"]))
    check(!signedOut.contains("T3") && !signedOut.contains("Gemini"),
      "a signed-out account with API credits brings no column headings (read \(signedOut))")
    let failed = try panelText(sharedDashboard(table, ["failed-credits"]))
    check(count(failed, "Unavailable") >= 4 && !failed.contains("T3"),
      "a failed read with API credits shows four Unavailable cells and no T3 headings (read \(failed))")
    let noQuota = try panelText(sharedDashboard(table, ["no-quota"]))
    check(noQuota.contains("No quota") && !noQuota.contains("T3") && !noQuota.contains("Unavailable"),
      "a no-quota account shows no columns and no T3 headings (read \(noQuota))")
    for (name, words) in [
      ("muse-unlimited", ["Unlimited"]), ("cursor-one-unlimited", ["Unlimited", "25%"]),
      ("muse-one-off", ["Disabled", "32%"]), ("cursor-only-money-unlimited", ["12.34", "Unlimited"]),
    ] {
      let text = try panelText(sharedDashboard(table, [name]))
      check(words.allSatisfy(text.contains) && !text.lowercased().contains("usage unavailable"),
        "\(name): the collapsed row reads \(words.joined(separator: " and ")) (read \(text))")
    }
    let money = try sharedDashboard(table, ["cursor-on-demand-unlimited"])
    let details = try detailsText(money, money.accounts[0].id)
    check(details.contains("12.34") && details.contains("Unlimited"),
      "Details keep an unlimited on-demand amount beside Unlimited (read \(details))")
  }

  private static func extraPools() throws -> AccountDashboard {
    func quota(_ key: String, _ label: String, _ percent: Double?) -> [String: Any] {
      var result: [String: Any] = ["key": key, "label": label, "windowMinutes": 10080]
      if let percent { result["usedPercent"] = percent }
      return result
    }
    return try dashboard { _ in
      let accounts: [[String: Any]] = [
      ["id": "legacy", "provider": "antigravity", "label": "Legacy", "status": "ok",
        "windows": [
          quota("cli-gemini-weekly", "Gemini Models · Weekly", 63),
          quota("cli-legacy-first", "Legacy Jade · Weekly", 72),
          quota("cli-legacy-second", "Legacy Ruby · Weekly", 82),
          quota("cli-per-widget-weekly", "Legacy Widgets · Weekly", 98),
          quota("argon-weekly", "App quota on an older dashboard", 99),
        ]],
      ["id": "marked", "provider": "antigravity", "label": "Agy", "status": "ok", "quotaMethod": "agy-usage",
        "windows": [
          quota("gemini-5h", "Gemini Models · 5-hour", 21),
          quota("gemini-weekly", "Gemini Models · Weekly", 32),
          quota("3p-5h", "Claude and GPT models · 5-hour", 43),
          quota("3p-weekly", "Claude and GPT models · Weekly", 54),
          quota("cli-per-widget-weekly", "Widget model family · Weekly", 92.75),
          quota("seven_day_custom", "Custom model family · Weekly", 81.24),
          quota("argon-weekly", "Argon model family · Weekly", nil),
        ]],
      ]
      return accounts.map { fields in
        var account: [String: Any] = ["providerLabel": "Antigravity", "platform": "mac", "source": "Fixture",
          "isActive": false, "capabilities": ["claudePlatforms": [String]()]]
        for (key, value) in fields { account[key] = value }
        return account
      }
    }
  }

  private static func horizontalScroll(in view: NSView) -> NSScrollView? {
    if let scroll = view as? NSScrollView, let document = scroll.documentView,
      document.frame.width > scroll.contentView.bounds.width + 1 { return scroll }
    return view.subviews.lazy.compactMap(horizontalScroll(in:)).first
  }

  private static func checkExtraPools(_ check: (Bool, String) -> Void) throws {
    let sample = try extraPools()
    let marked = sample.accounts[1]
    let legacy = sample.accounts[0]
    let known = ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]
    let keys = known + ["cli-per-widget-weekly", "seven_day_custom", "argon-weekly", "cli-legacy-first", "cli-legacy-second"]
    let columns = TrayColumns.antigravity(sample.accounts)
    check(columns.map(\.key) == keys && TrayColumns.antigravity([legacy]).map(\.key)
      == known.map { "cli-" + $0 } + ["cli-legacy-first", "cli-legacy-second", "cli-per-widget-weekly"], "mixed and legacy rows keep every T3 pool column")
    check(columns.first { $0.key == "cli-per-widget-weekly" }?.label == "Widget model family · Weekly",
      "marked CLI-looking key keeps its snapshot caption even after a legacy row")
    check(columns.first { $0.key == "seven_day_custom" }?.label == "Custom model family · Weekly",
      "marked weekly-scoped-looking key keeps its snapshot caption")

    for width in [520, 760] {
      AlignmentProbe.frames = [:]
      let (host, _, window) = PreviewRenderer.host(sample, options: .init(["--width=\(width)"]))
      defer { window.orderOut(nil) }
      let tracks = Set(AlignmentProbe.frames.keys.filter { $0.hasPrefix("meter|\(legacy.id)|") && $0.hasSuffix("|track") })
      let legacyReadings = ["cli-per-widget-weekly", "cli-legacy-first", "cli-legacy-second"].map {
        "meter|\(legacy.id)|\($0)|track"
      }
      let expected = Set(known.enumerated().map { index, key in
        "meter|\(legacy.id)|\(index == 1 ? "cli-" + key : key)|track"
      } + legacyReadings)
      check(tracks == expected, "legacy row renders every reading it reports at \(width) pt")
      guard let scroll = horizontalScroll(in: host), let document = scroll.documentView else {
        check(false, "extra pool captions and decimal meters can be scrolled into view at \(width) pt")
        continue
      }
      let viewport = scroll.contentView
      let captionFrames = keys.compactMap { AlignmentProbe.frames["agy-caption|\($0)"] }
      let ordered = captionFrames.count == keys.count && zip(captionFrames, captionFrames.dropFirst()).allSatisfy {
        $0.0.maxX < $0.1.minX
      }
      var readable = ordered
      for (key, caption, reading) in [
        ("cli-per-widget-weekly", "Widget model family", "92.75%"),
        ("seven_day_custom", "Custom model family", "81.24%"),
        ("argon-weekly", "Argon model family", "Unavailable"),
      ] {
        guard let box = AlignmentProbe.frames["agy-caption|\(key)"],
          let track = AlignmentProbe.frames["meter|\(marked.id)|\(key)|track"] else {
          readable = false
          continue
        }
        let aligned = abs(box.minX - track.minX) <= 1 && box.width <= track.width + 8
        let visibleStart = viewport.convert(viewport.bounds.origin, to: host).x
        let origin = min(max(0, viewport.bounds.minX + box.midX - visibleStart - viewport.bounds.width / 2),
          document.frame.width - viewport.bounds.width)
        viewport.scroll(to: NSPoint(x: origin, y: viewport.bounds.minY))
        scroll.reflectScrolledClipView(viewport)
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.08))
        let text = try PreviewRenderer.recognizedText(host).joined(separator: " ")
        readable = readable && aligned && text.contains(caption) && text.contains(reading)
      }
      check(readable, "extra pool captions and decimal meters can be scrolled into view at \(width) pt")
    }
  }

  static func run(_ check: (Bool, String) -> Void) throws {
    try checkExtraPools(check)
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

    func markedWithStatus(_ status: String) throws -> AccountDashboard {
      try dashboard { rows in
        let keys = ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]
        let labels = ["Gemini Models · 5-hour", "Gemini Models · Weekly",
          "Claude and GPT models · 5-hour", "Claude and GPT models · Weekly"]
        return rows.filter { $0["provider"] as? String == "antigravity" }.prefix(1).flatMap { row -> [[String: Any]] in
          var live = row
          live["status"] = "ok"
          live["quotaMethod"] = "agy-usage"
          live["isActive"] = false
          live["windows"] = zip(keys, labels).enumerated().map { index, pair -> [String: Any] in
            ["key": pair.0, "label": pair.1, "kind": "rate_limit", "usedPercent": 21 + index * 11,
              "windowMinutes": index.isMultiple(of: 2) ? 300 : 10080]
          }
          var other = live
          other["id"] = "antigravity:other-status"
          other["email"] = NSNull()
          other["label"] = status == "no_quota" ? "Quota-free plan" : "Failed plan"
          other["status"] = status
          other["windows"] = [[String: Any]]()
          return [live, other]
        }
      }
    }
    func unlimitedMarked(_ unlimited: Bool) throws -> AccountDashboard {
      try dashboard { rows in
        rows.filter { $0["provider"] as? String == "antigravity" }.prefix(1).map { row -> [String: Any] in
          var row = row
          row["status"] = "ok"
          row["quotaMethod"] = "agy-usage"
          row["isActive"] = false
          row["windows"] = [
            ["key": "gemini-5h", "label": "Gemini Models · 5-hour", "kind": "rate_limit",
              "usedPercent": 5, "windowMinutes": 300, "unlimited": unlimited],
            ["key": "gemini-weekly", "label": "Gemini Models · Weekly", "kind": "rate_limit",
              "usedPercent": 32, "windowMinutes": 10080],
          ]
          return row
        }
      }
    }
    let unlimitedSample = try unlimitedMarked(true)
    let unlimitedKeys = TrayColumns.antigravity(unlimitedSample.accounts).map(\.key)
    let unlimitedPanel = try panelText(unlimitedSample)
    check(unlimitedKeys == ["gemini-weekly"] && unlimitedSample.accounts[0].fiveHourWindow == nil
      && !unlimitedSample.accounts[0].visibleWindows.contains { $0.key == "gemini-5h" && $0.isMeter }
      && unlimitedPanel.contains("32%") && !unlimitedPanel.contains("5%"),
      "an unlimited pool is not a tray column or reading (keys \(unlimitedKeys), read \(unlimitedPanel))")
    let limitedSample = try unlimitedMarked(false)
    let limitedKeys = TrayColumns.antigravity(limitedSample.accounts).map(\.key)
    let limitedPanel = try panelText(limitedSample)
    check(limitedKeys == ["gemini-5h", "gemini-weekly"] && limitedSample.accounts[0].fiveHourWindow?.meterUsedPercent == 5
      && limitedPanel.contains("5%") && limitedPanel.contains("32%"),
      "the same pool stays a tray column and reading while it is limited (keys \(limitedKeys))")
    let noQuotaSample = try markedWithStatus("no_quota")
    let noQuotaAccount = noQuotaSample.accounts[1]
    check(noQuotaAccount.antigravityMissingCell("gemini-5h") == .blank
      && TrayColumns.antigravity([noQuotaAccount]).isEmpty
      && noQuotaSample.accounts[0].antigravityMissingCell("gemini-5h") == .unavailable,
      "a no-quota account has blank missing cells and no invented columns")
    let noQuotaPanel = try panelText(noQuotaSample)
    check(count(noQuotaPanel, "Unavailable") == 0 && count(noQuotaPanel, "No quota") >= 1
      && ["21%", "32%", "43%", "54%"].allSatisfy(noQuotaPanel.contains),
      "a no-quota marked row leaves its cells blank beside a live agy row (read \(noQuotaPanel))")
    try checkSharedTable(check)
    let failedMixedSample = try markedWithStatus("error")
    let failedAccount = failedMixedSample.accounts[1]
    check(TrayColumns.antigravity([failedAccount]).map(\.key) == ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]
      && failedAccount.antigravityMissingCell("gemini-5h") == .unavailable,
      "a lone failed marked account keeps four Unavailable columns")
    let failedMixedPanel = try panelText(failedMixedSample)
    check(count(failedMixedPanel, "Unavailable") == 4
      && ["21%", "32%", "43%", "54%"].allSatisfy(failedMixedPanel.contains),
      "a failed marked row keeps four Unavailable cells beside a live agy row (read \(count(failedMixedPanel, "Unavailable")) Unavailable)")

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
    check(noAppNumber(downDetails) && downDetails.contains("could not be read")
      && downDetails.contains("so its pools show Unavailable"),
      "Details names the failed T3 service, whose pools it draws, no app number")

    let old = try dashboard { $0.filter { $0["provider"] as? String != "antigravity" || $0["id"] as? String == "antigravity:app-only" } }
    let oldPanel = try panelText(old)
    let oldColumns = TrayColumns.antigravity(old.accounts.filter { $0.provider == "antigravity" })
    check(noAppNumber(oldPanel) && oldColumns.isEmpty,
      "an app-only dashboard shows no invented T3 columns and no app numbers")
    let oldDetails = try detailsText(old, "antigravity:app-only")
    check(noAppNumber(oldDetails) && oldDetails.contains("does not report")
      && oldDetails.contains("quota is in the dashboard")
      && !oldDetails.contains("pools show Unavailable"),
      "Details says an older dashboard does not report T3's quota, and claims no pools it does not draw")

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
      let sample = try oldPlanKeys(status)
      let account = sample.accounts.first { $0.provider == "antigravity" }!
      let text = try panelText(sample)
      let columns = TrayColumns.antigravity([account])
      let expected = (status == "ok" || status == "cached")
        ? columns.isEmpty
        : columns.map(\.key) == TrayColumns.agyKeys
      check(!text.contains("No Antigravity quota") && expected
        && (status == "ok" || status == "cached" || count(text, "Unavailable") >= 4),
        "a \(status) read with an old plan key draws no plan line or invented columns (read \(text))")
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
