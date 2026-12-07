using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;

namespace CCSBar;

public partial class MainWindow
{
    private readonly HashSet<string> expandedCards = new(StringComparer.Ordinal);
    private CancellationTokenSource? trayCardRead;
    private IReadOnlyList<TrayCard> trayCards = Array.Empty<TrayCard>();

    private void ClearTrayCards()
    {
        trayCardRead?.Cancel();
        trayCardRead = null;
        trayCards = Array.Empty<TrayCard>();
        expandedCards.Clear();
        TrayCardsHost.Children.Clear();
    }

    private async Task RefreshTrayCards()
    {
        if (!IsVisible || signInVisible || trayCardRead is not null ||
            client is not { } current || (!current.Paired && dashboard is null)) return;
        var generation = connectionGeneration;
        using var read = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        trayCardRead = read;
        try
        {
            var reply = await current.GetTrayCards(read.Token);
            if (generation == connectionGeneration && !read.IsCancellationRequested)
                SetTrayCards(reply.Cards);
        }
        catch (Exception)
        {
            if (generation == connectionGeneration) SetTrayCards(Array.Empty<TrayCard>());
        }
        finally
        {
            if (ReferenceEquals(trayCardRead, read)) trayCardRead = null;
        }
    }

    private static bool SameSection(TrayCardSection? before, TrayCardSection? after) =>
        before is null || after is null ? before == after :
        before.Title == after.Title && before.Fields.SequenceEqual(after.Fields);

    private static bool SameCard(TrayCard before, TrayCard after) =>
        before.Id == after.Id && before.Heading == after.Heading && before.Kind == after.Kind &&
        before.Context.SequenceEqual(after.Context) && before.Options.Count == after.Options.Count &&
        before.Options.Zip(after.Options).All(pair => SameSection(pair.First, pair.Second)) &&
        SameSection(before.Recommendation, after.Recommendation);

    internal void SetTrayCards(IReadOnlyList<TrayCard> cards)
    {
        if (trayCards.Count == cards.Count && trayCards.Zip(cards).All(pair => SameCard(pair.First, pair.Second))) return;
        trayCards = cards;
        expandedCards.IntersectWith(cards.Select(card => card.Id));
        TrayCardsHost.Children.Clear();
        if (cards.Count == 0) return;

        var panel = new StackPanel { Margin = new Thickness(12, 10, 12, 10) };
        var title = Ui.Text($"Needs you · {cards.Count}", 13, "Ink", FontWeights.SemiBold, wrap: true);
        title.Margin = new Thickness(0, 0, 0, 6);
        panel.Children.Add(title);
        foreach (var card in cards)
        {
            var header = Ui.Text(card.Heading, 13, "Ink", FontWeights.Medium, wrap: true);
            var body = TrayCardView.Details(card);
            body.Margin = new Thickness(14, 6, 6, 6);
            var disclosure = new Expander { Header = header, Content = body, IsExpanded = expandedCards.Contains(card.Id) };
            disclosure.Expanded += (_, _) => expandedCards.Add(card.Id);
            disclosure.Collapsed += (_, _) => expandedCards.Remove(card.Id);
            panel.Children.Add(disclosure);
        }
        TrayCardsHost.Children.Add(Card(panel));
    }
}
