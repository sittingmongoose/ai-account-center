using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;

namespace CCSBar;

internal sealed record TrayCards(List<TrayCard> Cards);
internal sealed record TrayCardField(string Label, string Text);
internal sealed record TrayCardSection(string Title, List<TrayCardField> Fields);
internal sealed record TrayCard(string Id, string Title, string? Kind, string? Label,
    List<TrayCardField> Context, List<TrayCardSection> Options, TrayCardSection? Recommendation)
{
    public string Heading => string.Join(" · ", new[] { Label, Title }.Where(value => !string.IsNullOrWhiteSpace(value)));
}

internal static class TrayCardView
{
    internal static StackPanel Details(TrayCard card)
    {
        var content = new StackPanel();
        AddFields(content, card.Context);
        foreach (var option in card.Options) AddSection(content, option.Title, option.Fields);
        if (card.Recommendation is { } recommendation)
            AddSection(content, "Recommended — " + recommendation.Title, recommendation.Fields);
        return content;
    }

    private static void AddSection(StackPanel content, string title, IEnumerable<TrayCardField> fields)
    {
        var heading = Ui.Text(title, 12, "Ink", FontWeights.SemiBold, wrap: true);
        heading.Margin = new Thickness(0, 8, 0, 4);
        content.Children.Add(heading);
        AddFields(content, fields);
    }

    private static void AddFields(StackPanel content, IEnumerable<TrayCardField> fields)
    {
        foreach (var field in fields)
        {
            if (string.IsNullOrWhiteSpace(field.Text)) continue;
            var row = Ui.Text("", 12, "Ink2", wrap: true);
            row.Inlines.Add(new Run(field.Label + ": ") { FontWeight = FontWeights.SemiBold });
            row.Inlines.Add(new Run(field.Text));
            row.Margin = new Thickness(0, 0, 0, 4);
            content.Children.Add(row);
        }
    }
}
