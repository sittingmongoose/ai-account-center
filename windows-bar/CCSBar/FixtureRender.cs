using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace CCSBar;

public static class FixtureRender
{
    private sealed class FixtureFile { public string CapturedAt { get; set; } = ""; public AccountDashboard Dashboard { get; set; } = new(); }

    public static AccountDashboard LoadFixture(out DateTimeOffset capturedAt)
    {
        using var stream = typeof(FixtureRender).Assembly.GetManifestResourceStream("CCSBar.Fixtures.dashboard.json") ?? throw new InvalidOperationException("Fixture missing.");
        var file = JsonSerializer.Deserialize<FixtureFile>(stream, Formatting.Json) ?? throw new InvalidOperationException("Fixture unreadable.");
        capturedAt = DateTimeOffset.Parse(file.CapturedAt, CultureInfo.InvariantCulture);
        return file.Dashboard;
    }

    private static AccountDashboard Clone(AccountDashboard dashboard) =>
        JsonSerializer.Deserialize<AccountDashboard>(JsonSerializer.Serialize(dashboard, Formatting.Json), Formatting.Json)!;

    public static async Task<CheckReport> Run(App app, string directory, string? only = null)
    {
        var report = new CheckReport();
        var measures = new Dictionary<string, double>();
        Directory.CreateDirectory(directory);
        Motion.Enabled = false;
        var fixture = LoadFixture(out var capturedAt);
        Formatting.Now = () => capturedAt.AddSeconds(5);
        foreach (var mode in new[] { ThemeMode.Light, ThemeMode.Dark }.Where(mode => only is null || mode.ToString().Equals(only, StringComparison.OrdinalIgnoreCase)))
        {
            var name = mode == ThemeMode.Light ? "light" : "dark";
            Theme.Apply(mode, animate: false);
            var window = new MainWindow(new Preferences { Theme = name, Hotkey = false }, loadConnection: false) { ShowActivated = false, Left = 40, Top = 40, Width = 760, Height = 850 };
            window.UseFixtureConnection();
            window.Show();
            measures[name + "_theme_is_dark"] = Theme.IsDark ? 1 : 0;
            window.ApplyDashboardSample(Clone(fixture));
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}.png"));
            report.Checks[$"{name}_fable_entitlement"] = Fable(window);
            report.Checks[$"{name}_provider_order_today"] = Order(window, new[] { "section:claude", "section:codex", "section:antigravity", "provider:cursor", "provider:muse", "provider:kimi-code", "provider:qwen", "provider:zai", "provider:opencode-go:opencode-go:example-1", "provider:opencode-go:opencode-go:example-2" });
            report.Checks[$"{name}_tabular_instrument_sans_resolves"] = FontResolves();
            report.Checks[$"{name}_section_columns_and_names_aligned"] = Columns(window, measures, name);
            report.Checks[$"{name}_rows_head_with_the_label_and_follow_with_the_email"] = Headings(window, fixture);
            report.Checks[$"{name}_no_switch_controls"] = window.FooterNotePanel.Content is null
                && FindUid(window.ContentPanel, "mutation:activate") is null
                && FindUid(window.ContentPanel, "mutation:toggle") is null
                && FindUid(window.ContentPanel, "mutation:drop") is null;

            var missingFable = Clone(fixture);
            var healthyMax = missingFable.Accounts.First(account => account.Id == "claude:example-1");
            healthyMax.Status = "ok";
            healthyMax.Windows.RemoveAll(Formatting.IsFable);
            var failedMax = missingFable.Accounts.First(account => account.Id == "claude:example-3");
            failedMax.Status = "error";
            failedMax.Windows.RemoveAll(Formatting.IsFable);
            var cachedMax = missingFable.Accounts.First(account => account.Id == "claude:example-4");
            cachedMax.Status = "cached";
            cachedMax.Windows.RemoveAll(Formatting.IsFable);
            window.ApplyDashboardSample(missingFable);
            await Settle(window);
            var fableMeters = All(window.ContentPanel).OfType<Meter>().Where(meter => meter.IsVisible).ToArray();
            bool MissingFableReads(DashboardAccount account, string text) =>
                fableMeters.Any(meter => meter.Key == account.Id + "|fable" && meter.Target is null
                    && meter.DrawnUnavailable && meter.ValueShown == text);
            report.Checks[$"{name}_missing_fable_after_healthy_or_cached_read"] =
                MissingFableReads(healthyMax, "Not reported yet") && MissingFableReads(cachedMax, "Not reported yet");
            report.Checks[$"{name}_missing_fable_after_failed_read"] = MissingFableReads(failedMax, "Unavailable");

            var twoAg = Clone(fixture);
            var first = twoAg.Accounts.First(account => account.Provider == "antigravity");
            var second = Clone(new AccountDashboard { Accounts = { first } }).Accounts[0];
            second.Id = "antigravity:example-2"; second.Email = "antigravity-2@example.com"; second.Label = "Antigravity account 2";
            second.Windows.First(window => window.Key == "cli-gemini-weekly").ResetAt = capturedAt.AddHours(5).AddMinutes(15).ToString("O");
            twoAg.Accounts.Insert(twoAg.Accounts.IndexOf(first) + 1, second);
            window.ApplyDashboardSample(twoAg);
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-antigravity-two.png"));
            report.Checks[$"{name}_antigravity_two_columns_and_names_aligned"] = Columns(window, measures, name + "_ag2");
            var compact = All(window.ContentPanel).OfType<Meter>().Where(meter => meter.Kind == MeterKind.Compact && meter.IsVisible).ToArray();
            var tight = compact.FirstOrDefault(meter => meter.Key == "antigravity:example-2|cli-gemini-weekly");
            report.Notes[$"{name}_tight_reset_shown"] = tight?.ResetShown ?? "missing";
            report.Checks[$"{name}_compact_resets_shown_whole"] = tight is not null && compact.All(meter => !meter.ResetClipped);
            var agHidden = Clone(twoAg);
            agHidden.Accounts.First(account => account.Id == "antigravity:example-2").TrayHidden = true;
            window.ApplyDashboardSample(agHidden);
            await Settle(window);
            var agRow = FindUid(window.ContentPanel, "row:antigravity:example-1");
            report.Checks[$"{name}_antigravity_tray_hidden_row_is_left_out"] = FindUid(window.ContentPanel, "row:antigravity:example-2") is null
                && agRow is not null;

            window.ApplyDashboardSample(Clone(fixture));
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-antigravity-plans.png"));
            var planSection = FindUid(window.ContentPanel, "section:antigravity");
            report.Checks[$"{name}_antigravity_four_columns"] = planSection is not null
                && FindUid(planSection, "row:antigravity:example-3") is not null && FindUid(planSection, "row:antigravity:example-4") is not null;
            var planMeters = All(window.ContentPanel).OfType<Meter>().Where(meter => meter.IsVisible).ToArray();
            var missingFive = planMeters.FirstOrDefault(meter => meter.Key == "antigravity:example-3|cli-gemini-5h");
            var missingThirdFive = planMeters.FirstOrDefault(meter => meter.Key == "antigravity:example-3|cli-3p-5h");
            report.Checks[$"{name}_antigravity_muted_cells_are_honest"] = missingFive is { DrawnUnavailable: true } && missingFive.ValueShown == "Unavailable"
                && missingThirdFive is { DrawnUnavailable: true } && missingThirdFive.ValueShown == "Unavailable"
                && planMeters.Any(meter => meter.Key == "antigravity:example-3|cli-gemini-weekly" && meter.Target is 22.5);
            report.Checks[$"{name}_antigravity_no_plan_row_line"] = planSection is not null
                && !All(planSection).OfType<TextBlock>().Any(text => text.Text == "No Antigravity quota on this plan");
            var withoutThird = Clone(fixture);
            var free = withoutThird.Accounts.First(account => account.Id == "antigravity:example-3");
            free.Windows.RemoveAll(window => window.Key.StartsWith("cli-3p", StringComparison.Ordinal));
            window.ApplyDashboardSample(withoutThird);
            await Settle(window);
            var missingThird = All(window.ContentPanel).OfType<Meter>().FirstOrDefault(meter => meter.IsVisible && meter.Key == "antigravity:example-3|cli-3p-5h");
            var markerRow = FindUid(window.ContentPanel, "row:antigravity:example-3");
            var markerCell = markerRow is null ? null : All(markerRow).FirstOrDefault(element => element is Meter meter && meter.Key == "antigravity:example-3|cli-3p-5h") as FrameworkElement;
            report.Checks[$"{name}_antigravity_missing_third_party_cell_is_unavailable"] = missingThird is { DrawnUnavailable: true } && missingThird.ValueShown == "Unavailable"
                && markerCell is { } spanned && System.Windows.Controls.Grid.GetColumnSpan(spanned) == 1;
            window.ToggleDetailsForCheck("antigravity:example-1");
            await Settle(window);
            var planDetails = FindUid(window.ContentPanel, "details");
            var detailMeters = All(window.ContentPanel).OfType<Meter>().Where(meter => meter.Kind == MeterKind.Detail && meter.IsVisible).Select(meter => meter.Key).ToArray();
            report.Checks[$"{name}_antigravity_details_pool_order"] = detailMeters.SequenceEqual(new[]
            {
                "detail:antigravity:example-1|cli-gemini-5h", "detail:antigravity:example-1|cli-gemini-weekly", "detail:antigravity:example-1|cli-3p-5h", "detail:antigravity:example-1|cli-3p-weekly",
            });
            var detailBlocks = planDetails is null ? Array.Empty<string>() : All(planDetails).OfType<TextBlock>().Select(text => text.Text).ToArray();
            report.Checks[$"{name}_antigravity_details_have_no_plan_or_credits_notes"] = planDetails is not null
                && !detailBlocks.Any(text => text.Contains("Refreshes every 5 hours", StringComparison.Ordinal))
                && !detailBlocks.Any(text => text.StartsWith("Models:", StringComparison.Ordinal))
                && !detailBlocks.Any(text => text.Contains("Family members sharing this plan", StringComparison.Ordinal))
                && !detailBlocks.Any(text => text.Contains("credits", StringComparison.OrdinalIgnoreCase));
            report.Checks[$"{name}_antigravity_details_not_truncated"] = planDetails is not null && NoClippedText(planDetails);
            SavePng(window, Path.Combine(directory, $"panel-{name}-antigravity-details.png"));
            window.ToggleDetailsForCheck("antigravity:example-1");

            var hidden = Clone(fixture);
            hidden.Settings ??= new AccountRefreshSettings();
            hidden.Settings.TrayHiddenProviders = new() { "kimi-code" };
            hidden.Providers = new() { new DashboardProvider { Id = "muse", Visible = false, TrayVisible = true } };
            hidden.Accounts.First(account => account.Id == "claude:example-4").TrayHidden = true;
            hidden.Accounts.Add(new DashboardAccount { Id = "newcode:example-1", Provider = "newcode", ProviderLabel = "New Code", Label = "New Code account", Email = "newcode-1@example.com", Platform = "ubuntu", Status = "cached", SampledAt = hidden.UpdatedAt, Windows = new() { new QuotaWindow { Key = "weekly", Label = "Weekly", UsedPercent = 42, WindowMinutes = 10080, Kind = "rate_limit" } } });
            window.ApplyDashboardSample(hidden);
            await Settle(window);
            report.Checks[$"{name}_hidden_provider_closes_up"] = FindUid(window.ContentPanel, "provider:kimi-code") is null && FindUid(window.ContentPanel, "provider:muse") is not null;
            report.Checks[$"{name}_hidden_account_is_left_out"] = FindUid(window.ContentPanel, "row:claude:example-4") is null && FindUid(window.ContentPanel, "row:claude:example-1") is not null;
            report.Checks[$"{name}_unknown_provider_renders"] = FindUid(window.ContentPanel, "provider:newcode") is not null;
            report.Checks[$"{name}_status_counts_visible_providers"] = window.StatusText.Text.StartsWith("9 of 9", StringComparison.Ordinal);

            var detailHidden = Clone(fixture);
            var zaiShown = detailHidden.Accounts.First(account => account.Provider == "zai");
            var zaiHidden = Clone(new AccountDashboard { Accounts = { zaiShown } }).Accounts[0];
            zaiHidden.Id = "zai:example-hidden"; zaiHidden.Email = "zai-hidden@example.com"; zaiHidden.Label = "Z.ai hidden account"; zaiHidden.TrayHidden = true;
            detailHidden.Accounts.Insert(detailHidden.Accounts.IndexOf(zaiShown) + 1, zaiHidden);
            window.ApplyDashboardSample(detailHidden);
            await Settle(window);
            window.ToggleDetailsForCheck("prov:zai");
            await Settle(window);
            bool LeaksHidden() => All(window.ContentPanel).OfType<TextBlock>().Any(text => text.Text.Contains("zai-hidden@example.com", StringComparison.Ordinal) || text.Text.Contains("Z.ai hidden account", StringComparison.Ordinal));
            var firstClick = FindUid(window.ContentPanel, "details") is not null && !LeaksHidden();
            window.ApplyDashboardSample(Clone(detailHidden));
            await Settle(window);
            report.Checks[$"{name}_provider_details_leave_out_tray_hidden_accounts"] = firstClick && FindUid(window.ContentPanel, "details") is not null && !LeaksHidden();
            window.ToggleDetailsForCheck("prov:zai");
            await Settle(window);

            var goTwo = Clone(fixture);
            var goSecond = goTwo.Accounts.First(account => account.Id == "opencode-go:example-2");
            goSecond.Status = "unavailable"; goSecond.Windows.Clear(); goSecond.Message = "Account usage is temporarily unavailable.";
            window.ApplyDashboardSample(goTwo);
            await Settle(window);
            window.ContentScroll.ScrollToEnd();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-opencode-rows.png"));
            window.ContentScroll.ScrollToHome();
            var goCards = new[] { "opencode-go:example-1", "opencode-go:example-2" }.Select(id => FindUid(window.ContentPanel, "provider:opencode-go:" + id)).ToArray();
            string Meta(string id) => FindUid(window.ContentPanel, "meta:" + id) is { } meta ? string.Concat(All(meta).OfType<TextBlock>().Select(text => text.Text)) : "";
            report.Checks[$"{name}_opencode_go_one_row_per_account"] = goCards.All(card => card is not null)
                && FindUid(window.ContentPanel, "provider:opencode-go") is null
                && FindMetersIn(goCards[0]!).Any() && !FindMetersIn(goCards[1]!).Any()
                && Meta("opencode-go:example-1") is var goFirstMeta && goFirstMeta.Contains(" · Cached ", StringComparison.Ordinal)
                && goFirstMeta.Split(" · ")[0] is var goFirstName && goFirstName.StartsWith("op", StringComparison.Ordinal) && goFirstName.EndsWith("-1", StringComparison.Ordinal)
                && Meta("opencode-go:example-2") == "opencode-go-2 · Unavailable"
                && !All(window.ContentPanel).OfType<TextBlock>().Any(text => text.Text.Contains(" · 1 of 2", StringComparison.Ordinal));
            window.ToggleDetailsForCheck("prov:opencode-go:opencode-go:example-1");
            await Settle(window);
            bool Shows(string text) => All(window.ContentPanel).OfType<TextBlock>().Any(block => block.Text.Contains(text, StringComparison.Ordinal));
            var goDetails = FindUid(window.ContentPanel, "details");
            report.Checks[$"{name}_opencode_go_row_details_are_its_own"] = goDetails is not null
                && FindUid(window.ContentPanel, "provider:opencode-go:opencode-go:example-1") is { } goFirst && FindUid(goFirst, "details") is not null
                && All(goDetails).OfType<TextBlock>().Any()
                && !Shows("opencode-go-1@example.com") && !Shows("opencode-go-2@example.com");
            window.ToggleDetailsForCheck("prov:opencode-go:opencode-go:example-1");

            var goSingle = Clone(goTwo);
            goSingle.Accounts.First(account => account.Id == "opencode-go:example-2").TrayHidden = true;
            window.ApplyDashboardSample(goSingle);
            await Settle(window);
            var goSingleCard = FindUid(window.ContentPanel, "provider:opencode-go:opencode-go:example-1");
            report.Checks[$"{name}_opencode_go_single_row_keeps_account_presentation"] = goSingleCard is not null
                && FindUid(window.ContentPanel, "provider:opencode-go") is null
                && FindUid(window.ContentPanel, "provider:opencode-go:opencode-go:example-2") is null
                && Meta("opencode-go:example-1") is var singleGoMeta && singleGoMeta.Contains(" · Cached ", StringComparison.Ordinal)
                && FindUid(goSingleCard!, "meta:opencode-go:example-1") is not null;
            await Settle(window);

            var three = Clone(fixture);
            var goTemplate = three.Accounts.First(account => account.Provider == "opencode-go");
            three.Accounts.RemoveAll(account => account.Provider == "opencode-go");
            foreach (var (id, label, used) in new[] { ("opencode-go:usage:beadcafe", "OpenCode Go beadcafe", 12.0), ("opencode-go:acct:52f3251b", "Account 2", 16.0), ("opencode-go:acct:2e034ec2", "Account 3", 8.0) })
            {
                var copy = Clone(new AccountDashboard { Accounts = { goTemplate } }).Accounts[0];
                copy.Id = id; copy.Label = label; copy.Email = null; copy.Plan = "Go";
                foreach (var meter in copy.Windows.Where(meter => meter.UsedPercent is not null)) meter.UsedPercent = used;
                three.Accounts.Add(copy);
            }
            window.ApplyDashboardSample(three);
            await Settle(window);
            window.ContentScroll.ScrollToEnd();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-opencode-three.png"));
            window.ContentScroll.ScrollToHome();
            report.Checks[$"{name}_opencode_go_three_key_rows"] = new[] { "opencode-go:usage:beadcafe", "opencode-go:acct:52f3251b", "opencode-go:acct:2e034ec2" }
                    .All(id => FindUid(window.ContentPanel, "provider:opencode-go:" + id) is not null)
                && Meta("opencode-go:usage:beadcafe").StartsWith("beadcafe · ", StringComparison.Ordinal)
                && Meta("opencode-go:acct:52f3251b").StartsWith("Account 2 · ", StringComparison.Ordinal)
                && Meta("opencode-go:acct:2e034ec2").StartsWith("Account 3 · ", StringComparison.Ordinal);

            var refusedKey = Clone(three);
            var refused = refusedKey.Accounts.First(account => account.Id == "opencode-go:acct:2e034ec2");
            refused.Status = "needs_sign_in";
            refused.Badge = "New key needed";
            refused.Message = "The provider no longer accepts the key saved in OpenCode; replace it there.";
            window.ApplyDashboardSample(refusedKey);
            await Settle(window);
            window.ContentScroll.ScrollToEnd();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-opencode-refused-key.png"));
            window.ContentScroll.ScrollToHome();
            report.Checks[$"{name}_refused_key_row_badges_a_new_key"] =
                Meta("opencode-go:acct:2e034ec2").Contains("New key needed", StringComparison.Ordinal)
                && !Meta("opencode-go:acct:2e034ec2").Contains("Sign-in needed", StringComparison.Ordinal)
                && Meta("opencode-go:usage:beadcafe").Contains("Cached", StringComparison.Ordinal);

            string DetailsText() => FindUid(window.ContentPanel, "details") is { } details
                ? string.Join(" | ", All(details).OfType<TextBlock>().Select(block => block.Text))
                : "";
            var refusedOnly = Clone(three);
            var noReading = refusedOnly.Accounts.First(account => account.Id == "opencode-go:acct:2e034ec2");
            noReading.Status = "needs_sign_in";
            noReading.Badge = "New key needed";
            noReading.Message = "The provider no longer accepts the key saved in OpenCode; replace it there.";
            noReading.Windows.Clear();
            window.ApplyDashboardSample(refusedOnly);
            window.ToggleDetailsForCheck("prov:opencode-go:opencode-go:acct:2e034ec2");
            await Settle(window);
            window.ContentScroll.ScrollToEnd();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-refused-key-details.png"));
            window.ContentScroll.ScrollToHome();
            report.Notes[$"{name}_refused_key_details"] = DetailsText();
            report.Checks[$"{name}_refused_key_details_do_not_say_a_sign_in"] =
                report.Notes[$"{name}_refused_key_details"].Split(" | ").Contains("New key needed")
                && !report.Notes[$"{name}_refused_key_details"].Split(" | ").Contains("Sign-in required");
            window.ToggleDetailsForCheck("prov:opencode-go:opencode-go:acct:2e034ec2");
            var signedOutOnly = Clone(three);
            var noBadge = signedOutOnly.Accounts.First(account => account.Id == "opencode-go:acct:2e034ec2");
            noBadge.Status = "needs_sign_in";
            noBadge.Badge = null;
            noBadge.Windows.Clear();
            window.ApplyDashboardSample(signedOutOnly);
            window.ToggleDetailsForCheck("prov:opencode-go:opencode-go:acct:2e034ec2");
            await Settle(window);
            report.Notes[$"{name}_signed_out_details"] = DetailsText();
            report.Checks[$"{name}_signed_out_details_still_say_sign_in_required"] =
                report.Notes[$"{name}_signed_out_details"].Split(" | ").Contains("Sign-in required")
                && !report.Notes[$"{name}_signed_out_details"].Split(" | ").Contains("New key needed");
            window.ToggleDetailsForCheck("prov:opencode-go:opencode-go:acct:2e034ec2");

            var keyOnly = Clone(three);
            foreach (var account in keyOnly.Accounts.Where(account => account.Id != "opencode-go:usage:beadcafe")) account.TrayHidden = true;
            window.ApplyDashboardSample(keyOnly);
            await Settle(window);
            var keyOnlyCard = FindUid(window.ContentPanel, "provider:opencode-go:opencode-go:usage:beadcafe");
            report.Checks[$"{name}_opencode_go_single_key_row_keeps_digest"] = keyOnlyCard is not null
                && FindUid(window.ContentPanel, "provider:opencode-go") is null
                && Meta("opencode-go:usage:beadcafe").StartsWith("beadcafe · ", StringComparison.Ordinal)
                && keyOnlyCard is { } keyRow && FindUid(keyRow, "meta:opencode-go:usage:beadcafe") is not null;

            var mistralTwo = Clone(fixture);
            mistralTwo.Accounts.RemoveAll(account => account.Provider == "mistral");
            foreach (var (id, label, vibeUsed, vibePct, apiLimit, resetAt) in new[]
            {
                ("mistral:acct:first", "first@example.com", 0.02, 0.01, 30.0, "2027-01-28T00:00:00.000Z"),
                ("mistral:acct:second", "second@example.com", 1.11, 0.37, 14.99, "2027-01-31T00:00:00.000Z"),
            })
            {
                mistralTwo.Accounts.Add(new DashboardAccount
                {
                    Id = id,
                    Provider = "mistral",
                    ProviderLabel = "Mistral Vibe",
                    Label = label,
                    Email = null,
                    Plan = "Individual",
                    Platform = "ubuntu",
                    Status = "ok",
                    SampledAt = fixture.UpdatedAt,
                    FetchedAt = fixture.UpdatedAt,
                    Windows =
                    {
                        new QuotaWindow { Key = "vibe-monthly", Label = "Vibe monthly", Kind = "rate_limit", UsedPercent = vibePct, Used = vibeUsed, Limit = 299.8, Unit = "USD", ResetAt = resetAt, Status = "ok", SampledAt = fixture.UpdatedAt },
                        new QuotaWindow { Key = "api-monthly", Label = "API monthly", Kind = "spend", UsedPercent = 0, Used = 0, Limit = apiLimit, Unit = "USD", ResetAt = resetAt, Status = "ok", SampledAt = fixture.UpdatedAt },
                    },
                });
            }
            window.ApplyDashboardSample(mistralTwo);
            await Settle(window);
            window.ContentScroll.ScrollToEnd();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-mistral-rows.png"));
            window.ContentScroll.ScrollToHome();
            var mistralCards = new[] { "mistral:acct:first", "mistral:acct:second" }.Select(id => FindUid(window.ContentPanel, "provider:mistral:" + id)).ToArray();
            report.Checks[$"{name}_mistral_one_row_per_account"] = mistralCards.All(card => card is not null)
                && FindUid(window.ContentPanel, "provider:mistral") is null
                && mistralCards.All(card => FindMetersIn(card!).Any())
                && Meta("mistral:acct:first").StartsWith("first · ", StringComparison.Ordinal)
                && Meta("mistral:acct:second").StartsWith("second · ", StringComparison.Ordinal)
                && !All(window.ContentPanel).OfType<TextBlock>().Any(text => text.Text.Contains(" · 1 of 2", StringComparison.Ordinal));
            window.ToggleDetailsForCheck("prov:mistral:mistral:acct:second");
            await Settle(window);
            var mistralDetails = DetailsText();
            report.Checks[$"{name}_mistral_row_details_are_its_own"] = mistralDetails.Contains("$14.99", StringComparison.Ordinal)
                && !mistralDetails.Contains("$30.00", StringComparison.Ordinal)
                && !mistralDetails.Contains("first@example.com", StringComparison.Ordinal);
            window.ToggleDetailsForCheck("prov:mistral:mistral:acct:second");

            var mistralSingle = Clone(mistralTwo);
            mistralSingle.Accounts.First(account => account.Id == "mistral:acct:second").TrayHidden = true;
            window.ApplyDashboardSample(mistralSingle);
            await Settle(window);
            var mistralSingleCard = FindUid(window.ContentPanel, "provider:mistral:mistral:acct:first");
            report.Checks[$"{name}_mistral_single_row_keeps_account_presentation"] = mistralSingleCard is not null
                && FindUid(window.ContentPanel, "provider:mistral") is null
                && FindUid(window.ContentPanel, "provider:mistral:mistral:acct:second") is null
                && Meta("mistral:acct:first").StartsWith("first · ", StringComparison.Ordinal)
                && FindUid(mistralSingleCard!, "meta:mistral:acct:first") is not null;

            var nexusThree = Clone(fixture);
            nexusThree.Accounts.RemoveAll(account => account.Provider == "nexus");
            nexusThree.Accounts.Add(new DashboardAccount
            {
                Id = "nexus:acct:home",
                Provider = "nexus",
                ProviderLabel = "Nexus",
                Label = "Home",
                Email = "home@example.com",
                Plan = "pro",
                Platform = "ubuntu",
                Host = "ubuntu",
                Status = "ok",
                SampledAt = fixture.UpdatedAt,
                Windows = new()
                {
                    new QuotaWindow { Key = "5h", Label = "5 hours", Kind = "rate_limit", UsedPercent = 12.5, RemainingPercent = 87.5, WindowMinutes = 300, ResetAt = "2027-01-02T22:00:00.000Z", Status = "ok", SampledAt = fixture.UpdatedAt },
                    new QuotaWindow { Key = "monthly", Label = "Monthly", Kind = "rate_limit", UsedPercent = 3.25, RemainingPercent = 96.75, ResetAt = "2027-02-02T17:00:00.000Z", Status = "ok", SampledAt = fixture.UpdatedAt },
                },
            });
            nexusThree.Accounts.Add(new DashboardAccount
            {
                Id = "nexus:acct:work",
                Provider = "nexus",
                ProviderLabel = "Nexus",
                Label = "Work",
                Email = "work@example.com",
                Plan = "pro",
                Platform = "ubuntu",
                Host = "ubuntu",
                Status = "ok",
                SampledAt = fixture.UpdatedAt,
                Windows = new()
                {
                    new QuotaWindow { Key = "5h", Label = "5 hours", Kind = "rate_limit", UsedPercent = 100.0, RemainingPercent = 0.0, WindowMinutes = 300, ResetAt = "2027-01-02T22:00:00.000Z", Status = "ok", SampledAt = fixture.UpdatedAt },
                    new QuotaWindow { Key = "monthly", Label = "Monthly", Kind = "rate_limit", UsedPercent = 62.0, RemainingPercent = 38.0, ResetAt = "2027-02-02T17:00:00.000Z", Status = "ok", SampledAt = fixture.UpdatedAt },
                },
            });
            nexusThree.Accounts.Add(new DashboardAccount
            {
                Id = "nexus:acct:backup",
                Provider = "nexus",
                ProviderLabel = "Nexus",
                Label = "Backup",
                Email = null,
                Plan = null,
                Platform = "ubuntu",
                Host = "ubuntu",
                Status = "unavailable",
                Message = "Account usage is temporarily unavailable.",
                Windows = new(),
            });
            window.ApplyDashboardSample(nexusThree);
            await Settle(window);
            window.ContentScroll.ScrollToEnd();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-nexus-rows.png"));
            window.ContentScroll.ScrollToHome();
            var nexusCards = new[] { "nexus:acct:home", "nexus:acct:work", "nexus:acct:backup" }.Select(id => FindUid(window.ContentPanel, "provider:nexus:" + id)).ToArray();
            report.Checks[$"{name}_nexus_three_states_rendered"] = nexusCards.All(card => card is not null)
                && FindUid(window.ContentPanel, "provider:nexus") is null
                && FindMetersIn(nexusCards[0]!).Count() == 2
                && FindMetersIn(nexusCards[1]!).Count() == 2
                && !FindMetersIn(nexusCards[2]!).Any();

            window.ApplyDashboardSample(Clone(fixture));
            window.ToggleDetailsForCheck("claude:example-1");
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-details.png"));
            report.Checks[$"{name}_row_click_opens_details"] = FindUid(window.ContentPanel, "details") is not null;
            window.ToggleDetailsForCheck("claude:example-1");

            window.ApplyDashboardSample(Clone(fixture));
            window.ToggleDetailsForCheck("prov:muse");
            await Settle(window);
            window.ContentScroll.ScrollToVerticalOffset(1180);
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"panel-{name}-muse-details.png"));
            var museMeter = DetailMeter(window.ContentPanel, "detail:muse:example-1|weekly");
            report.Checks[$"{name}_muse_details_keeps_its_compact_line"] = museMeter?.AmountShown == "19.02B of 300B weighted tokens";
            if (museMeter is null) report.Notes[$"{name}_muse_details_keeps_its_compact_line"] = "the Muse detail meter is not drawn";
            else if (museMeter.AmountShown != "19.02B of 300B weighted tokens") report.Notes[$"{name}_muse_details_keeps_its_compact_line"] = "shows [" + museMeter.AmountShown + "]";
            window.ContentScroll.ScrollToHome();
            window.ToggleDetailsForCheck("prov:muse");

            window.OpenSettings();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"settings-{name}.png"));
            report.Checks[$"{name}_settings_in_panel_with_x"] = window.SettingsOpen && window.SettingsButton.IsChecked == true && FindUid(window.SettingsPanel, "settings-close") is not null;
            PressEscape(window);
            await Settle(window);
            report.Checks[$"{name}_escape_closes_settings"] = !window.SettingsOpen && window.SettingsButton.IsChecked == false;
            window.OpenSettings(); window.CloseSettings();
            report.Checks[$"{name}_gear_toggles_settings"] = !window.SettingsOpen;
            Click(window.SettingsButton); await Settle(window);
            var gearOpened = window.SettingsOpen && window.SettingsButton.IsChecked == true;
            Click(window.SettingsButton); await Settle(window);
            report.Checks[$"{name}_gear_click_opens_then_closes"] = gearOpened && !window.SettingsOpen && window.SettingsButton.IsChecked == false;
            Click(window.SettingsButton); await Settle(window);
            if (FindUid(window.SettingsPanel, "settings-close") is Button close) Click(close);
            await Settle(window);
            report.Checks[$"{name}_x_click_closes_settings"] = !window.SettingsOpen && window.SettingsButton.IsChecked == false && FindUid(window.SettingsPanel, "settings-close") is not null;
            PressEscape(window);
            report.Checks[$"{name}_escape_then_hides_panel"] = !window.IsVisible;

            await PairedSettings(report, fixture, directory, name);

            window.ApplyDashboardSample(Clone(fixture));
            await SettingsAnimated(report, window, directory, name + "_settings_opens_animated_signed_in");
            window.ApplyDashboardSample(Clone(twoAg));
            await SettingsAnimated(report, window, directory, name + "_settings_opens_animated_two_antigravity");

            report.Checks[$"{name}_tray_menu_styled"] = TrayMenu(Path.Combine(directory, $"tray-menu-{name}.png"));

            var hiddenFirst = new MainWindow(new Preferences { Theme = name, Hotkey = false }, loadConnection: false) { ShowActivated = false, Width = 760, Height = 850 };
            hiddenFirst.UseFixtureConnection();
            hiddenFirst.SimulateHideForCheck();
            hiddenFirst.ApplyDashboardSample(Clone(fixture));
            var deferred = hiddenFirst.RenderDirtyForCheck;
            hiddenFirst.ShowPanel();
            await Settle(hiddenFirst);
            report.Checks[$"{name}_hidden_sample_renders_on_open"] = deferred && !hiddenFirst.RenderDirtyForCheck
                && FindUid(hiddenFirst.ContentPanel, "row:codex:example-2") is not null;
            hiddenFirst.AllowClose = true; hiddenFirst.Close();

            await SignInStates(report, measures, directory, name);

            var signIn = new MainWindow(new Preferences { Theme = name, Hotkey = false }, loadConnection: false) { ShowActivated = false, Left = 40, Top = 40, Width = 760, Height = 850 };
            signIn.Show(); signIn.ShowSignIn(firstRun: true);
            await Settle(signIn);
            SavePng(signIn, Path.Combine(directory, $"signin-{name}.png"));
            Click(signIn.SettingsButton); await Settle(signIn);
            var overSignIn = signIn.SettingsOpen && signIn.Body.Children.IndexOf(signIn.SettingsLayer) > signIn.Body.Children.IndexOf(signIn.SignInLayer) && !signIn.SignInLayer.IsEnabled;
            PressEscape(signIn); await Settle(signIn);
            report.Checks[$"{name}_settings_opens_over_sign_in_and_returns"] = overSignIn && !signIn.SettingsOpen && signIn.SignInLayer.IsVisible && signIn.SignInLayer.IsEnabled && signIn.IsVisible;
            await SettingsAnimated(report, signIn, directory, name + "_settings_opens_animated_sign_in");
            signIn.AllowClose = true; signIn.Close();
            window.AllowClose = true; window.Close();
            await AgyExtraPoolRender(report, name);
        }
        report.Checks["tray_tooltip_does_not_choose_a_codex_account"] = Formatting.TrayTooltip(fixture) == "AI Account Center";
        if (only is null || only.Equals("light", StringComparison.OrdinalIgnoreCase)) { await MotionChecks(report, fixture, measures); await RuntimeChecks(report, fixture, measures); await ResetPendingRender(report, fixture, capturedAt, directory); }
        foreach (var (key, value) in measures) report.Measurements[key] = Math.Round(value, 3);
        report.Passed = report.Checks.Values.All(value => value);
        return report;
    }

    private static async Task AgyExtraPoolRender(CheckReport report, string theme)
    {
        foreach (var width in new[] { 520, 760 })
        {
            var window = new MainWindow(new Preferences { Theme = theme, Hotkey = false }, loadConnection: false)
                { ShowActivated = false, Left = 40, Top = 40, Width = width, Height = 850 };
            var name = $"{theme}_antigravity_extra_quotas_{width}";
            try
            {
                window.UseFixtureConnection();
                window.Show();
                var sample = Checks.MixedAgyExtraPoolsFixture();
                var marked = sample.Accounts[1];
                window.ApplyDashboardSample(sample);
                await Settle(window);
                var scroll = FindUid(window.ContentPanel, "antigravity-quota-scroll") as ScrollViewer;
                var expected = new[]
                {
                    "gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly", "gemini-argon-wtu-weekly",
                    "cli-per-widget-weekly", "seven_day_custom",
                };
                var meters = All(window.ContentPanel).OfType<Meter>()
                    .Where(meter => meter.Key.StartsWith(marked.Id + "|", StringComparison.Ordinal)).ToArray();
                var captions = expected.Select(key => FindUid(window.ContentPanel, "agy-caption:" + key) as TextBlock).ToArray();
                var readable = scroll is { ScrollableWidth: > 0 }
                    && meters.Select(meter => meter.Key).SequenceEqual(expected.Select(key => marked.Id + "|" + key))
                    && captions.All(caption => caption is not null);
                var issue = $"scroll range {scroll?.ScrollableWidth}, meters {meters.Length}, captions {captions.Count(caption => caption is not null)}";
                if (readable && scroll is not null)
                {
                    var previousEnd = double.NegativeInfinity;
                    for (var i = 0; i < meters.Length; i++)
                    {
                        var caption = captions[i]!;
                        var meter = meters[i];
                        var offset = scroll.HorizontalOffset + X(caption, window) - X(scroll, window);
                        scroll.ScrollToHorizontalOffset(offset - (scroll.ViewportWidth - caption.ActualWidth) / 2);
                        await Settle(window);
                        var left = X(caption, window) - X(scroll, window);
                        var required = new FormattedText(caption.Text, CultureInfo.CurrentCulture, caption.FlowDirection,
                            new Typeface(caption.FontFamily, caption.FontStyle, caption.FontWeight, caption.FontStretch),
                            caption.FontSize, Brushes.Black, VisualTreeHelper.GetDpi(caption).PixelsPerDip).WidthIncludingTrailingWhitespace;
                        var alignment = Math.Abs(X(caption, window) - X(meter, window));
                        var fits = required <= caption.ActualWidth + 0.5 && left >= -0.5
                            && left + caption.ActualWidth <= scroll.ViewportWidth + 0.5 && alignment <= 1
                            && offset >= previousEnd - 0.5 && !meter.ValueClipped;
                        if (!fits && readable)
                            issue = $"column {i + 1}: caption {required:F1}/{caption.ActualWidth:F1}, left {left:F1}, viewport {scroll.ViewportWidth:F1}, alignment {alignment:F1}, value clipped {meter.ValueClipped}, overlap {previousEnd - offset:F1}";
                        readable &= fits;
                        previousEnd = offset + caption.ActualWidth;
                    }
                    var exactReadings = meters[4] is { DrawnUnavailable: true, ValueShown: "Unavailable" }
                        && meters[5].ValueShown == Formatting.Percent(92.75)
                        && meters[6].ValueShown == Formatting.Percent(81.24);
                    if (readable && !exactReadings) issue = "unavailable or decimal reading text differs";
                    readable &= exactReadings;
                    if (readable)
                    {
                        var lastOffset = scroll.HorizontalOffset;
                        window.ToggleDetailsForCheck(marked.Id);
                        await Settle(window);
                        var details = FindUid(window.ContentPanel, "details");
                        var anchored = details is not null && Math.Abs(X(details, window) - X(scroll, window)) <= 1
                            && Math.Abs(details.ActualWidth - scroll.ViewportWidth) <= 1;
                        window.ApplyDashboardSample(sample);
                        await Settle(window);
                        var refreshed = FindUid(window.ContentPanel, "antigravity-quota-scroll") as ScrollViewer;
                        var held = refreshed is not null && Math.Abs(refreshed.HorizontalOffset - lastOffset) <= 1;
                        window.ToggleDetailsForCheck(marked.Id);
                        await Settle(window);
                        readable = anchored && held && FindUid(window.ContentPanel, "details") is null;
                        if (!readable) issue = $"details anchored {anchored}, scroll offset held {held}";
                    }
                }
                report.Checks[name + "_captions_and_values_fit_when_scrolled"] = readable;
                if (!readable) report.Notes[name] = issue;
            }
            finally { window.AllowClose = true; window.Close(); }
        }
    }

    private static async Task MotionChecks(CheckReport report, AccountDashboard fixture, Dictionary<string, double> measures)
    {
        Motion.Enabled = true;
        Theme.Apply(ThemeMode.Light, animate: false);
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false) { ShowActivated = false, Left = 40, Top = 40, Width = 760, Height = 850 };
        try
        {
            window.UseFixtureConnection();
            window.Show();
            window.ApplyDashboardSample(Clone(fixture));
            await Settle(window);
            await Task.Delay(1200);
            var meter = All(window.ContentPanel).OfType<Meter>().First(candidate => candidate.Key == "codex:example-2|week");
            var startShown = meter.Shown;
            var changed = Clone(fixture);
            changed.Accounts.First(account => account.Id == "codex:example-2").Windows.First(window => window.Key == "seven_day").UsedPercent = 63;
            window.ApplyDashboardSample(changed);
            await Settle(window);
            var shownSamples = new List<double>();
            var started = DateTime.UtcNow;
            while ((DateTime.UtcNow - started).TotalMilliseconds < 1400)
            {
                shownSamples.Add(meter.Shown);
                await Task.Delay(16);
                await window.Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.Render);
            }
            bool Monotonic(List<double> values) { for (int i = 1; i < values.Count; i++) if (values[i] + 1e-6 < values[i - 1]) return false; return true; }
            measures["motion_meter_from"] = startShown; measures["motion_meter_max"] = shownSamples.Max(); measures["motion_meter_final"] = meter.Shown; measures["motion_meter_samples"] = shownSamples.Count;
            measures["motion_meter_distinct_frames"] = shownSamples.Distinct().Count();
            report.Checks["meter_eases_to_value_without_overshoot"] = Math.Abs(startShown - 9) < 0.01 && shownSamples.Max() <= 63 + 1e-6 && Math.Abs(meter.Shown - 63) < 0.01 && Monotonic(shownSamples) && shownSamples.Distinct().Count() > 3;
        }
        finally { window.AllowClose = true; window.Close(); Motion.Enabled = false; }
    }

    private static async Task SettingsAnimated(CheckReport report, MainWindow window, string directory, string key)
    {
        Motion.Enabled = true;
        Exception? dispatchError = null;
        void OnUnhandled(object sender, System.Windows.Threading.DispatcherUnhandledExceptionEventArgs args)
        { dispatchError ??= args.Exception; args.Handled = true; }
        window.Dispatcher.UnhandledException += OnUnhandled;
        try
        {
            try
            {
                window.ShowPanel();
                await Settle(window);
                Click(window.SettingsButton);
                await Settle(window);
                await Task.Delay(500);
                await Settle(window);
                var opened = window.SettingsOpen && window.SettingsButton.IsChecked == true;
                var segmented = All(window.SettingsPanel).OfType<Segmented>().FirstOrDefault();
                var previous = segmented?.Value;
                if (segmented is not null) segmented.Select(segmented.Value == "dark" ? "light" : "dark", true);
                await Settle(window);
                await Task.Delay(600);
                await Settle(window);
                var switched = segmented is not null && previous is not null && segmented.Value != previous;
                SavePng(window, Path.Combine(directory, $"settings-animated-{key}.png"));
                var thumbPlaced = ThumbOnSelected(segmented, window);
                PressEscape(window);
                await Settle(window);
                var closed = !window.SettingsOpen;
                report.Checks[key] = dispatchError is null && opened && switched && thumbPlaced && closed;
                report.Notes[key + "_parts"] = $"opened={opened} switched={switched} thumb={thumbPlaced} closed={closed} error={dispatchError is not null}";
            }
            catch (Exception error) { dispatchError ??= error; report.Checks[key] = false; }
            if (dispatchError is not null)
            {
                var message = dispatchError.Message.Split('\n', '\r').FirstOrDefault(line => line.Length > 0) ?? "";
                if (message.Length > 220) message = message[..220];
                var inner = dispatchError.InnerException is null ? "" : " < " + dispatchError.InnerException.GetType().Name;
                report.Notes[key + "_error"] = dispatchError.GetType().FullName + inner + ": " + message;
            }
        }
        finally { window.Dispatcher.UnhandledException -= OnUnhandled; Motion.Enabled = false; }
    }

    private static bool ThumbOnSelected(Segmented? segmented, MainWindow window)
    {
        if (segmented is null) return false;
        var thumb = All(segmented).OfType<Border>().FirstOrDefault();
        if (thumb is null || thumb.ActualWidth <= 0) return false;
        var thumbX = thumb.TranslatePoint(new Point(0, 0), window).X;
        return All(segmented).OfType<Button>().Where(button => button.IsVisible)
            .Any(button => Math.Abs(button.ActualWidth - thumb.ActualWidth) <= 1
                && Math.Abs(button.TranslatePoint(new Point(0, 0), window).X - thumbX) <= 1);
    }

    private static async Task RuntimeChecks(CheckReport report, AccountDashboard fixture, Dictionary<string, double> measures)
    {
        Motion.Enabled = true;
        Theme.Apply(ThemeMode.Light, animate: false);
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false) { ShowActivated = false, Width = 760, Height = 850 };
        try
        {
            window.UseFixtureConnection();
            window.ApplyDashboardSample(Clone(fixture));
            await Settle(window);
            GC.Collect(); GC.WaitForPendingFinalizers();
            var hiddenBefore = Theme.SubscriberCount;
            for (int i = 0; i < 20; i++) { window.ApplyDashboardSample(Clone(fixture)); await Settle(window); }
            GC.Collect(); GC.WaitForPendingFinalizers();
            var hiddenAfter = Theme.SubscriberCount;
            window.ShowPanel();
            await Settle(window); await Task.Delay(1500);
            var shownBefore = Theme.SubscriberCount;
            for (int i = 0; i < 20; i++) { window.ApplyDashboardSample(Clone(fixture)); await Settle(window); }
            await Task.Delay(1500);
            GC.Collect(); GC.WaitForPendingFinalizers();
            var shownAfter = Theme.SubscriberCount;
            measures["theme_handlers_hidden_before"] = hiddenBefore; measures["theme_handlers_hidden_after_20"] = hiddenAfter;
            measures["theme_handlers_shown_before"] = shownBefore; measures["theme_handlers_shown_after_20"] = shownAfter;
            report.Checks["theme_handlers_bounded_across_refreshes"] = hiddenAfter <= hiddenBefore && shownAfter <= shownBefore;

            async Task<double> CpuPercent(int seconds)
            {
                var process = System.Diagnostics.Process.GetCurrentProcess();
                process.Refresh(); var cpu = process.TotalProcessorTime; var clock = System.Diagnostics.Stopwatch.StartNew();
                await Task.Delay(seconds * 1000);
                process.Refresh();
                return (process.TotalProcessorTime - cpu).TotalMilliseconds / clock.Elapsed.TotalMilliseconds * 100;
            }
            window.HidePopup();
            window.SetRefreshingForCheck(true); var spunHidden = window.RefreshSpinning; window.SetRefreshingForCheck(false);
            window.ShowPanel(); await Settle(window);
            window.SetRefreshingForCheck(true); var spunShown = window.RefreshSpinning; window.SetRefreshingForCheck(false);
            report.Checks["refresh_spins_only_while_visible"] = !spunHidden && spunShown;
            await Task.Delay(3000);
            window.ShowPanel(); await Settle(window);
            var shownIdle = await CpuPercent(30);
            window.HidePopup();
            await Task.Delay(1000);
            var hiddenIdle = await CpuPercent(30);
            measures["idle_cpu_percent_shown_30s"] = shownIdle;
            measures["idle_cpu_percent_hidden_30s"] = hiddenIdle;
            report.Checks["idle_panel_uses_no_cpu"] = shownIdle < 10.0 && hiddenIdle < 10.0;
        }
        finally { window.AllowClose = true; window.Close(); Motion.Enabled = false; }
    }

    private static async Task ResetPendingRender(CheckReport report, AccountDashboard fixture, DateTimeOffset capturedAt, string directory)
    {
        var saved = Formatting.Now;
        Motion.Enabled = false;
        Theme.Apply(ThemeMode.Light, animate: false);
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false) { ShowActivated = false, Left = 40, Top = 40, Width = 760, Height = 850 };
        try
        {
            window.UseFixtureConnection();
            window.Show();
            var sample = Clone(fixture);
            var one = sample.Accounts.First(account => account.Id == "claude:example-1");
            one.SampledAt = capturedAt.AddHours(-2).ToString("O");
            var week = one.Windows.First(item => item.Key == "seven_day");
            week.ResetAt = capturedAt.AddHours(-1).ToString("O");
            var fable = one.Windows.First(item => item.Key == "seven_day_fable");
            fable.ResetAt = capturedAt.AddHours(-3).ToString("O");
            var two = sample.Accounts.First(account => account.Id == "claude:example-2");
            var twoWeek = two.Windows.First(item => item.Key == "seven_day");
            var codexTwo = sample.Accounts.First(account => account.Id == "codex:example-2");
            codexTwo.SampledAt = capturedAt.AddHours(-2).ToString("O");
            codexTwo.Windows.First(item => item.Key == "seven_day").ResetAt = capturedAt.AddHours(-1).ToString("O");
            var kimi = sample.Accounts.First(account => account.Provider == "kimi-code");
            kimi.SampledAt = capturedAt.AddMinutes(-30).ToString("O");
            var kimiWindow = kimi.Windows.First(item => item.Key == "5h");
            kimiWindow.ResetAt = capturedAt.AddMinutes(-10).ToString("O");
            window.ApplyDashboardSample(sample);
            await Settle(window);
            Meter Find(string key) => All(window.ContentPanel).OfType<Meter>().First(meter => meter.Key == key);
            var pending = Find("claude:example-1|week");
            report.Notes["reset_pending_compact_text"] = pending.ValueShown;
            report.Checks["reset_pending_meter_has_no_number_no_fill_never_zero"] = pending.Target is null && pending.DrawnUnavailable && pending.ValueShown.StartsWith("Reset ", StringComparison.Ordinal) && !pending.ValueClipped
                && !pending.ValueShown.Contains('%') && pending.ResetShown.Length == 0 && pending.TooltipText.Contains("new reading pending", StringComparison.Ordinal);
            var codexPending = Find("codex:example-2|week");
            report.Notes["reset_pending_codex_text"] = codexPending.ValueShown;
            report.Checks["reset_pending_codex_cell_whole_without_number_or_notch"] = codexPending.Target is null && codexPending.DrawnUnavailable && codexPending.ValueShown.StartsWith("Reset ", StringComparison.Ordinal) && !codexPending.ValueClipped
                && !All(codexPending).Any(element => element is Border { Width: 2, Height: 12 } notch && notch.IsVisible);
            var before = Find("claude:example-1|fable");
            report.Checks["reset_passed_before_the_sample_shows_the_reading"] = before.Target == fable.UsedPercent && !before.DrawnUnavailable && before.ValueShown.EndsWith("%", StringComparison.Ordinal);
            var ahead = Find("claude:example-2|week");
            report.Checks["reset_still_ahead_shows_the_reading"] = ahead.Target == twoWeek.UsedPercent && !ahead.DrawnUnavailable;
            var card = Find(kimi.Id + "|5h");
            report.Notes["reset_pending_card_reset"] = card.ResetShown;
            report.Checks["reset_pending_provider_card_says_pending_with_the_reset"] = card.Target is null && card.DrawnUnavailable && card.ValueShown == "Pending" && card.ResetShown.StartsWith("Reset at ", StringComparison.Ordinal);
            window.ToggleDetailsForCheck("claude:example-1");
            await Settle(window);
            var detail = Find("detail:claude:example-1|seven_day");
            report.Notes["reset_pending_detail_text"] = detail.LongResetShown;
            report.Checks["reset_pending_details_say_pending_with_the_reset"] = detail.Target is null && detail.DrawnUnavailable && detail.ValueShown == "Pending" && detail.LongResetShown.EndsWith(" · new reading pending", StringComparison.Ordinal);
            SavePng(window, Path.Combine(directory, "reset-pending-light.png"));
            window.ToggleDetailsForCheck("claude:example-1");

            Formatting.Now = () => capturedAt.AddSeconds(5);
            var soon = Clone(fixture);
            soon.Accounts.First(account => account.Id == "claude:example-2").Windows.First(item => item.Key == "seven_day").ResetAt = capturedAt.AddSeconds(35).ToString("O");
            window.ApplyDashboardSample(soon);
            await Settle(window);
            var shownBefore = Find("claude:example-2|week").Target is double;
            window.ReevaluateResets();
            var keptReading = Find("claude:example-2|week").Target is double;
            Formatting.Now = () => capturedAt.AddSeconds(65);
            window.ReevaluateResets();
            await Settle(window);
            var flipped = Find("claude:example-2|week");
            report.Notes["reset_flip_text"] = flipped.ValueShown;
            report.Checks["refresh_timer_flips_a_window_when_its_reset_passes"] = shownBefore && keptReading && flipped.Target is null && flipped.DrawnUnavailable && flipped.ValueShown.StartsWith("Reset ", StringComparison.Ordinal) && !flipped.ValueClipped;
        }
        finally { Formatting.Now = saved; window.AllowClose = true; window.Close(); }
    }

    private static async Task SignInStates(CheckReport report, Dictionary<string, double> measures, string directory, string name)
    {
        var expected = new (SignInState State, string Title, string[] Open, string? Variant)[]
        {
            (SignInState.FirstRun, "Connect this PC", new[] { "addr", "acts" }, null),
            (SignInState.Password, "Sign in to pair", new[] { "creds", "device", "acts" }, null),
            (SignInState.SetupCode, "Set up sign-in", new[] { "creds", "setup", "acts" }, null),
            (SignInState.Pairing, "Pairing this PC", new[] { "steps", "acts" }, null),
            (SignInState.NotLocal, "This address isn't on your local network", new[] { "addr", "guide", "acts" }, null),
            (SignInState.PairingOff, "Pairing is turned off for remote computers", new[] { "acts" }, null),
            (SignInState.WrongPassword, "Sign in to pair", new[] { "creds", "device", "acts" }, null),
            (SignInState.RateLimited, "Sign in to pair", new[] { "banner", "creds", "device", "acts" }, null),
            (SignInState.Unreachable, "Can't reach that address", new[] { "addr", "acts" }, null),
            (SignInState.WrongAddress, "That isn't a dashboard address", new[] { "addr", "acts" }, null),
            (SignInState.Securing, "Securing this tray", new[] { "steps" }, null),
            (SignInState.SignedOut, "This tray was signed out", new[] { "creds", "device", "acts" }, null),
            (SignInState.SignedOutAll, "This tray was signed out", new[] { "creds", "device", "acts" }, null),
            (SignInState.Expired, "This tray was signed out", new[] { "creds", "device", "acts" }, null),
            (SignInState.Success, "Paired", new[] { "steps", "acts" }, null),
            (SignInState.Password, "Sign in to re-pair", new[] { "banner", "creds", "device", "acts" }, "repair"),
            (SignInState.Unreachable, "Can't reach that address", new[] { "banner", "addr", "acts" }, "repair"),
            (SignInState.Password, "Sign in to pair this tray", new[] { "banner", "creds", "device", "acts" }, "upgrade"),
            (SignInState.Password, "Sign in with your password", new[] { "creds", "acts" }, "legacy"),
            (SignInState.PairingOff, "Pairing is turned off for remote computers", new[] { "acts" }, "fallback"),
            (SignInState.Unreachable, "Can't reach that address", new[] { "banner", "addr", "acts" }, "uncertain"),
        };
        var regions = new[] { "banner", "addr", "guide", "creds", "setup", "device", "steps", "acts" };
        foreach (var (state, title, open, variant) in expected)
        {
            var tag = $"{name}_signin_{state.ToString().ToLowerInvariant()}{(variant is null ? "" : "_" + variant)}";
            var window = new MainWindow(new Preferences { Theme = name, Hotkey = false }, loadConnection: false) { ShowActivated = false, Left = 40, Top = 40, Width = 760, Height = 850 };
            try
            {
                window.Show();
                window.PresetSignInForCheck(state, variant == "repair", variant);
                await Settle(window);
                var view = window.SignIn;
                SavePng(window, Path.Combine(directory, tag + ".png"));
                var area = view.TranslatePoint(new Point(0, 0), window);
                var card = view.Card.TranslatePoint(new Point(0, 0), window);
                var cardBottom = card.Y + view.Card.ActualHeight;
                var areaBottom = area.Y + view.ActualHeight;
                measures[tag + "_card_top"] = card.Y - area.Y; measures[tag + "_card_room_below"] = areaBottom - cardBottom;
                report.Checks[tag + "_title"] = view.TitleText == title;
                report.Checks[tag + "_card_inside_area_and_clear_of_footer"] = card.Y >= area.Y && cardBottom <= areaBottom && cardBottom <= window.Footer.TranslatePoint(new Point(0, 0), window).Y;
                report.Checks[tag + "_regions"] = regions.All(region => view.RegionOpen(region) == open.Contains(region));
                report.Checks[tag + "_no_text_cut_off"] = NoClippedText(view.Card);
                var label = All(view.PrimaryButton).OfType<TextBlock>().FirstOrDefault(block => block.IsVisible && block.Opacity > 0.5 && block.Text.Length > 0);
                if (view.RegionOpen("acts") && label is not null && label.ActualWidth > 0)
                {
                    var buttonMid = view.PrimaryButton.TranslatePoint(new Point(view.PrimaryButton.ActualWidth / 2, 0), window).X;
                    var parent = (FrameworkElement)VisualTreeHelper.GetParent(label);
                    var labelMid = parent.TranslatePoint(new Point(parent.ActualWidth / 2, 0), window).X;
                    report.Checks[tag + "_primary_label_centred"] = Math.Abs(buttonMid - labelMid) <= 1;
                }
                report.Notes[tag + "_status"] = window.StatusText.Text;
                if (variant is "fallback") report.Checks[tag + "_offers_the_password"] = FindUid(view, "si-use-password") is Button { IsVisible: true };
                if (variant is "uncertain") report.Checks[tag + "_never_says_unchanged"] = view.BannerText.StartsWith("The current key may have been replaced", StringComparison.Ordinal) && view.AltButton.Content as string == "Back to usage";
                if (variant is "upgrade") report.Checks[tag + "_speaks_of_the_saved_password"] = view.BannerText.StartsWith("Pairing replaces the saved password", StringComparison.Ordinal) && window.StatusText.Text == "Pairing · the saved password still works";
            }
            catch (Exception error) { report.Checks[tag + "_rendered"] = false; report.Notes[tag] = error.GetType().Name + ": " + error.Message; }
            finally { window.AllowClose = true; window.Close(); }
        }
    }

    private static async Task PairedSettings(CheckReport report, AccountDashboard fixture, string directory, string name)
    {
        var window = new MainWindow(new Preferences { Theme = name, Hotkey = false }, loadConnection: false) { ShowActivated = false, Left = 40, Top = 40, Width = 760, Height = 850 };
        try
        {
            window.UsePairedFixtureConnection();
            window.ConnectionLineForRender = new AuthCheck { Connection = new AuthConnection { Peer = "192.168.1.31", Trusted = true } };
            window.Show();
            window.ApplyDashboardSample(Clone(fixture));
            window.OpenSettings();
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"settings-paired-{name}.png"));
            var card = FindUid(window.SettingsPanel, "settings-connection");
            var who = FindUid(window.SettingsPanel, "settings-connection-who") as TextBlock;
            var via = FindUid(window.SettingsPanel, "settings-this-connection") as TextBlock;
            var whoText = who is null ? "" : new System.Windows.Documents.TextRange(who.ContentStart, who.ContentEnd).Text;
            report.Notes[$"{name}_settings_paired_who"] = whoText;
            report.Checks[$"{name}_settings_paired_connection_card"] = card is not null && whoText.StartsWith("Paired as Windows tray", StringComparison.Ordinal)
                && via?.Text == "This connection: 192.168.1.31, trusted local network" && FindUid(window.SettingsPanel, "settings-repair") is Button { IsVisible: true, IsEnabled: true }
                && FindUid(window.SettingsPanel, "settings-change-address") is Button { IsVisible: true, IsEnabled: true }
                && FindUid(window.SettingsPanel, "settings-disconnect") is Button { IsVisible: true, IsEnabled: true } && NoClippedText(card!);
            if (FindUid(window.SettingsPanel, "settings-disconnect") is Button disconnect) Click(disconnect);
            await Settle(window);
            SavePng(window, Path.Combine(directory, $"settings-disconnect-{name}.png"));
            var line = FindUid(window.SettingsPanel, "settings-disconnect-line");
            var text = FindUid(window.SettingsPanel, "settings-disconnect-text") as TextBlock;
            report.Checks[$"{name}_settings_disconnect_confirm"] = line is { IsVisible: true, ActualHeight: > 0 } && text?.Text.StartsWith("Disconnect this Windows tray?", StringComparison.Ordinal) == true
                && FindUid(window.SettingsPanel, "settings-disconnect-yes") is Button { IsVisible: true } && FindUid(window.SettingsPanel, "settings-disconnect-cancel") is Button { IsVisible: true }
                && NoClippedText(card!) && window.ClientForCheck is { Paired: true };
        }
        catch (Exception error) { report.Checks[$"{name}_settings_paired_rendered"] = false; report.Notes[$"{name}_settings_paired"] = error.GetType().Name + ": " + error.Message; }
        finally { window.AllowClose = true; window.Close(); }
    }

    private static bool NoClippedText(FrameworkElement root)
    {
        foreach (var block in All(root).OfType<TextBlock>().Where(block => block.IsVisible && block.ActualWidth > 0 && block.TextWrapping == TextWrapping.NoWrap && block.Text.Length > 0))
        {
            var typeface = new Typeface(block.FontFamily, block.FontStyle, block.FontWeight, block.FontStretch);
            var width = new FormattedText(block.Text, CultureInfo.CurrentCulture, FlowDirection.LeftToRight, typeface, block.FontSize, Brushes.Black, VisualTreeHelper.GetDpi(block).PixelsPerDip).WidthIncludingTrailingWhitespace;
            if (block.TextTrimming == TextTrimming.None && width > block.ActualWidth + 0.75) return false;
        }
        return true;
    }

    private static bool TrayMenu(string path)
    {
        using var menu = TrayIcon.CreateStyledMenu();
        TrayIcon.Populate(menu, null, null, null, null, null);
        menu.Show(new System.Drawing.Point(-4000, -4000));
        try
        {
            var size = menu.Size;
            using var bitmap = new System.Drawing.Bitmap(size.Width, size.Height);
            menu.DrawToBitmap(bitmap, new System.Drawing.Rectangle(0, 0, size.Width, size.Height));
            bitmap.Save(path, System.Drawing.Imaging.ImageFormat.Png);
            var labels = menu.Items.OfType<System.Windows.Forms.ToolStripItem>().Select(item => item.Text).ToArray();
            return labels.SequenceEqual(new[] { "AI Account Center", "Open accounts", "Open dashboard", "Refresh now", "Settings", "", "Quit AI Account Center" })
                && menu.Items.OfType<System.Windows.Forms.ToolStripMenuItem>().All(item => item.Image is not null && item.Font.FontFamily.Name == "Instrument Sans")
                && menu.Items.OfType<System.Windows.Forms.ToolStripMenuItem>().Count(item => !item.Enabled) == 1
                && menu.Renderer is System.Windows.Forms.ToolStripProfessionalRenderer && menu.BackColor.ToArgb() == TrayIcon.ToDrawing("Card").ToArgb();
        }
        finally { menu.Close(); }
    }

    private static async Task Settle(Window window)
    {
        window.UpdateLayout();
        await window.Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.Loaded);
        await window.Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.Render);
        window.UpdateLayout();
        await window.Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.ApplicationIdle);
    }

    public static void SavePng(FrameworkElement element, string path, double scale = 2)
    {
        var width = (int)Math.Ceiling(element.ActualWidth * scale);
        var height = (int)Math.Ceiling(element.ActualHeight * scale);
        var bitmap = new RenderTargetBitmap(width, height, 96 * scale, 96 * scale, PixelFormats.Pbgra32);
        var visual = new DrawingVisual();
        using (var context = visual.RenderOpen())
        {
            context.DrawRectangle(new SolidColorBrush(Color.FromRgb(0xD9, 0xDF, 0xE5)), null, new Rect(0, 0, element.ActualWidth, element.ActualHeight));
            context.DrawRectangle(new VisualBrush(element), null, new Rect(0, 0, element.ActualWidth, element.ActualHeight));
        }
        bitmap.Render(visual);
        var encoder = new PngBitmapEncoder(); encoder.Frames.Add(BitmapFrame.Create(bitmap));
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(path))!);
        using var output = File.Create(path);
        encoder.Save(output);
    }

    private static void Click(System.Windows.Controls.Primitives.ButtonBase button) =>
        typeof(System.Windows.Controls.Primitives.ButtonBase).GetMethod("OnClick", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance)!.Invoke(button, null);

    private static void PressEscape(Window window)
    {
        var source = PresentationSource.FromVisual(window);
        if (source is null) return;
        window.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source, 0, Key.Escape) { RoutedEvent = Keyboard.PreviewKeyDownEvent });
    }

    private static Meter? DetailMeter(DependencyObject parent, string key)
    {
        foreach (var child in LogicalTreeHelper.GetChildren(parent).OfType<DependencyObject>())
        {
            if (child is Meter meter && meter.Kind == MeterKind.Detail && meter.Key == key) return meter;
            if (DetailMeter(child, key) is { } found) return found;
        }
        return null;
    }

    public static FrameworkElement? FindUid(DependencyObject parent, string uid)
    {
        foreach (var child in LogicalTreeHelper.GetChildren(parent).OfType<FrameworkElement>())
        {
            if (child.Uid == uid) return child;
            var nested = FindUid(child, uid);
            if (nested is not null) return nested;
        }
        return null;
    }

    private static IEnumerable<FrameworkElement> All(DependencyObject parent)
    {
        foreach (var child in LogicalTreeHelper.GetChildren(parent).OfType<FrameworkElement>())
        {
            yield return child;
            foreach (var nested in All(child)) yield return nested;
        }
    }

    private static double X(FrameworkElement element, Window window) => element.TranslatePoint(new Point(0, 0), window).X;

    private static double Y(FrameworkElement element, Window window) => element.TranslatePoint(new Point(0, 0), window).Y;

    private static bool Columns(MainWindow window, Dictionary<string, double> measures, string tag)
    {
        var names = new List<double>(); var meters = new List<double>();
        foreach (var provider in new[] { "claude", "codex", "antigravity" })
        {
            var section = FindUid(window.ContentPanel, "section:" + provider);
            if (section is null) return false;
            var nameBlock = All(section).FirstOrDefault(element => element.Uid == "section-name");
            if (nameBlock is null) return false;
            names.Add(X(nameBlock, window));
            var first = All(section).OfType<Meter>().Where(meter => meter.IsVisible).Select(meter => X(meter, window)).DefaultIfEmpty(double.NaN).Min();
            meters.Add(first);
            measures[$"{tag}_{provider}_name_x"] = names[^1]; measures[$"{tag}_{provider}_first_meter_x"] = first;
        }
        return names.Max() - names.Min() <= 0.5 && meters.Max() - meters.Min() <= 0.5;
    }

    private static bool Headings(MainWindow window, AccountDashboard fixture)
    {
        var rows = fixture.Accounts.Where(account => account.Provider is "claude" or "codex" or "antigravity").ToArray();
        if (rows.Length == 0) return false;
        foreach (var account in rows)
        {
            if (FindUid(window.ContentPanel, "account-heading:" + account.Id) is not TextBlock heading) return false;
            if (FindUid(window.ContentPanel, "account-meta:" + account.Id) is not TextBlock meta) return false;
            var line = new System.Windows.Documents.TextRange(meta.ContentStart, meta.ContentEnd).Text;
            if (heading.Text != account.Label) return false;
            if (account.Email is { Length: > 0 } email && !line.Contains(email, StringComparison.Ordinal)) return false;
        }
        return true;
    }

    private static bool Fable(MainWindow window)    {
        var max = new[] { "claude:example-1", "claude:example-3", "claude:example-4" };
        var meters = All(window.ContentPanel).OfType<Meter>().ToArray();
        return max.All(id => meters.Any(meter => meter.Key == id + "|fable" && meter.Target == 0))
            && meters.Any(meter => meter.Key == "claude:example-2|fable" && meter.ValueShown == "Not on plan");
    }

    private static IEnumerable<Meter> FindMetersIn(DependencyObject parent) => All(parent).OfType<Meter>();

    private static bool Order(MainWindow window, string[] expected)
    {
        var uids = window.ContentPanel.Children.OfType<FrameworkElement>().Select(element => element.Uid).Where(uid => uid.Length > 0).ToArray();
        return uids.SequenceEqual(expected);
    }

    public static bool FontResolves()
    {
        bool ok = true;
        foreach (var (family, weight, stretch) in new[] { (Theme.Sans, FontWeights.Normal, FontStretches.Normal), (Theme.Sans, FontWeights.Medium, FontStretches.Normal), (Theme.Sans, FontWeights.SemiBold, FontStretches.Normal), (Theme.Sans, FontWeights.Bold, FontStretches.Normal), (Theme.Numerals, FontWeights.SemiBold, FontStretches.Normal) })
        {
            var typeface = new Typeface(family, FontStyles.Normal, weight, stretch);
            if (!typeface.TryGetGlyphTypeface(out var glyphs)) { ok = false; continue; }
            var name = glyphs.Win32FamilyNames.Values.FirstOrDefault() ?? "";
            ok &= name.StartsWith("Instrument Sans", StringComparison.Ordinal) && glyphs.Weight == weight;
            var advances = "0123456789%".Select(c => glyphs.AdvanceWidths[glyphs.CharacterToGlyphMap[c]]).Distinct().Count();
            ok &= advances == 1;
        }
        return ok;
    }
}
