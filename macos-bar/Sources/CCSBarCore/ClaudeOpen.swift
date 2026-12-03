import Foundation

public struct ClaudeOpenOperation: Decodable, Sendable, Equatable {
  public let id: String
  public let platform: String
  public let state: String
  public let confirmedCount: Int?
  public let totalCount: Int?
  public let message: String?

  public var isTerminal: Bool { Self.terminalStates.contains(state) }
  public var isOpened: Bool { state == "opened" }

  public static let terminalStates: Set<String> = ["opened", "failed", "blocked_uncertain"]
}

public struct ClaudeDesktopProfile: Decodable, Sendable {
  public let id: String?
  public let openOperation: ClaudeOpenOperation?
}

public struct ClaudeDesktopProfileList: Decodable, Sendable {
  public let profiles: [ClaudeDesktopProfile]
}

public enum ClaudeOpenStart: Sendable, Equatable {
  case opened
  case accepted(operationId: String, state: String)
}

public struct ClaudeOpenProgress: Sendable, Equatable {
  public let platform: String
  public let text: String
  public let finished: Bool
  public let opened: Bool

  public var running: Bool { !finished }

  public init(platform: String, text: String, finished: Bool, opened: Bool) {
    self.platform = platform
    self.text = text
    self.finished = finished
    self.opened = opened
  }
}

public struct ClaudeOpenPolling: Sendable {
  public var fastInterval: TimeInterval
  public var slowInterval: TimeInterval
  public var slowAfter: TimeInterval
  public var timeout: TimeInterval

  public init(fastInterval: TimeInterval = 1, slowInterval: TimeInterval = 5,
    slowAfter: TimeInterval = 120, timeout: TimeInterval = 180) {
    self.fastInterval = fastInterval
    self.slowInterval = slowInterval
    self.slowAfter = slowAfter
    self.timeout = timeout
  }
}

public actor ClaudeOpenCoordinator {
  private var running: Set<String> = []

  public init() {}

  fileprivate func start(_ profile: String) -> Bool { running.insert(profile).inserted }
  fileprivate func finish(_ profile: String) { running.remove(profile) }

  public func isRunning(_ profile: String) -> Bool { running.contains(profile) }
}

public enum ClaudeOpenFlow {
  public static let historyUnconfirmed = "History copy could not be confirmed. Claude was not opened."
  public static let stillWorking = "Still working on the dashboard. Check again shortly."
  public static let starting = "Opening"

  public static func text(for operation: ClaudeOpenOperation) -> String? {
    switch operation.state {
    case "checking": return "Copying history"
    case "copying":
      guard let confirmed = operation.confirmedCount, let total = operation.totalCount else { return "Copying history" }
      return "Copying history \(confirmed) of \(total)"
    case "opening": return "Opening"
    case "opened":
      if let confirmed = operation.confirmedCount, let total = operation.totalCount, confirmed < total {
        return "Opened · copied \(confirmed) of \(total)"
      }
      return "Opened"
    case "failed", "blocked_uncertain": return publicMessage(operation.message)
    default: return nil
    }
  }

  public static func publicMessage(_ message: String?) -> String {
    guard let message, !message.isEmpty, message.count <= 300,
      !message.contains("\n"), !message.contains("\r")
    else { return historyUnconfirmed }
    return message
  }

  @discardableResult
  public static func run(client: AccountsClient, coordinator: ClaudeOpenCoordinator, profile: String, platform: String,
    polling: ClaudeOpenPolling = ClaudeOpenPolling(), now: @escaping @Sendable () -> Date = { Date() },
    sleep: @escaping @Sendable (TimeInterval) async throws -> Void = {
      try await Task.sleep(nanoseconds: UInt64($0 * 1_000_000_000))
    },
    progress: @escaping @Sendable (ClaudeOpenProgress) async -> Void) async throws -> ClaudeOpenProgress? {
    guard await coordinator.start(profile) else { return nil }
    do {
      let result = try await open(client: client, profile: profile, platform: platform, polling: polling,
        now: now, sleep: sleep, progress: progress)
      await coordinator.finish(profile)
      return result
    } catch {
      await coordinator.finish(profile)
      throw error
    }
  }

  private static func open(client: AccountsClient, profile: String, platform: String, polling: ClaudeOpenPolling,
    now: @escaping @Sendable () -> Date, sleep: @escaping @Sendable (TimeInterval) async throws -> Void,
    progress: @escaping @Sendable (ClaudeOpenProgress) async -> Void) async throws -> ClaudeOpenProgress {
    func value(_ text: String, finished: Bool, opened: Bool) -> ClaudeOpenProgress {
      ClaudeOpenProgress(platform: platform, text: text, finished: finished, opened: opened)
    }
    await progress(value(starting, finished: false, opened: false))
    let answer = try await client.openClaude(profile: profile, platform: platform)
    guard case .accepted(let operationId, _) = answer else {
      let done = value("Opened", finished: true, opened: true)
      await progress(done)
      return done
    }
    let began = now()
    var shown: String?
    while true {
      let elapsed = now().timeIntervalSince(began)
      if elapsed >= polling.timeout {
        let gaveUp = value(stillWorking, finished: true, opened: false)
        await progress(gaveUp)
        return gaveUp
      }
      try await sleep(elapsed < polling.slowAfter ? polling.fastInterval : polling.slowInterval)
      let profiles: [ClaudeDesktopProfile]
      do { profiles = try await client.claudeDesktopProfiles() }
      catch BarClientError.signedOut(let note) { throw BarClientError.signedOut(note) }
      catch let safety as TransportSafetyError { throw safety }
      catch { continue }
      guard let operation = profiles.lazy.compactMap({ $0.id == profile ? $0.openOperation : nil })
          .first(where: { $0.platform == platform && (operationId.isEmpty || $0.id == operationId) })
      else { continue }
      if operation.isTerminal {
        let ended = value(text(for: operation) ?? historyUnconfirmed, finished: true, opened: operation.isOpened)
        await progress(ended)
        return ended
      }
      if let text = text(for: operation), shown != text {
        shown = text
        await progress(value(text, finished: false, opened: false))
      }
    }
  }
}
