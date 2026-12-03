import Foundation

public enum ConnectionCheckError: LocalizedError, Equatable, Sendable {
  case invalidDetails
  case unreachable
  case notDashboard
  case rejectedLogin
  case rateLimited
  case signInNotSetUp
  case forbidden
  case sessionDropped
  case timedOut
  case cancelled
  case saveFailed
  case insecureAddress
  case notLocal
  case canonicalAddress
  case failed

  public var errorDescription: String? {
    switch self {
    case .invalidDetails: return "Enter an http or https dashboard address without a path, plus the dashboard username and password."
    case .unreachable: return "Could not reach a dashboard at that address."
    case .notDashboard: return "That address answered, but not as an AI Account Center dashboard."
    case .rejectedLogin: return "The dashboard did not accept that username and password."
    case .rateLimited: return "The dashboard is limiting sign-in attempts. Wait 15 minutes, then try again."
    case .signInNotSetUp: return "The dashboard rejected this sign-in. Check that its password sign-in is set up."
    case .forbidden: return "The dashboard rejected a sign-in from this address. Check the address."
    case .sessionDropped: return "The dashboard accepted the sign-in but did not keep the session. Try again."
    case .timedOut: return "The dashboard took too long to answer."
    case .cancelled: return "Connection check cancelled."
    case .saveFailed: return "The connection could not be saved."
    case .insecureAddress: return SignInCopy.useNumericAddress
    case .notLocal: return TransportSafetyError.notLocal.errorDescription
    case .canonicalAddress: return TransportSafetyError.redirect.errorDescription
    case .failed: return "The dashboard could not check this sign-in. Try again."
    }
  }

  public static func login(status: Int) -> ConnectionCheckError {
    switch status {
    case 401: return .rejectedLogin
    case 429: return .rateLimited
    case 400: return .signInNotSetUp
    case 403: return .forbidden
    case 300..<400, 404, 405: return .notDashboard
    default: return .failed
    }
  }

  public static func reason(_ error: Error, cancelled: Bool) -> ConnectionCheckError {
    if cancelled || error is CancellationError { return .cancelled }
    if let known = error as? ConnectionCheckError { return known }
    if let safety = error as? TransportSafetyError { return safety == .notLocal ? .notLocal : .canonicalAddress }
    if let url = error as? URLError {
      switch url.code {
      case .cancelled: return .cancelled
      case .timedOut: return .timedOut
      case .appTransportSecurityRequiresSecureConnection: return .insecureAddress
      default: return .unreachable
      }
    }
    if case BarClientError.nonHTTPResponse = error { return .notDashboard }
    return .failed
  }

  public static func isInsecureAddressBlock(_ error: Error) -> Bool {
    (error as? URLError)?.code == .appTransportSecurityRequiresSecureConnection
  }
}

public enum ConnectionStore {
  public static func candidate(baseURL: String, username: String, password: String) -> BarConnection? {
    guard let url = URL(string: baseURL.trimmingCharacters(in: .whitespacesAndNewlines)),
      BarConnection.isDashboardURL(url), !username.isEmpty, !password.isEmpty
    else { return nil }
    return BarConnection(baseURL: url, username: username, password: password)
  }

  static let authKeys: Set<String> = ["version", "baseURL", "username", "password", "deviceId", "deviceToken",
    "installId", "pairedAt", "signedOut"]

  public static func save(_ connection: BarConnection, to url: URL) throws {
    try write(connection, to: url)
  }

  public static func write(_ connection: BarConnection, to url: URL) throws {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    var data = try encoder.encode(connection)
    if let existing = try? Data(contentsOf: url),
      let saved = try? JSONSerialization.jsonObject(with: existing) as? [String: Any] {
      let others = saved.filter { !authKeys.contains($0.key) }
      if !others.isEmpty, var merged = try JSONSerialization.jsonObject(with: data) as? [String: Any] {
        merged.merge(others) { own, _ in own }
        data = try JSONSerialization.data(withJSONObject: merged, options: [.sortedKeys])
      }
    }
    try writePrivately(data, to: url)
    guard let back = try? BarConnection.load(from: url), back.deviceToken == connection.deviceToken,
      back.password == connection.password, back.baseURL == connection.baseURL
    else { throw ConnectionCheckError.saveFailed }
  }

  public static func writePrivately(_ data: Data, to url: URL) throws {
    let directory = url.deletingLastPathComponent()
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
      attributes: [.posixPermissions: 0o700])
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: directory.path)
    let temp = directory.appendingPathComponent(".\(url.lastPathComponent).\(UUID().uuidString).tmp")
    let descriptor = open(temp.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    guard descriptor >= 0 else { throw ConnectionCheckError.saveFailed }
    var written = 0
    let ok: Bool = data.withUnsafeBytes { buffer in
      guard let base = buffer.baseAddress else { return data.isEmpty }
      while written < buffer.count {
        let count = Darwin.write(descriptor, base + written, buffer.count - written)
        if count <= 0 { return false }
        written += count
      }
      return true
    }
    let synced = fchmod(descriptor, 0o600) == 0 && fsync(descriptor) == 0
    close(descriptor)
    guard ok, synced, rename(temp.path, url.path) == 0 else {
      unlink(temp.path)
      throw ConnectionCheckError.saveFailed
    }
  }

  public static func remove(_ url: URL) {
    try? FileManager.default.removeItem(at: url)
  }
}

public func bounded<T: Sendable>(_ seconds: TimeInterval, _ operation: @escaping @Sendable () async -> T) async -> T? {
  let gate = OnceGate()
  return await withCheckedContinuation { (continuation: CheckedContinuation<T?, Never>) in
    let work = Task {
      let value = await operation()
      if gate.claim() { continuation.resume(returning: value) }
    }
    Task {
      try? await Task.sleep(nanoseconds: UInt64(max(0, seconds) * 1_000_000_000))
      if gate.claim() {
        work.cancel()
        continuation.resume(returning: nil)
      }
    }
  }
}

final class OnceGate: @unchecked Sendable {
  private let lock = NSLock()
  private var claimed = false
  func claim() -> Bool {
    lock.lock()
    defer { lock.unlock() }
    if claimed { return false }
    claimed = true
    return true
  }
}

public enum MigrationOutcome: Sendable, Equatable {
  case secured
  case pending
  case keptPassword
  case needsPassword(triesLeft: Int?)
  case rateLimited(until: Date)
}

@MainActor
public final class ConnectionSession {
  public private(set) var connection: BarConnection?
  public private(set) var client: AccountsClient?
  public let fileURL: URL
  public var checkTimeout: TimeInterval = 15
  public var addressTimeout: TimeInterval = 10
  public var pairTimeout: TimeInterval = 20
  public var deviceCheckInterval: TimeInterval = 6 * 3600
  public var rollbackLifetime: TimeInterval = 24 * 3600
  public var resolver: @Sendable (String) -> [String] = { LocalNetwork.resolve($0) }
  public var now: () -> Date = { Date() }
  public lazy var deviceName: String = DashboardProbe.deviceName()
  public var appVersion: String? = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
  public private(set) var device: DeviceSelf?
  public private(set) var deviceCheckedAt: Date?
  public var discardTimeout: TimeInterval = 5
  public var migrationRetryInterval: TimeInterval = 3600
  private var rotationBlockedUntil: Date?
  private var migrationBlockedUntil: Date?
  private let makeTransport: @Sendable () -> BarHTTPTransport
  private var check: Task<AccountsClient, Error>?
  private var attemptInstallId: String?
  private var pairGeneration = 0
  private var pairsRunning = 0
  private var retiredClients: [AccountsClient] = []
  private var retirement: Task<Void, Never>?

  public init(fileURL: URL = BarConnection.configURL,
    makeTransport: @escaping @Sendable () -> BarHTTPTransport = { BarSessionTransport() }) {
    self.fileURL = fileURL
    self.makeTransport = makeTransport
  }

  public var isChecking: Bool { check != nil }
  public var rollbackURL: URL { BarConnection.rollbackURL(for: fileURL) }
  public var hasPendingRollback: Bool { FileManager.default.fileExists(atPath: rollbackURL.path) }
  public var isPairing: Bool { pairsRunning > 0 }
  public var isRetiringKey: Bool { !retiredClients.isEmpty }
  public var migrationDue: Bool { migrationBlockedUntil.map { $0 <= now() } ?? true }

  public func load() throws {
    let saved = try BarConnection.load(from: fileURL)
    connection = saved
    client = saved.isSignedOut ? nil : AccountsClient(connection: saved, transport: makeTransport())
    device = nil
    deviceCheckedAt = nil
  }

  public func clear() {
    connection = nil
    client = nil
    device = nil
    deviceCheckedAt = nil
  }

  public func cancelCheck() {
    check?.cancel()
    pairGeneration += 1
    if pairsRunning > 0 { attemptInstallId = UUID().uuidString }
  }

  public func finishRetiring() async { await retirement?.value }

  private func attemptInstall() -> String {
    let working = connection?.isPaired == true ? connection?.installId?.lowercased() : nil
    if let id = attemptInstallId, id.lowercased() != working { return id }
    let id = working == nil ? (connection?.installId ?? UUID().uuidString) : UUID().uuidString
    attemptInstallId = id
    return id
  }

  private func discard(_ unused: AccountsClient) async {
    _ = await bounded(discardTimeout) { (try? await unused.disconnectDevice()) != nil }
  }

  private func revokeRetired() async {
    for old in retiredClients {
      let done = await bounded(pairTimeout) {
        do { try await old.disconnectDevice(); return true } catch BarClientError.signedOut { return true }
        catch { return false }
      } ?? false
      if done { retiredClients.removeAll { $0 === old } }
    }
  }

  private func restoreFile(_ previous: Data?) {
    if let previous { try? ConnectionStore.writePrivately(previous, to: fileURL) } else { ConnectionStore.remove(fileURL) }
  }

  private func iso(_ date: Date) -> String { ISO8601DateFormatter().string(from: date) }


  public func change(baseURL: String, username: String, password: String) async -> String? {
    guard check == nil else { return "A connection check is already running." }
    let unchanged = connection == nil ? "Nothing was saved." : "The saved connection was not changed."
    guard let candidate = ConnectionStore.candidate(baseURL: baseURL, username: username, password: password) else {
      return ConnectionCheckError.invalidDetails.errorDescription
    }
    let verifying = AccountsClient(connection: candidate, transport: makeTransport())
    let limit = UInt64(max(0, checkTimeout) * 1_000_000_000)
    let task = Task<AccountsClient, Error> {
      try await withThrowingTaskGroup(of: Void.self) { group in
        group.addTask { try await verifying.verify() }
        group.addTask {
          try await Task.sleep(nanoseconds: limit)
          throw ConnectionCheckError.timedOut
        }
        defer { group.cancelAll() }
        try await group.next()
      }
      return verifying
    }
    check = task
    defer { check = nil }
    do {
      let verified = try await task.value
      if task.isCancelled { throw CancellationError() }
      do { try ConnectionStore.save(candidate, to: fileURL) } catch {
        return "\(ConnectionCheckError.saveFailed.errorDescription ?? "") \(unchanged)"
      }
      connection = candidate
      client = verified
      device = nil
      return nil
    } catch {
      return "\(ConnectionCheckError.reason(error, cancelled: task.isCancelled).errorDescription ?? "") \(unchanged)"
    }
  }


  public func checkAddress(_ raw: String) async -> AddressCheck {
    guard let url = DashboardProbe.normalize(raw) else { return .invalid }
    let probe = DashboardProbe(baseURL: url, transport: makeTransport())
    let resolver = self.resolver
    return await bounded(addressTimeout) { await probe.checkAddress(resolver: resolver) } ?? .unreachable(url)
  }

  public func pair(url: URL, username: String, password: String) async -> PairOutcome {
    await pair(url: url, username: username, password: password, generation: pairGeneration)
  }

  private func pair(url: URL, username: String, password: String, generation: Int) async -> PairOutcome {
    guard generation == pairGeneration else { return .cancelled }
    pairsRunning += 1
    defer { pairsRunning -= 1 }
    let probe = DashboardProbe(baseURL: url, transport: makeTransport())
    let installId = attemptInstall()
    let name = deviceName, version = appVersion
    guard let answer = await bounded(pairTimeout, {
      do { return Optional(try await probe.pair(username: username, password: password, installId: installId,
        deviceName: name, appVersion: version)) }
      catch let safety as TransportSafetyError { return .failure(PairRefusal(status: 0, code: safety == .notLocal ? "local_http_refused" : "redirect_refused")) }
      catch { return nil }
    }) ?? nil else { return generation == pairGeneration ? .refused(.unreachable(url)) : .cancelled }
    switch answer {
    case .success(let paired):
      let candidate = BarConnection(baseURL: url, username: username, deviceId: paired.deviceId,
        deviceToken: paired.token, installId: installId, pairedAt: paired.pairedAt ?? iso(now()))
      let verifying = AccountsClient(connection: candidate, transport: makeTransport())
      guard generation == pairGeneration else {
        await discard(verifying)
        return .cancelled
      }
      let verification = await bounded(pairTimeout) {
        do { return Result<DeviceSelf, Error>.success(try await verifying.deviceSelf()) }
        catch { return .failure(error) }
      }
      guard case .success(let me) = verification else {
        await discard(verifying)
        guard generation == pairGeneration else { return .cancelled }
        if case .failure(let safety as TransportSafetyError) = verification {
          return .failed(safety.localizedDescription, field: nil)
        }
        return .failed(SignInCopy.notConfirmed, field: nil)
      }
      guard generation == pairGeneration else {
        await discard(verifying)
        return .cancelled
      }
      let previousFile = try? Data(contentsOf: fileURL)
      do { try ConnectionStore.write(candidate, to: fileURL) } catch {
        restoreFile(previousFile)
        await discard(verifying)
        return .failed(SignInCopy.saveFailed, field: nil)
      }
      let replaced = connection?.isPaired == true ? client : nil
      ConnectionStore.remove(rollbackURL)
      connection = candidate
      client = verifying
      device = me
      deviceCheckedAt = now()
      attemptInstallId = nil
      if let replaced {
        retiredClients.append(replaced)
        let earlier = retirement
        retirement = Task {
          await earlier?.value
          await self.revokeRetired()
        }
      }
      return .paired(candidate, me)
    case .failure(let refusal):
      guard generation == pairGeneration else { return .cancelled }
      if [404, 405].contains(refusal.status) {
        if let failure = await change(baseURL: url.absoluteString, username: username, password: password) {
          return .failed(failure, field: nil)
        }
        return .unsupported
      }
      return await outcome(refusal, url: url)
    }
  }

  public func setupAndPair(url: URL, username: String, password: String, setupCode: String?) async -> PairOutcome {
    let generation = pairGeneration
    pairsRunning += 1
    defer { pairsRunning -= 1 }
    let probe = DashboardProbe(baseURL: url, transport: makeTransport())
    guard let answer = await bounded(pairTimeout, {
      do { return Result<PairRefusal?, Error>.success(try await probe.setup(username: username, password: password,
        setupCode: setupCode)) }
      catch let safety as TransportSafetyError { return .success(PairRefusal(status: 0, code: safety == .notLocal ? "local_http_refused" : "redirect_refused")) }
      catch { return .failure(error) }
    }), case .success(let refusal) = answer else {
      return generation == pairGeneration ? .refused(.unreachable(url)) : .cancelled
    }
    guard generation == pairGeneration else { return .cancelled }
    guard let refusal else { return await pair(url: url, username: username, password: password, generation: generation) }
    switch (refusal.status, refusal.code) {
    case (403, "setup_code_required"), (403, "setup_code_invalid"): return .setupCode(triesLeft: refusal.triesLeft)
    case (409, "already_configured"): return .alreadyConfigured
    case (409, "managed_by_env"): return .failed(SignInCopy.managedByEnv, field: nil)
    case (400, "invalid_username"): return .failed(SignInCopy.usernameRule, field: "user")
    case (400, "weak_password"):
      return .failed(refusal.reason == "too_long" ? SignInCopy.passwordLong : SignInCopy.passwordShort, field: "pass")
    default: return await outcome(refusal, url: url)
    }
  }

  private func outcome(_ refusal: PairRefusal, url: URL) async -> PairOutcome {
    switch (refusal.status, refusal.code) {
    case (0, "local_http_refused"): return .refused(.notLocal(url, seenAs: nil))
    case (0, "redirect_refused"): return .refused(.canonicalAddress(url))
    case (401, _): return .wrongPassword(triesLeft: refusal.triesLeft)
    case (429, _): return .rateLimited(until: now().addingTimeInterval(max(1, refusal.retryAfter ?? 900)))
    case (403, "secure_transport_required"):
      let again = await checkAddress(url.absoluteString)
      if case .ready = again { return .refused(.pairingOff(url)) }
      return .refused(again)
    case (409, "auth_not_configured"): return .failed(SignInCopy.signInOff, field: nil)
    case (409, "too_many_devices"): return .failed(SignInCopy.tooManyDevices, field: nil)
    case (503, _): return .failed(SignInCopy.storeUnavailable, field: nil)
    case (403, _): return .refused(.notDashboard(url))
    default: return .failed(SignInCopy.failed, field: nil)
    }
  }


  public func migrate() async -> MigrationOutcome {
    guard let old = connection, old.hasPassword, let password = old.password else { return .keptPassword }
    guard migrationDue else { return .keptPassword }
    let probe = DashboardProbe(baseURL: old.baseURL, transport: makeTransport())
    let installId = attemptInstall()
    let name = deviceName, version = appVersion
    let retryLater = now().addingTimeInterval(migrationRetryInterval)
    guard let answer = await bounded(pairTimeout, {
      do { return Optional(try await probe.pair(username: old.username, password: password, installId: installId,
        deviceName: name, appVersion: version)) }
      catch let safety as TransportSafetyError { return .failure(PairRefusal(status: 0, code: safety == .notLocal ? "local_http_refused" : "redirect_refused")) }
      catch { return nil }
    }) ?? nil else {
      migrationBlockedUntil = retryLater
      return .keptPassword
    }
    switch answer {
    case .failure(let refusal):
      switch refusal.status {
      case 401:
        migrationBlockedUntil = retryLater
        return .needsPassword(triesLeft: refusal.triesLeft)
      case 429:
        let until = now().addingTimeInterval(max(1, refusal.retryAfter ?? 900))
        migrationBlockedUntil = until
        return .rateLimited(until: until)
      default:
        migrationBlockedUntil = retryLater
        return .keptPassword
      }
    case .success(let paired):
      let next = BarConnection(baseURL: old.baseURL, username: old.username, deviceId: paired.deviceId,
        deviceToken: paired.token, installId: installId, pairedAt: paired.pairedAt ?? iso(now()))
      let issued = AccountsClient(connection: next, transport: makeTransport())
      guard let v1 = try? Data(contentsOf: fileURL), (try? ConnectionStore.writePrivately(v1, to: rollbackURL)) != nil else {
        migrationBlockedUntil = retryLater
        await discard(issued)
        return .keptPassword
      }
      do { try ConnectionStore.write(next, to: fileURL) } catch {
        try? ConnectionStore.writePrivately(v1, to: fileURL)
        ConnectionStore.remove(rollbackURL)
        migrationBlockedUntil = retryLater
        await discard(issued)
        return .keptPassword
      }
      connection = next
      client = issued
      device = nil
      deviceCheckedAt = nil
      attemptInstallId = nil
      return await confirmMigration()
    }
  }

  @discardableResult
  public func confirmMigration() async -> MigrationOutcome {
    guard hasPendingRollback else { return .secured }
    guard let client, connection?.isPaired == true else { return restoreRollback() }
    let attrs = try? FileManager.default.attributesOfItem(atPath: rollbackURL.path)
    let age = (attrs?[.modificationDate] as? Date).map { now().timeIntervalSince($0) } ?? 0
    enum Check: Sendable { case confirmed(DeviceSelf), signedOut, noAnswer }
    let answer: Check = await bounded(pairTimeout) {
      do { return Check.confirmed(try await client.deviceSelf()) }
      catch let error as BarClientError {
        if case .signedOut = error { return Check.signedOut }
        return Check.noAnswer
      } catch { return Check.noAnswer }
    } ?? .noAnswer
    switch answer {
    case .confirmed(let me):
      ConnectionStore.remove(rollbackURL)
      device = me
      deviceCheckedAt = now()
      return .secured
    case .signedOut:
      return restoreRollback()
    case .noAnswer:
      if age > rollbackLifetime {
        ConnectionStore.remove(rollbackURL)
      }
      return .pending
    }
  }

  private func restoreRollback() -> MigrationOutcome {
    guard let v1 = try? Data(contentsOf: rollbackURL) else { return .keptPassword }
    do {
      try ConnectionStore.writePrivately(v1, to: fileURL)
      let restored = try BarConnection.load(from: fileURL)
      connection = restored
      client = AccountsClient(connection: restored, transport: makeTransport())
    } catch { return .keptPassword }
    ConnectionStore.remove(rollbackURL)
    device = nil
    deviceCheckedAt = nil
    migrationBlockedUntil = now().addingTimeInterval(24 * 3600)
    return .keptPassword
  }


  public func signOut(_ note: SignedOutNote) {
    guard let current = connection else { return }
    if hasPendingRollback, case .keptPassword = restoreRollback(), connection?.hasPassword == true { return }
    let out = current.signingOut(note)
    try? ConnectionStore.write(out, to: fileURL)
    connection = out
    client = nil
    device = nil
    deviceCheckedAt = nil
  }

  @discardableResult
  public func disconnect() async -> Bool {
    var told = false
    if let client, connection?.isPaired == true {
      told = await bounded(pairTimeout) {
        do { try await client.disconnectDevice(); return true } catch BarClientError.signedOut { return true }
        catch { return false }
      } ?? false
    }
    ConnectionStore.remove(rollbackURL)
    if let current = connection {
      let out = current.signingOut(SignedOutNote(reason: "disconnected", at: iso(now()),
        disconnectTold: told, credentialKind: current.isPaired ? "device" : "password"))
      try? ConnectionStore.write(out, to: fileURL)
      connection = out
    }
    client = nil
    device = nil
    deviceCheckedAt = nil
    return told
  }

  public func maintain() async throws {
    guard connection?.isPaired == true, let client else { return }
    if !retiredClients.isEmpty {
      await retirement?.value
      await revokeRetired()
    }
    if hasPendingRollback { await confirmMigration() }
    guard let current = connection, current.isPaired, let live = self.client, live === client else { return }
    if deviceCheckedAt.map({ now().timeIntervalSince($0) >= deviceCheckInterval }) ?? true {
      do {
        device = try await client.deviceSelf()
        deviceCheckedAt = now()
      } catch BarClientError.signedOut(let note) { throw BarClientError.signedOut(note) }
      catch {   }
    }
    guard let due = AccountFormatting.date(device?.rotateAfter), due <= now(),
      (rotationBlockedUntil.map { $0 <= now() } ?? true) else { return }
    do {
      let key = try await client.rotateKey()
      let next = current.rotating(to: key.token)
      do { try ConnectionStore.write(next, to: fileURL) } catch {
        rotationBlockedUntil = now().addingTimeInterval(3600)
        return
      }
      await client.adopt(token: key.token)
      connection = next
      device = nil
      deviceCheckedAt = nil
    } catch BarClientError.signedOut(let note) {
      throw BarClientError.signedOut(note)
    } catch {
      rotationBlockedUntil = now().addingTimeInterval(3600)
    }
  }
}
