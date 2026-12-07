import AppKit
import SwiftUI
import CCSBarCore

@MainActor
enum TrayCardsLayoutCheck {
  static func run() throws {
    let width: CGFloat = 280
    let word = String(repeating: "OneLongUnbrokenWord", count: 22)
    func card(title: String = "Check the tray card?", about: String = "A short description",
      option: String = "Review now") throws -> TrayCard {
      let body = try JSONSerialization.data(withJSONObject: [
        "id": "vm.fixture--Q1", "title": title,
        "context": [["label": "About", "text": about]],
        "options": [["title": option, "fields": [["label": "Gets", "text": "A result"]]]],
        "recommendation": ["title": "Review now", "fields": [["label": "Why", "text": "It unblocks work"]]]
      ])
      return try JSONDecoder().decode(TrayCard.self, from: body)
    }
    func height(_ content: some View) -> CGFloat {
      NSHostingView(rootView: content.frame(width: width, alignment: .leading)).fittingSize.height
    }
    func wraps(_ label: String, short: CGFloat, long: CGFloat) throws {
      guard short > 0, long > short + 36 else {
        throw Failure("The \(label) must wrap into additional lines in the 280 point panel.")
      }
    }
    let short = try card()
    try wraps("card heading",
      short: height(TrayCardsView(cards: [short])),
      long: height(TrayCardsView(cards: [card(title: word)])))
    try wraps("option title",
      short: height(TrayCardDetails(card: short)),
      long: height(TrayCardDetails(card: card(option: word))))
    try wraps("context",
      short: height(TrayCardDetails(card: short)),
      long: height(TrayCardDetails(card: card(about: word))))
  }

  struct Failure: Error {
    let reason: String
    init(_ reason: String) { self.reason = reason }
  }
}
