import SwiftUI
import AppKit
import Combine
import CCSBarCore

@MainActor
final class AccountsViewModel: ObservableObject {
  let menuBar = MenuBarState()
  var panelOpen = true
  private func publish() {
    if panelOpen { objectWillChange.send() }
  }
  private var _dashboard: AccountDashboard?
  private(set) var dashboard: AccountDashboard? {
    get { _dashboard }
    set { publish(); _dashboard = newValue }
  }
  private var _isRefreshing = false
  private(set) var isRefreshing: Bool {
    get { _isRefreshing }
    set { publish(); _isRefreshing = newValue }
  }
  @Published private(set) var busyAction: String?
  private var _message: String?
  private(set) var message: String? {
    get { _message }
    set { publish(); _message = newValue }
  }
  private var _connection: BarConnection?
  private(set) var connection: BarConnection? {
    get { _connection }
    set { publish(); _connection = newValue }
  }
  private var _connected = false
  private(set) var connected: Bool {
    get { _connected }
    set { publish(); _connected = newValue }
  }
  private var _lastSyncedAt: Date?
  private(set) var lastSyncedAt: Date? {
    get { _lastSyncedAt }
    set { publish(); _lastSyncedAt = newValue }
  }
  var lastShown: [String: Double] = [:]
  var hasOpenedThisSession = false
  let isPreview: Bool
  let session: ConnectionSession
  private var client: AccountsClient? { session.client }
  let signIn = SignInModel()
  @Published private(set) var connectionCheck: AuthCheck?
  @Published private(set) var checkingConnectionInfo = false
  private var _statusFlash: String?
  private(set) var statusFlash: String? {
    get { _statusFlash }
    set { publish(); _statusFlash = newValue }
  }
  @Published private(set) var listEntrance: OpenContext?
  @Published private(set) var listGeneration = 0
  private var signInWatch: [AnyCancellable] = []
  private var connectionGeneration = 0 {
    didSet {
      cardRead?.cancel()
      cardRead = nil
      cards = []
    }
  }
  @Published private(set) var cards: [TrayCard] = []
  private var cardRead: Task<Void, Never>?

  private var retryingMigration = false
  private var pendingResets = Set<String>()
  private var timer: Timer?
  @Published private(set) var openProgress: [String: ClaudeOpenProgress] = [:]
  private let openCoordinator = ClaudeOpenCoordinator()
  private let openPolling = ClaudeOpenPolling()

  init(previewWithoutConnection: Bool) {
    isPreview = true
    session = ConnectionSession(fileURL: FileManager.default.temporaryDirectory
      .appendingPathComponent("aac-preview-\(UUID().uuidString)/accounts-connection.json"))
    watchSignIn()
    signIn.holdsState = true
    signIn.showFirstRun()
  }

  init(preview: AccountDashboard? = nil, session: ConnectionSession? = nil) {
    self.session = session ?? ConnectionSession()
    if let preview {
      isPreview = true
      dashboard = preview
      connected = true
      lastSyncedAt = AccountFormatting.date(preview.updatedAt)
      watchSignIn()
      syncMenuBar()
      return
    }
    isPreview = false
    watchSignIn()
    configure()
    configureRefreshTimer(60)
  }

  private func watchSignIn() {
    signIn.owner = self
    signInWatch = [
      signIn.$active.removeDuplicates().sink { [weak self] _ in self?.signInChanged() },
      signIn.$state.removeDuplicates().sink { [weak self] _ in self?.signInChanged() },
      signIn.$repair.removeDuplicates().sink { [weak self] _ in self?.signInChanged() },
    ]
  }

  private func signInChanged() {
    syncMenuBar()
    publish()
  }

  func syncMenuBar() {
    menuBar.snapshot = MenuBarSnapshot(dashboard: _dashboard, refreshFailed: !connected && _dashboard != nil, signInActive: signIn.active,
      signInRepair: signIn.repair, signInHelp: signIn.menuBarHelp)
  }

  var deviceName: String { session.deviceName }

  private func configureRefreshTimer(_ interval: TimeInterval) {
    if timer?.timeInterval == interval { return }
    timer?.invalidate()
    timer = Timer.scheduledTimer(withTimeInterval: interval, repeats: true) { [weak self] _ in
      Task { @MainActor in await self?.tick() }
    }
    timer?.tolerance = max(0.5, interval * 0.1)
  }

  func menuBarReading(_ prefs: TrayPreferences) -> MenuBarReading? {
    guard !signIn.active || signIn.repair else { return nil }
    return MenuBarReading.make(dashboard: dashboard, provider: prefs.menuBarProvider, mode: prefs.menuBarMode,
      claudeAccountID: prefs.menuBarClaudeAccountID)
  }

  var needsConnection: Bool { signIn.active }

  func configure() {
    openProgress = [:]
    connected = false
    do {
      try session.load()
      connection = session.connection
      message = nil
      guard let saved = session.connection else { signIn.showFirstRun(); return }
      if saved.isPaired {
        Task { await refresh() }
      } else if saved.hasPassword {
        signIn.startSecuring()
      } else if let note = saved.signedOut {
        if note.reason == "disconnected" {
          signIn.showDisconnected(at: AccountFormatting.date(note.at) ?? Date(), told: note.disconnectTold == true, address: saved.baseURL.absoluteString, credentialKind: note.credentialKind)
        } else {
          signIn.showSignedOut(note, connection: saved)
        }
      }
    } catch {
      session.clear()
      connection = nil
      let exists = FileManager.default.fileExists(atPath: session.fileURL.path)
      signIn.showFirstRun()
      message = exists ? error.localizedDescription : nil
    }
  }

  func tick() async {
    reevaluateResets()
    if signIn.active && !signIn.repair { reloadIfDeployed() }
    else if client == nil { configure() }
    else { await refresh() }
  }

  private func reloadIfDeployed() {
    guard !signIn.busy, ![.pairing, .securing, .success].contains(signIn.state),
      let saved = try? BarConnection.load(from: session.fileURL), saved.isPaired || saved.hasPassword,
      saved.deviceToken != connection?.deviceToken || saved.password != connection?.password || connection == nil
    else { return }
    signIn.dismiss()
    configure()
  }


  func didPair(flash: String) {
    connectionGeneration += 1
    openProgress = [:]
    connection = session.connection
    connected = false
    message = nil
    var context = OpenContext()
    context.firstOpen = true
    context.animate = !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    listEntrance = context
    listGeneration += 1
    flashStatus(flash)
    Task { await refresh() }
  }

  func didKeepPassword() {
    connection = session.connection
    Task { await refresh() }
  }

  func cancelRepair() {
    connection = session.connection
  }

  func beginRepair() {
    guard let connection = session.connection else { signIn.showFirstRun(); return }
    signIn.lastSyncedAt = lastSyncedAt
    signIn.beginRepair(connection: connection)
  }

  func beginChangeAddress() {
    guard let connection = session.connection else { signIn.showFirstRun(); return }
    signIn.lastSyncedAt = lastSyncedAt
    signIn.beginChangeAddress(connection: connection)
  }

  func pairNow() {
    guard session.connection?.hasPassword == true else { beginRepair(); return }
    signIn.startSecuring()
  }

  func disconnect() {
    guard !isPreview else { return }
    let address = session.connection?.baseURL.absoluteString ?? ""
    Task { @MainActor in
      let told = await session.disconnect()
      connectionGeneration += 1
      connection = session.connection
      dashboard = nil
      connected = false
      openProgress = [:]
      message = nil
      recordStatus(connected: false)
      syncMenuBar()
      signIn.showDisconnected(at: Date(), told: told, address: address, credentialKind: session.connection?.signedOut?.credentialKind)
    }
  }

  func handleSignedOut(_ note: SignedOutNote) {
    session.signOut(note)
    connectionGeneration += 1
    connection = session.connection
    openProgress = [:]
    message = nil
    if let restored = session.connection, restored.hasPassword {
      Task { await refresh() }
      return
    }
    dashboard = nil
    connected = false
    recordStatus(connected: false)
    syncMenuBar()
    signIn.lastSyncedAt = lastSyncedAt
    if let saved = session.connection { signIn.showSignedOut(note, connection: saved) } else { signIn.showFirstRun() }
  }

  private func fail(_ error: Error) {
    if case BarClientError.signedOut(let note) = error { handleSignedOut(note) } else { message = error.localizedDescription }
  }

  private func flashStatus(_ text: String) {
    statusFlash = text
    Task { @MainActor in
      try? await Task.sleep(nanoseconds: 3_000_000_000)
      if statusFlash == text { statusFlash = nil }
    }
  }

  func previewPaired(_ example: BarConnection, check: AuthCheck?) {
    guard isPreview else { return }
    connection = example
    connectionCheck = check
  }

  func panelOpened() { listEntrance = nil }

  func readConnectionInfo() {
    guard !isPreview, let base = session.connection?.baseURL, !checkingConnectionInfo else { return }
    checkingConnectionInfo = true
    Task { @MainActor in
      let probe = DashboardProbe(baseURL: base)
      let answer = await bounded(10) { try? await probe.check() } ?? nil
      connectionCheck = answer
      checkingConnectionInfo = false
    }
  }

  func previewReplace(_ value: AccountDashboard) {
    guard isPreview else { return }
    dashboard = value
    syncMenuBar()
  }

  private func refreshCards() {
    guard panelOpen, cardRead == nil, let client else { return }
    let generation = connectionGeneration
    cardRead = Task { [weak self] in
      let value = (try? await client.trayCards()) ?? []
      guard let self, !Task.isCancelled, generation == self.connectionGeneration else { return }
      self.cardRead = nil
      if value != self.cards { self.cards = value }
    }
  }

  func refresh(force: Bool = false) async {
    if !isPreview { refreshCards() }
    guard !isPreview, !isRefreshing, busyAction == nil, let client else { return }
    let generation = connectionGeneration
    isRefreshing = true
    var replaced = false
    var signedOut: SignedOutNote?
    do {
      let value = try await client.dashboard(refresh: force)
      guard value.schemaVersion == 1 else { throw BarClientError.decoding }
      if generation == connectionGeneration {
        dashboard = value
        pendingResets = value.pendingResetKeys()
        configureRefreshTimer(value.settings?.validatedInterval ?? 60)
        connected = true
        lastSyncedAt = Date()
        message = nil
        recordStatus(connected: true)
        do { try await session.maintain() } catch BarClientError.signedOut(let note) { signedOut = note } catch {}
        connection = session.connection
      } else { replaced = true }
    } catch BarClientError.signedOut(let note) {
      if generation == connectionGeneration { signedOut = note } else { replaced = true }
    } catch {
      if generation == connectionGeneration {
        connected = false
        message = ConnectionCheckError.isInsecureAddressBlock(error) ? SignInCopy.useNumericAddress : error.localizedDescription
        recordStatus(connected: false)
      } else { replaced = true }
    }
    isRefreshing = false
    syncMenuBar()
    if let signedOut { handleSignedOut(signedOut); return }
    if replaced { await refresh(); return }
    await retryMigrationIfDue()
  }

  private func retryMigrationIfDue() async {
    guard !isPreview, !retryingMigration, !signIn.active, session.connection?.hasPassword == true, session.migrationDue
    else { return }
    retryingMigration = true
    defer { retryingMigration = false }
    switch await session.migrate() {
    case .secured, .pending:
      connectionGeneration += 1
      connection = session.connection
      flashStatus("Secured · this tray now signs in with a device key")
    case .needsPassword(let tries):
      if let saved = session.connection, saved.hasPassword {
        signIn.lastSyncedAt = lastSyncedAt
        signIn.showPasswordNeeded(connection: saved, triesLeft: tries)
      }
    case .keptPassword, .rateLimited:
      break
    }
  }

  func reevaluateResets() {
    guard let dashboard else { return }
    let now = dashboard.pendingResetKeys()
    guard now != pendingResets else { return }
    pendingResets = now
    syncMenuBar()
    publish()
  }

  private func recordStatus(connected: Bool) {
    let file = session.fileURL.deletingLastPathComponent().appendingPathComponent("native-status.json")
    let value: [String: Any] = [
      "connected": connected,
      "checkedAt": AccountFormatting.iso8601(Date()),
      "accountCount": dashboard?.accounts.count ?? 0,
      "providers": Array(Set(dashboard?.accounts.map(\.provider) ?? [])).sorted(),
    ]
    do {
      try JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]).write(to: file, options: .atomic)
      try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
    } catch {   }
  }

  var currentReadings: [String: Double] {
    var values: [String: Double] = [:]
    for account in dashboard?.visibleAccounts ?? [] {
      for window in account.visibleWindows where account.pendingReset(window) == nil {
        if let used = window.meterUsedPercent { values["\(account.id)|\(window.key)"] = used }
      }
    }
    return values
  }


  func openClaude(_ account: DashboardAccount, platform: String = "mac") {
    guard account.provider == "claude", let profile = account.capabilities.claudeProfileId,
      account.capabilities.claudePlatforms.contains(platform), let client else { return }
    guard openProgress[account.id]?.running != true, busyAction == nil else { return }
    let key = account.id
    let generation = connectionGeneration
    openProgress[key] = ClaudeOpenProgress(platform: platform, text: ClaudeOpenFlow.starting, finished: false, opened: false)
    Task { @MainActor in
      var outcome: ClaudeOpenProgress?
      var failure: String?
      do {
        outcome = try await ClaudeOpenFlow.run(client: client, coordinator: openCoordinator, profile: profile,
          platform: platform, polling: openPolling, sleep: { interval in
            try await Task.sleep(nanoseconds: UInt64(interval * 1_000_000_000))
            let current = await MainActor.run { self.connectionGeneration }
            guard generation == current else { throw CancellationError() }
          }, progress: { value in await self.report(key: key, generation: generation, value) })
      } catch BarClientError.signedOut(let note) {
        openProgress[key] = nil
        if generation == connectionGeneration { handleSignedOut(note) }
        return
      } catch { failure = error.localizedDescription }
      guard generation == connectionGeneration else { openProgress[key] = nil; return }
      guard let outcome else {
        openProgress[key] = nil
        if let failure { message = failure }
        return
      }
      if outcome.opened {
        await refresh()
        if generation == connectionGeneration { openProgress[key] = nil }
      } else {
        openProgress[key] = nil
        message = outcome.text
      }
    }
  }

  private func report(key: String, generation: Int, _ value: ClaudeOpenProgress) {
    guard generation == connectionGeneration else { return }
    openProgress[key] = value
  }

  func openDashboard() {
    guard let base = connection?.baseURL else { return }
    NSWorkspace.shared.open(base)
  }
}
