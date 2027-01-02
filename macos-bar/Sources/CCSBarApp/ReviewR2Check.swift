import AppKit
import SwiftUI
import CCSBarCore

@MainActor
enum ReviewR2Check {
  static func run() -> Never {
    var failures: [String] = []
    func check(_ ok: Bool, _ name: String) { if !ok { failures.append(name) } }
    do {
      func account(_ id: String, provider: String = "antigravity", hidden: Bool = false, email: Bool = true) -> [String: Any] {
        ["id": id, "provider": provider, "providerLabel": provider, "label": id,
          "email": email ? "\(id)@example.com" : NSNull(), "plan": "pro", "platform": "ubuntu", "host": "nas1",
          "source": "Fixture", "status": hidden ? "unavailable" : "ok", "isActive": false,
          "trayHidden": hidden, "sampledAt": "2026-10-15T12:00:00Z",
          "windows": [["key": "cli-gemini-5h", "label": "Gemini", "usedPercent": 20, "poolId": "watched"]],
          "capabilities": ["antigravityProfileId": id, "antigravityHostIds": ["ubuntu"], "claudePlatforms": []]]
      }
      func dashboard(_ accounts: [[String: Any]]) throws -> AccountDashboard {
        let object: [String: Any] = ["schemaVersion": 1, "updatedAt": "2026-10-15T12:00:00Z", "accounts": accounts]
        return try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
      }
      let sample = try dashboard([account("shown"), account("plain", email: false), account("hidden", hidden: true)])
      AlignmentProbe.frames = [:]
      let (host, _, window) = PreviewRenderer.host(sample, options: PreviewRenderer.Options([]))
      defer { window.orderOut(nil) }
      let text = try PreviewRenderer.recognizedText(host).joined(separator: " ")
      check(AlignmentProbe.frames["antigravity-auto|header"] == nil && AlignmentProbe.frames["meter|shown|cli-gemini-5h|notch"] == nil
        && !text.contains("Activate") && !text.contains("Auto-switch"), "no switch control, notch or Activate renders")
      check(!text.contains("hidden@example.com") && text.lowercased().contains("nas1") && text.contains("shown@example.com"),
        "only shown rows render: the address on one row's second line and the computer on the row without one: \(text)")

      var named = account("named")
      named["label"] = "Work account"
      var same = account("same")
      same["label"] = same["email"]
      let namedSample = try dashboard([named, same])
      AlignmentProbe.frames = [:]
      let (namedHost, _, namedWindow) = PreviewRenderer.host(namedSample, options: PreviewRenderer.Options([]))
      defer { namedWindow.orderOut(nil) }
      let namedText = try PreviewRenderer.recognizedText(namedHost).joined(separator: " ")
      check(namedText.contains("Work account") && namedText.contains("named@example.com"),
        "a row draws the Label as its heading and the email on its second line: \(namedText)")
      check(namedText.components(separatedBy: "same@example.com").count == 2,
        "a Label that is the address is drawn once, not twice: \(namedText)")

      let pro = account("claude", provider: "claude")
      let proSample = try dashboard([pro])
      check(!SectionLayout.make("claude", accounts: proSample.accounts).columns.contains { $0.key == "fable" }, "Pro-only header has no Fable column")
      var max = account("claude-max", provider: "claude")
      max["plan"] = "max"
      let maxSample = try dashboard([max])
      check(SectionLayout.make("claude", accounts: maxSample.accounts).columns.contains { $0.key == "fable" }, "Max header has Fable without a reported window")

      let mixedSample = try dashboard([pro, max])
      AlignmentProbe.frames = [:]
      let (mixedHost, _, mixedWindow) = PreviewRenderer.host(mixedSample, options: PreviewRenderer.Options([]))
      defer { mixedWindow.orderOut(nil) }
      let mixedText = try PreviewRenderer.recognizedText(mixedHost).joined(separator: " ")
      check(mixedText.contains("Not on plan"), "Pro row displays its Fable entitlement in a mixed section")

      let cached = try JSONDecoder().decode(AccountQuotaWindow.self, from: Data("""
        {"key":"credits","label":"Credits","kind":"balance","remaining":4,"status":"cached","sampledAt":"2026-09-01T12:00:00Z","usedPercent":20}
        """.utf8))
      let marker = AccountFormatting.cachedSample(status: cached.status, sampledAt: cached.sampledAt)!
      check(AmountRow(window: cached).sub?.contains(marker) == true, "amount view shows retained window sample")
      check(MeterView(key: "cached", window: cached, sampledAt: "2026-10-15T12:00:00Z").helpText.contains(marker), "compact tooltip uses retained window time")
      let undated = try JSONDecoder().decode(AccountQuotaWindow.self, from: Data("{\"key\":\"credits\",\"label\":\"Credits\",\"status\":\"cached\"}".utf8))
      check(AmountRow(window: undated).sub?.contains("Sample time unavailable") == true
        && MeterView(key: "undated", window: undated, sampledAt: sample.updatedAt).helpText.contains("Sample time unavailable"), "cached views never borrow account time")

      check(MeterView(key: "pending", window: undated, sampledAt: sample.updatedAt, pendingReset: Date()).helpText.contains("Sample time unavailable"), "reset-pending cached tooltip keeps unknown window sample")
      var cachedMoney = account("cached-money", provider: "cursor")
      cachedMoney["status"] = "ok"
      let cachedMoneyWindowJSON: [String: Any] = [
        "key": "onDemand", "label": "On-demand usage", "kind": "extra_usage",
        "used": 12.34, "unit": "USD", "unlimited": true, "enabled": true,
        "status": "cached", "sampledAt": "2026-09-01T12:00:00Z",
      ]
      cachedMoney["windows"] = [cachedMoneyWindowJSON]
      let cachedMoneySample = try dashboard([cachedMoney])
      let moneyWindow = try JSONDecoder().decode(AccountQuotaWindow.self,
        from: JSONSerialization.data(withJSONObject: cachedMoneyWindowJSON))
      let cachedMark = AccountFormatting.cachedSample(status: moneyWindow.status, sampledAt: moneyWindow.sampledAt)!
      let moneyText = moneyWindow.glanceText(provider: "cursor")
      let shown = cachedMoneySample.accounts[0].glanceWindows.map(\.key)
      check(moneyText != nil && shown == ["onDemand"],
        "the collapsed money row shows its only window as an amount: \(shown)")
      AlignmentProbe.frames = [:]
      let (moneyHost, _, moneyWindowHandle) = PreviewRenderer.host(cachedMoneySample, options: PreviewRenderer.Options([]))
      let moneyDrawn = try PreviewRenderer.recognizedText(moneyHost).joined(separator: " ")
      moneyWindowHandle.orderOut(nil)
      let moneyHelp = GlanceText(window: moneyWindow, label: moneyWindow.label, text: moneyText ?? "").help
      check(moneyHelp.contains(cachedMark), "collapsed money tooltip names its cached sample: \(moneyHelp) \(moneyDrawn)")

      let prefs = TrayPreferences(defaults: UserDefaults(suiteName: "aac-review-r2")!, persist: false)
      prefs.menuBarProvider = "antigravity"
      let menu = MenuBarState()
      var active = account("active")
      active["isActive"] = true
      menu.snapshot = MenuBarSnapshot(dashboard: try dashboard([active]), refreshFailed: true)
      check(menu.reading(prefs) != nil && menu.toolTip(prefs).contains("last sample"), "failed refresh retains number and marks tooltip")
      menu.snapshot.signInActive = true
      menu.snapshot.signInHelp = "Signed out"
      check(menu.reading(prefs) == nil && menu.toolTip(prefs).contains("Signed out") && !menu.toolTip(prefs).contains("last sample"), "sign-out removes old number and sample tooltip")

      let folder = FileManager.default.temporaryDirectory.appendingPathComponent("aac-r2-\(UUID().uuidString)")
      defer { try? FileManager.default.removeItem(at: folder) }
      let model = AccountsViewModel(preview: sample, session: ConnectionSession(fileURL: folder.appendingPathComponent("connection.json")))
      model.handleSignedOut(SignedOutNote(reason: "device_revoked", at: sample.updatedAt))
      check(model.dashboard == nil && model.menuBar.snapshot.dashboard == nil, "final remote sign-out clears Settings facts and menu sample")
      let disconnected = BarConnection(baseURL: URL(string: "http://127.0.0.1")!, username: "fixture", password: "fixture-only")
        .signingOut(SignedOutNote(reason: "disconnected", at: sample.updatedAt, disconnectTold: false, credentialKind: "password"))
      let file = folder.appendingPathComponent("connection.json")
      try ConnectionStore.write(disconnected, to: file)
      let relaunched = AccountsViewModel(session: ConnectionSession(fileURL: file))
      check(relaunched.signIn.disconnectedCredential == "password" && !relaunched.signIn.disconnectTold, "relaunch restores Disconnect credential kind and outcome")
      let signInHost = try PreviewRenderer.signInHost(model: relaunched.signIn, appearance: "light")
      let disconnectedText = try PreviewRenderer.recognizedText(signInHost).joined(separator: " ").lowercased()
      signInHost.window?.orderOut(nil)
      check(disconnectedText.contains("saved password") && !disconnectedText.contains("forgot its device key") && !disconnectedText.contains("revoked it"), "password Disconnect uses password wording")
    } catch { failures.append("view check error: \(error)") }
    do { try AntigravityTrayCheck.run(check) } catch { failures.append("Antigravity view check error: \(error)") }
    do { try openCodeKeyRows(check) } catch { failures.append("OpenCode Go rows check error: \(error)") }
    do { try mistralAccountRows(check) } catch { failures.append("Mistral Vibe rows check error: \(error)") }
    do { try nexusAccountRows(check) } catch { failures.append("Nexus rows check error: \(error)") }
    if failures.isEmpty { print("PASS native review row, tooltip and sign-out checks") }
    else { for failure in failures { print("FAIL \(failure)") } }
    exit(failures.isEmpty ? 0 : 1)
  }

  static func openCodeKeyRows(_ check: (Bool, String) -> Void) throws {
    let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
      .deletingLastPathComponent().appendingPathComponent("Tests/Fixtures/opencode-three-keys.json")
    for label in ["Key beadcafe", "OpenCode Go beadcafe"] {
      var object = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
      var accounts = object["accounts"] as! [[String: Any]]
      for index in accounts.indices where accounts[index]["id"] as? String == "opencode-go:usage:beadcafe" {
        accounts[index]["label"] = label
      }
      object["accounts"] = accounts
      let sample = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
      AlignmentProbe.frames = [:]
      let (host, _, window) = PreviewRenderer.host(sample, options: PreviewRenderer.Options([]))
      defer { window.orderOut(nil) }
      let text = try PreviewRenderer.recognizedText(host).joined(separator: " ")
      let rows = ["opencode-go:usage:beadcafe", "opencode-go:acct:52f3251b", "opencode-go:acct:2e034ec2"]
      check(rows.allSatisfy { AlignmentProbe.frames["row|provider|opencode-go|\($0)"] != nil }
        && AlignmentProbe.frames["row|provider|opencode-go"] == nil, "three OpenCode Go rows render (\(label))")
      check(text.contains("beadcafe") && text.contains("Account 2") && text.contains("Account 3") && !text.contains(" of 3"),
        "each OpenCode Go row shows its whole name (\(label)): \(text)")
      var singleAccounts = accounts
      for index in singleAccounts.indices where singleAccounts[index]["id"] as? String != "opencode-go:usage:beadcafe" {
        singleAccounts[index]["trayHidden"] = true
      }
      object["accounts"] = singleAccounts
      let single = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
      AlignmentProbe.frames = [:]
      let (singleHost, _, singleWindow) = PreviewRenderer.host(single, options: PreviewRenderer.Options([]))
      defer { singleWindow.orderOut(nil) }
      let singleText = try PreviewRenderer.recognizedText(singleHost).joined(separator: " ")
      check(AlignmentProbe.frames["row|provider|opencode-go|opencode-go:usage:beadcafe"] != nil
        && AlignmentProbe.frames["row|provider|opencode-go"] == nil
        && singleText.contains("beadcafe"),
        "one visible OpenCode Go key row keeps its digest (\(label)): \(singleText)")
    }
  }

  static func mistralAccountRows(_ check: (Bool, String) -> Void) throws {
    let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
      .deletingLastPathComponent().appendingPathComponent("Tests/Fixtures/opencode-three-keys.json")
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
    let updatedAt = object["updatedAt"] as? String ?? "2026-12-31T00:00:00Z"
    let accounts: [[String: Any]] = [
      [
        "id": "mistral:acct:first", "provider": "mistral", "providerLabel": "Mistral Vibe",
        "label": "first@example.com", "email": NSNull(), "plan": "Individual", "platform": "ubuntu",
        "source": "Native quota", "status": "ok", "message": NSNull(), "sampledAt": updatedAt, "fetchedAt": updatedAt, "isActive": false,
        "capabilities": ["claudePlatforms": []],
        "windows": [
          ["key": "vibe-monthly", "label": "Vibe monthly", "kind": "rate_limit", "usedPercent": 0.01, "used": 0.02, "limit": 299.8, "unit": "USD", "resetAt": "2027-01-28T00:00:00Z", "status": "ok", "sampledAt": updatedAt],
          ["key": "api-monthly", "label": "API monthly", "kind": "spend", "usedPercent": 0.0, "used": 0.0, "limit": 30.0, "unit": "USD", "resetAt": "2027-01-28T00:00:00Z", "status": "ok", "sampledAt": updatedAt],
        ],
      ],
      [
        "id": "mistral:acct:second", "provider": "mistral", "providerLabel": "Mistral Vibe",
        "label": "second@example.com", "email": NSNull(), "plan": "Individual", "platform": "ubuntu",
        "source": "Native quota", "status": "ok", "message": NSNull(), "sampledAt": updatedAt, "fetchedAt": updatedAt, "isActive": false,
        "capabilities": ["claudePlatforms": []],
        "windows": [
          ["key": "vibe-monthly", "label": "Vibe monthly", "kind": "rate_limit", "usedPercent": 0.37, "used": 1.11, "limit": 299.8, "unit": "USD", "resetAt": "2027-01-31T00:00:00Z", "status": "ok", "sampledAt": updatedAt],
          ["key": "api-monthly", "label": "API monthly", "kind": "spend", "usedPercent": 0.0, "used": 0.0, "limit": 14.99, "unit": "USD", "resetAt": "2027-01-31T00:00:00Z", "status": "ok", "sampledAt": updatedAt],
        ],
      ],
    ]
    object["accounts"] = accounts
    let sample = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
    AlignmentProbe.frames = [:]
    let (host, _, window) = PreviewRenderer.host(sample, options: PreviewRenderer.Options([]))
    defer { window.orderOut(nil) }
    let text = try PreviewRenderer.recognizedText(host).joined(separator: " ")
    let rows = ["mistral:acct:first", "mistral:acct:second"]
    check(rows.allSatisfy { AlignmentProbe.frames["row|provider|mistral|\($0)"] != nil }
      && AlignmentProbe.frames["row|provider|mistral"] == nil, "two Mistral Vibe rows render")
    check(text.contains("first") && text.contains("second")
      && text.range(of: #"\b1 of 2\b"#, options: .regularExpression) == nil,
      "each Mistral Vibe row shows its own name: \(text)")
    var singleAccounts = accounts
    singleAccounts[1]["trayHidden"] = true
    object["accounts"] = singleAccounts
    let single = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
    AlignmentProbe.frames = [:]
    let (singleHost, _, singleWindow) = PreviewRenderer.host(single, options: PreviewRenderer.Options([]))
    defer { singleWindow.orderOut(nil) }
    let singleText = try PreviewRenderer.recognizedText(singleHost).joined(separator: " ")
    check(AlignmentProbe.frames["row|provider|mistral|mistral:acct:first"] != nil
      && AlignmentProbe.frames["row|provider|mistral"] == nil
      && singleText.contains("first"),
      "one visible Mistral Vibe row keeps its account label: \(singleText)")
  }

  static func nexusAccountRows(_ check: (Bool, String) -> Void) throws {
    let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
      .deletingLastPathComponent().appendingPathComponent("Tests/Fixtures/opencode-three-keys.json")
    var object = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as! [String: Any]
    let updatedAt = object["updatedAt"] as? String ?? "2026-12-31T00:00:00Z"
    let accounts: [[String: Any]] = [
      [
        "id": "nexus:acct:home", "provider": "nexus", "providerLabel": "Nexus",
        "label": "Home", "email": "home@example.com", "plan": "pro", "platform": "ubuntu",
        "source": "Native quota", "status": "ok", "message": NSNull(), "sampledAt": updatedAt, "fetchedAt": updatedAt, "isActive": false,
        "capabilities": ["claudePlatforms": []],
        "windows": [
          ["key": "5h", "label": "5 hours", "kind": "rate_limit", "usedPercent": 12.5, "remainingPercent": 87.5, "windowMinutes": 300.0, "resetAt": "2027-01-02T22:00:00Z", "status": "ok", "sampledAt": updatedAt],
          ["key": "monthly", "label": "Monthly", "kind": "rate_limit", "usedPercent": 3.25, "remainingPercent": 96.75, "resetAt": "2027-02-02T17:00:00Z", "status": "ok", "sampledAt": updatedAt],
        ],
      ],
      [
        "id": "nexus:acct:work", "provider": "nexus", "providerLabel": "Nexus",
        "label": "Work", "email": "work@example.com", "plan": "pro", "platform": "ubuntu",
        "source": "Native quota", "status": "ok", "message": NSNull(), "sampledAt": updatedAt, "fetchedAt": updatedAt, "isActive": false,
        "capabilities": ["claudePlatforms": []],
        "windows": [
          ["key": "5h", "label": "5 hours", "kind": "rate_limit", "usedPercent": 100.0, "remainingPercent": 0.0, "windowMinutes": 300.0, "resetAt": "2027-01-02T22:00:00Z", "status": "ok", "sampledAt": updatedAt],
          ["key": "monthly", "label": "Monthly", "kind": "rate_limit", "usedPercent": 62.0, "remainingPercent": 38.0, "resetAt": "2027-02-02T17:00:00Z", "status": "ok", "sampledAt": updatedAt],
        ],
      ],
      [
        "id": "nexus:acct:backup", "provider": "nexus", "providerLabel": "Nexus",
        "label": "Backup", "email": NSNull(), "plan": NSNull(), "platform": "ubuntu",
        "source": "Native quota", "status": "unavailable", "message": "Account usage is temporarily unavailable.", "sampledAt": NSNull(), "fetchedAt": updatedAt, "isActive": false,
        "capabilities": ["claudePlatforms": []],
        "windows": [],
      ],
    ]
    object["accounts"] = accounts
    let sample = try JSONDecoder().decode(AccountDashboard.self, from: JSONSerialization.data(withJSONObject: object))
    AlignmentProbe.frames = [:]
    let (host, _, window) = PreviewRenderer.host(sample, options: PreviewRenderer.Options([]))
    defer { window.orderOut(nil) }
    let text = try PreviewRenderer.recognizedText(host).joined(separator: " ")
    let rows = ["nexus:acct:home", "nexus:acct:work", "nexus:acct:backup"]
    check(rows.allSatisfy { AlignmentProbe.frames["row|provider|nexus|\($0)"] != nil }
      && AlignmentProbe.frames["row|provider|nexus"] == nil, "three Nexus rows render")
    check(text.contains("home") && text.contains("work") && text.contains("Backup"),
      "each Nexus row shows its state and label: \(text)")
    if let shotDir = ProcessInfo.processInfo.environment["AAC_NEXUS_SCREENSHOT_DIR"], !shotDir.isEmpty {
      try FileManager.default.createDirectory(atPath: shotDir, withIntermediateDirectories: true)
      try PreviewRenderer.writePNG(host, to: shotDir + "/macos-nexus-light.png")
      let (darkHost, _, darkWindow) = PreviewRenderer.host(sample, options: PreviewRenderer.Options(["--dark"]))
      defer { darkWindow.orderOut(nil) }
      try PreviewRenderer.writePNG(darkHost, to: shotDir + "/macos-nexus-dark.png")
    }
  }
}
