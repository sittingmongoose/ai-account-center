import Foundation

public struct TrayCards: Decodable, Sendable {
  public let cards: [TrayCard]
}

public struct TrayCard: Decodable, Sendable, Equatable, Identifiable {
  public struct Field: Decodable, Sendable, Equatable {
    public let label: String
    public let text: String
  }

  public struct Section: Decodable, Sendable, Equatable {
    public let title: String
    public let fields: [Field]
  }

  public let id: String
  public let title: String
  public let kind: String?
  public let label: String?
  public let context: [Field]
  public let options: [Section]
  public let recommendation: Section?

  public var heading: String {
    [label, title].compactMap { $0 }.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.joined(separator: " · ")
  }
}
