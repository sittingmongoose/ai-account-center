import AppKit
import SwiftUI
import CCSBarCore

@MainActor
enum TrayCardsLayoutCheck {
  static func run() throws {
    let width: CGFloat = 280
    let word = String(repeating: "OneLongUnbrokenWord", count: 22)
    func height(_ about: String) throws -> CGFloat {
      let body = try JSONSerialization.data(withJSONObject: [
        "id": "vm.fixture--Q1", "title": "Check the tray card?",
        "context": [["label": "About", "text": about]],
        "options": [["title": "Review now", "fields": [["label": "Gets", "text": "A result"]]]],
        "recommendation": ["title": "Review now", "fields": [["label": "Why", "text": "It unblocks work"]]]
      ])
      let card = try JSONDecoder().decode(TrayCard.self, from: body)
      let view = NSHostingView(rootView: TrayCardDetails(card: card).frame(width: width, alignment: .leading))
      let size = view.fittingSize
      guard size.width == width else { throw Failure("The card grew wider than the 280 point panel.") }
      return size.height
    }
    let short = try height("A short description")
    let long = try height(word)
    guard short > 0, long > short + 36 else { throw Failure("The card must wrap long words into additional lines.") }
  }

  struct Failure: Error {
    let reason: String
    init(_ reason: String) { self.reason = reason }
  }
}
