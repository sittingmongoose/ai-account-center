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
        const int width = 280;
        static void Layout(FrameworkElement element)
        {
            element.Measure(new Size(width, double.PositiveInfinity));
            element.Arrange(new Rect(0, 0, width, element.DesiredSize.Height));
        }
        static bool Wraps(TextBlock baseline, TextBlock longer, string text) =>
            longer.Text.Contains(text, StringComparison.Ordinal) &&
            baseline.ActualHeight > 0 && longer.ActualHeight > baseline.ActualHeight + 36;

        var shortDisclosure = TrayCardView.Disclosure(card, true);
        var longDisclosure = TrayCardView.Disclosure(card with { Title = longText }, true);
        Layout(shortDisclosure);
        Layout(longDisclosure);
        report.Checks["card_heading_wraps_in_a_280_point_panel"] =
            Wraps((TextBlock)shortDisclosure.Header, (TextBlock)longDisclosure.Header, longText);

        var option = card.Options.Single();
        var longOption = TrayCardView.Disclosure(card with { Options = new() { option with { Title = longText } } }, true);
        Layout(longOption);
        report.Checks["card_option_title_wraps_in_a_280_point_panel"] =
            Wraps((TextBlock)((StackPanel)shortDisclosure.Content).Children[2],
                (TextBlock)((StackPanel)longOption.Content).Children[2], longText);

        var longContext = TrayCardView.Details(card with { Context = new() { new("About", longText) } });
        Layout(details);
        Layout(longContext);
        report.Checks["card_context_wraps_in_a_280_point_panel"] =
            Wraps((TextBlock)details.Children[0], (TextBlock)longContext.Children[0], longText);
    }
}
