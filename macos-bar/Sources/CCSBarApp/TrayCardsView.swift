import SwiftUI
import CCSBarCore

struct TrayCardsView: View {
  let cards: [TrayCard]

  var body: some View {
    VStack(alignment: .leading, spacing: 10) {
      Text("Needs you · \(cards.count)")
        .font(.system(size: 13, weight: .semibold))
        .accessibilityAddTraits(.isHeader)
      ForEach(cards) { card in
        DisclosureGroup {
          TrayCardDetails(card: card)
            .padding(.top, 8)
        } label: {
          Text(verbatim: card.heading)
            .font(.system(size: 13, weight: .medium))
            .fixedSize(horizontal: false, vertical: true)
        }
      }
    }
    .padding(12)
    .frame(maxWidth: .infinity, alignment: .leading)
    .sectionPlatter()
  }
}

struct TrayCardDetails: View {
  let card: TrayCard

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      fields(card.context)
      ForEach(Array(card.options.enumerated()), id: \.offset) { _, option in
        section(option.title, fields: option.fields)
      }
      if let recommendation = card.recommendation {
        section("Recommended — \(recommendation.title)", fields: recommendation.fields)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .fixedSize(horizontal: false, vertical: true)
  }

  private func section(_ title: String, fields rows: [TrayCard.Field]) -> some View {
    VStack(alignment: .leading, spacing: 5) {
      Text(verbatim: title)
        .font(.system(size: 12, weight: .semibold))
        .fixedSize(horizontal: false, vertical: true)
      fields(rows)
    }
  }

  private func fields(_ rows: [TrayCard.Field]) -> some View {
    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
      if !row.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
        Text("\(Text(verbatim: row.label).fontWeight(.semibold)): \(Text(verbatim: row.text))")
          .font(.system(size: 12))
          .fixedSize(horizontal: false, vertical: true)
      }
    }
  }
}
