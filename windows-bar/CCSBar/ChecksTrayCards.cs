using System;
using System.Linq;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;

namespace CCSBar;

public static partial class Checks
{
    private static void CheckTrayCards(CheckReport report)
    {
        var cards = JsonSerializer.Deserialize<TrayCards>("""
            {"cards":[{"id":"vm.fixture--Q1","title":"Check the tray card?","label":"Q1",
                "context":[{"label":"Project","text":"Example project"},{"label":"If unanswered","text":"Wait until tomorrow"},{"label":"Empty","text":"  "}],
                "options":[{"title":"Review now","fields":[{"label":"Gets","text":"A result"},{"label":"Costs","text":"Five minutes"}]}],
                "recommendation":{"title":"Review now","fields":[{"label":"Why","text":"The result unblocks work"}]}}]}
            """, Formatting.Json) ?? throw new InvalidOperationException("The tray card fixture must decode.");
        var card = cards.Cards.Single();
        var details = TrayCardView.Details(card);
        var lines = details.Children.OfType<TextBlock>().Select(line => line.Text).ToArray();
        report.Checks["cards_show_context_before_tradeoffs_and_omit_empty_fields"] =
            card.Heading == "Q1 · Check the tray card?" &&
            lines.SequenceEqual(new[] { "Project: Example project", "If unanswered: Wait until tomorrow",
                "Review now", "Gets: A result", "Costs: Five minutes", "Recommended — Review now",
                "Why: The result unblocks work" });

        var longText = string.Concat(Enumerable.Repeat("OneLongUnbrokenWord", 22));
        var panel = TrayCardView.Details(card with { Context = new() { new("About", longText) } });
        const int width = 280;
        panel.Measure(new Size(width, double.PositiveInfinity));
        panel.Arrange(new Rect(0, 0, width, panel.DesiredSize.Height));
        var row = (TextBlock)panel.Children[0];
        report.Checks["card_context_wraps_in_a_280_point_panel"] =
            row.DesiredSize.Width <= width && row.DesiredSize.Height >= 36 && row.Text.Contains(longText);
    }
}
