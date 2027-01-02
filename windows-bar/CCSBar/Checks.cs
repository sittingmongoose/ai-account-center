using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace CCSBar;

public sealed class CheckReport
{
    public string CheckedAt { get; set; } = DateTimeOffset.UtcNow.ToString("O");
    public bool Passed { get; set; }
    public Dictionary<string, bool> Checks { get; set; } = new();
    public Dictionary<string, double> Measurements { get; set; } = new();
    public Dictionary<string, string> Notes { get; set; } = new();
    public int? Accounts { get; set; }
    public Dictionary<string, int>? Providers { get; set; }
    public bool ReadOnly { get; set; } = true;
}

public static partial class Checks
{
    public static async Task<CheckReport> Run()
    {
        var report = new CheckReport();
        await ReviewR2Checks(report);
        StartupArgumentChecks(report);
        await StartupArgumentRefusalChecks(report);
        var windowFields = typeof(MainWindow).GetFields(System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic);
        report.Checks["tray_window_has_no_cards_section"] = windowFields.All(field => !field.Name.Contains("TrayCards", StringComparison.Ordinal))
            && !typeof(Checks).Assembly.GetTypes().Any(type => type.Name.Contains("TrayCard", StringComparison.Ordinal));
        AntigravityHomeParityChecks(report);
        AntigravityServiceChecks(report);
        SharedTrayTableChecks(report);
        ApiCreditsChecks(report);
        report.Checks["cursor_plan_names_are_provider_scoped"] = Formatting.PlanLabel("plus", "cursor") == "X Plus" && Formatting.PlanLabel("plus", "codex") == "Plus";
        report.Checks["new_and_legacy_cursor_ultra_remain_distinct"] = Formatting.PlanLabel("unified_ultra", "cursor") == "X Ultra" && Formatting.PlanLabel("ultra", "cursor") == "Cursor Ultra";
        report.Checks["antigravity_rows_show_no_plan_other_providers_keep_theirs"] = Formatting.PlanLabel("Google AI Pro", "antigravity") == "" && Formatting.PlanLabel("ultra", "antigravity") == "" && Formatting.PlanLabel("max", "claude") == "Max" && Formatting.PlanLabel("plus", "codex") == "Plus";
        var oldServerAccount = JsonSerializer.Deserialize<DashboardAccount>("""
            {"id":"agy-old-server","provider":"antigravity","providerLabel":"Antigravity","label":"Old server","plan":"Google AI Pro","platform":"windows","source":"Fixture","status":"ok","googleCloudProject":"old-project",
             "antigravityPlan":{"class":"free","quotaPolicy":"weekly","summary":"Weekly quota only.","models":["Gemini 3.8 Flash"],"thirdPartyModels":false,"creditsOverage":true},
             "windows":[{"key":"cli-gemini-weekly","label":"Gemini Models · Weekly","usedPercent":4,"windowMinutes":10080},
                        {"key":"google-ai-credits","label":"Google AI credits","kind":"balance","used":0,"limit":250,"remaining":250,"unit":"credits"}]}
            """, Formatting.Json)!;
        report.Checks["antigravity_old_server_plan_and_credits_keys_are_ignored"] = Formatting.VisibleWindows(oldServerAccount).Select(window => window.Key).SequenceEqual(new[] { "cli-gemini-weekly" })
            && MainWindow.AntigravityMissingLabel(oldServerAccount, "cli-3p-5h") == "Unavailable"
            && MainWindow.AntigravityMissingLabel(oldServerAccount, "cli-gemini-5h") == "Unavailable";
        report.Checks["cursor_legacy_and_unknown_plans_are_preserved"] = Formatting.PlanLabel("pro_plus", "cursor") == "Pro+" && Formatting.PlanLabel("future-plan", "cursor") == "future-plan" && Formatting.PlanLabel(null, "cursor") == "";
        var interval = JsonSerializer.Deserialize<AccountRefreshSettings>("{\"refreshIntervalSeconds\":120}", Formatting.Json)!;
        report.Checks["saved_usage_refresh_interval_decoded"] = interval.ValidatedInterval == 120;
        report.Checks["invalid_usage_refresh_interval_defaults"] = new AccountRefreshSettings { RefreshIntervalSeconds = 1 }.ValidatedInterval == 60;
        report.Checks["unknown_quota_is_not_zero"] = new QuotaWindow().DisplayPercent is null;
        report.Checks["over_limit_quota_preserves_actual_percentage"] = new QuotaWindow { UsedPercent = 120 }.DisplayPercent == 120;
        report.Checks["invalid_quota_is_not_displayed"] = new[] { -1d, double.NaN, double.PositiveInfinity, double.NegativeInfinity }.All(value => new QuotaWindow { UsedPercent = value, RemainingPercent = 20 }.DisplayPercent is null);
        report.Checks["cached_numeric_usage_is_usable"] = new DashboardAccount { Status = "cached", Windows = new List<QuotaWindow> { new() { UsedPercent = 120 } } }.HasUsableUsage;
        report.Checks["empty_or_invalid_windows_are_not_usable"] = !new DashboardAccount { Status = "cached", Windows = new List<QuotaWindow> { new(), new() { UsedPercent = double.NaN, Remaining = double.PositiveInfinity } } }.HasUsableUsage;
        report.Checks["remaining_quota_converted_to_used"] = new QuotaWindow { RemainingPercent = 20 }.DisplayPercent == 80;
        var namedAccount = new DashboardAccount { Id = "codex:named", Provider = "codex", Label = "Work account", Email = "named@example.invalid" };
        var namelessAccount = new DashboardAccount { Id = "codex:nameless", Provider = "codex", Label = "", Email = "only@example.invalid" };
        var addressLabel = new DashboardAccount { Id = "codex:same", Provider = "codex", Label = "same@example.invalid", Email = "same@example.invalid" };
        var keyAccount = new DashboardAccount { Id = "opencode-go:usage:cdae4b3e", Provider = "opencode-go", Label = "Key cdae4b3e" };
        report.Checks["account_heading_is_the_label_and_the_email_follows"] = Formatting.AccountHeading(namedAccount) == "Work account"
            && Formatting.AccountEmailLine(namedAccount) == "named@example.invalid";
        report.Checks["blank_label_falls_back_to_the_email_once"] = Formatting.AccountHeading(namelessAccount) == "only@example.invalid"
            && Formatting.AccountEmailLine(namelessAccount) is null;
        report.Checks["a_label_that_is_the_address_is_not_drawn_twice"] = Formatting.AccountHeading(addressLabel) == "same@example.invalid"
            && Formatting.AccountEmailLine(addressLabel) is null;
        report.Checks["an_opencode_key_row_keeps_its_name_without_an_email_line"] = Formatting.AccountHeading(keyAccount) == "Key cdae4b3e"
            && Formatting.AccountEmailLine(keyAccount) is null;
        report.Checks["unknown_reset_is_not_inferred"] = Formatting.Reset(null) == "Reset time unavailable" && Formatting.ShortReset(null) == "Reset unavailable";
        report.Checks["expired_reset_indicates_wait"] = Formatting.Reset("2026-01-01T00:00:00Z", DateTimeOffset.Parse("2026-01-02T00:00:00Z")).Contains("awaiting update", StringComparison.Ordinal);
        report.Checks["future_reset_has_countdown"] = Formatting.Reset("2026-01-02T02:00:00Z", DateTimeOffset.Parse("2026-01-02T00:00:00Z")).Contains("2h 0m", StringComparison.Ordinal);
        report.Checks["old_sample_displays_date"] = Formatting.Sampled("2025-01-01T00:00:00Z") == "Updated " + DateTimeOffset.Parse("2025-01-01T00:00:00Z").ToLocalTime().ToString("MMM d, h:mm tt", System.Globalization.CultureInfo.CurrentCulture);
        report.Checks["expiration_is_distinct_from_reset"] = Formatting.Expiration("2027-01-01T00:00:00Z").StartsWith("Expires ", StringComparison.Ordinal) && Formatting.Expiration(null) == "Expiration date unavailable";
        report.Checks["balance_fraction_preserved_without_currency_inference"] = Formatting.Amount(42.75, null) == "42.75" && !Formatting.Amount(42.75, null).Contains("USD", StringComparison.Ordinal);
        report.Checks["displayed_fractions_round_to_two_decimals"] = Formatting.Amount(123.4567, "USD") == "$123.46" && Formatting.Amount(1000, null) == "1,000";
        report.Checks["money_is_written_the_way_home_writes_it"] =
            Formatting.Amount(2.5, "USD") == "$2.50"
            && Formatting.Amount(20, "USD") == "$20.00"
            && Formatting.Amount(1, "USD") == "$1.00"
            && Formatting.Amount(-2.25, "USD") == "-$2.25"
            && Formatting.Amount(1234.5, "USD") == "$1,234.50"
            && Formatting.Amount(1000000, "USD") == "$1,000,000.00"
            && Formatting.Amount(0.004, "USD") == "$0.00"
            && Formatting.Amount(1.005, "USD") == "$1.01"
            && Formatting.Amount(0.285, "USD") == "$0.29"
            && Formatting.Amount(-0.415, "USD") == "-$0.42"
            && Formatting.Amount(0.286, "USD") == "$0.29"
            && Formatting.Amount(0.125, "USD") == "$0.13"
            && Formatting.Amount(3.765, "USD") == "$3.77";
        report.Checks["a_counted_unit_drops_its_s_at_exactly_one"] =
            Formatting.Amount(1, "packs") == "1 pack"
            && Formatting.Amount(2, "packs") == "2 packs"
            && Formatting.Amount(1, "resets") == "1 reset"
            && Formatting.Amount(0, "resets") == "0 resets"
            && Formatting.Amount(1, "quota") == "1 quota"
            && Formatting.Amount(1, "es") == "1 es"
            && Formatting.Amount(1, "us") == "1 us"
            && Formatting.Amount(1, null) == "1";
        report.Checks["the_line_under_a_meter_is_home_s_own"] =
            MainWindow.AmountPair(7.5, 45, "USD") == "7.5 of 45 USD"
            && MainWindow.AmountPair(7.5, 45, "EUR") == "7.5 of 45 EUR"
            && MainWindow.AmountPair(180, 2000000, "credits") == "180 of 2M credits"
            && MainWindow.AmountPair(79938587900, 1600000000000, "weighted tokens") == "79.94B of 1.6T weighted tokens"
            && MainWindow.AmountPair(4323329364180, 4800000000000, "weighted tokens") == "4.32T of 4.8T weighted tokens"
            && MainWindow.AmountPair(45109.83, 180000, "credits") == "45.11K of 180,000 credits"
            && MainWindow.AmountPair(999999, 1000000, "credits") == "1M of 1M credits"
            && MainWindow.AmountPair(21, 100, null) == "21 of 100";
        report.Checks["home_s_compact_words"] =
            Formatting.Compact(0) == "0" && Formatting.Compact(999) == "999"
            && Formatting.Compact(1000) == "1K" && Formatting.Compact(1234) == "1.23K"
            && Formatting.Compact(45109.83) == "45.11K" && Formatting.Compact(999999) == "1M"
            && Formatting.Compact(1600000000000) == "1.6T" && Formatting.Compact(-2500) == "-2.5K"
            && Formatting.Decimal2(999) == "999" && Formatting.Decimal2(1234.5) == "1,234.5"
            && Formatting.Decimal2(180000) == "180,000" && Formatting.Decimal2(1.005) == "1.01";
        var failedReadWindow = new QuotaWindow { Key = "weekly", Label = "Weekly", Kind = "rate_limit", Unit = "credits", Used = 21, Limit = 100, Status = "unavailable" };
        var failedReadAccount = new DashboardAccount { Id = "cursor:failed-meter", Provider = "cursor", Windows = new List<QuotaWindow> { failedReadWindow } };
        var restatesWindow = new QuotaWindow { Key = "weekly", Label = "Weekly", Kind = "rate_limit", Used = 21, Limit = 100, UsedPercent = 21 };
        report.Checks["a_failed_read_keeps_no_meter_line"] =
            MainWindow.AmountPair(21, 100, "credits") == "21 of 100 credits"
            && MainWindow.AmountText(failedReadAccount, failedReadWindow) is null;
        report.Checks["a_hundred_restates_its_percent_and_keeps_no_line"] = MainWindow.AmountText(failedReadAccount, restatesWindow) is null;
        var rawQuota = new QuotaWindow { Key = "monthly", Label = "Monthly", Used = 49.8765, Limit = 500.4321, UsedPercent = 9.966683, Remaining = 450.5556 };
        Formatting.Amount(rawQuota.Remaining.Value, null);
        report.Checks["presentation_rounding_preserves_raw_precision"] = rawQuota.Used == 49.8765 && rawQuota.Limit == 500.4321 && rawQuota.UsedPercent == 9.966683 && rawQuota.Remaining == 450.5556;
        var pro = new DashboardAccount { Provider = "codex", Windows = new List<QuotaWindow> { new() { Key = "five_hour", Label = "5h", WindowMinutes = 300 }, new() { Key = "weekly", Label = "Weekly", UsedPercent = 8 }, new() { Key = "extra_additional_2", Label = "Chat pass weekly", UsedPercent = 20 } } };
        report.Checks["pro_unreported_fivehour_and_chatpass_hidden"] = Formatting.VisibleWindows(pro).Select(window => window.Key).SequenceEqual(new[] { "weekly" });
        pro.Windows[0].UsedPercent = 120;
        report.Checks["reported_lex_fivehour_retained"] = Formatting.VisibleWindows(pro).Any(window => window.Key == "five_hour" && window.DisplayPercent == 120);
        var fullCodex = JsonSerializer.Deserialize<DashboardAccount>("""
            {"provider":"codex","capabilities":{"codexProfile":"lex"},"windows":[
                {"key":"extra_additional_1","label":"Additional 5-hour quota","kind":"rate_limit","windowMinutes":300,"usedPercent":92,"resetAt":"2027-01-01T12:00:00Z"},
                {"key":"five_hour","label":"5h","kind":"rate_limit","windowMinutes":300,"usedPercent":0,"resetAt":"2027-01-01T13:00:00Z"},
                {"key":"seven_day","label":"Weekly","kind":"rate_limit","windowMinutes":10080,"usedPercent":27,"resetAt":"2027-01-05T12:00:00Z"},
                {"key":"extra_monthly","label":"Additional monthly quota","kind":"rate_limit","windowMinutes":43200,"usedPercent":71},
                {"key":"extra_balance","label":"Extra credits","kind":"balance","remaining":42.75},
                {"key":"extra_chat","label":"Chat pass quota","kind":"rate_limit","windowMinutes":300,"usedPercent":80}]}
            """, Formatting.Json)!;
        report.Checks["codex_full_dto_primary_only_exact_canonical_core_keys"] = Formatting.CodexPrimaryWindows(fullCodex).Select(window => window.Key).SequenceEqual(new[] { "five_hour", "seven_day" });
        report.Checks["codex_canonical_zero_is_real_and_extra_quotas_stay_in_details"] = Formatting.CodexPrimaryWindows(fullCodex)[0].DisplayPercent == 0 && fullCodex.Windows.Count == 6 && Formatting.VisibleWindows(fullCodex).Select(window => window.Key).SequenceEqual(new[] { "extra_additional_1", "five_hour", "seven_day", "extra_monthly", "extra_balance" });
        fullCodex.Windows.RemoveAll(window => window.Key is "five_hour" or "seven_day");
        report.Checks["codex_no_core_dto_does_not_promote_additional_duration_or_balance"] = Formatting.CodexPrimaryWindows(fullCodex).Length == 0 && Formatting.VisibleWindows(fullCodex).Length == 3 && fullCodex.Windows.Any(window => window.WindowMinutes == 300 && window.DisplayPercent == 92);
        fullCodex.Windows.Add(new() { Key = "five_hour", Label = "5h", WindowMinutes = 300 });
        fullCodex.Windows.Add(new() { Key = "seven_day", Label = "Weekly", WindowMinutes = 10080, UsedPercent = 0 });
        report.Checks["codex_absent_fivehour_not_substituted_by_extra"] = Formatting.CodexPrimaryWindows(fullCodex)
            .Select(window => (window.Key, window.DisplayPercent)).SequenceEqual(new[] { ("seven_day", (double?)0) });
        var claude = new DashboardAccount { Provider = "claude", Plan = "max", Windows = new List<QuotaWindow> { new() { Key = "seven_day_fable", Label = "Weekly Fable usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 0, ResetAt = "2026-10-08T12:00:00Z" }, new() { Key = "seven_day_opus", Label = "Weekly Opus usage", UsedPercent = 32 } } };
        report.Checks["max_fable_retains_actual_zero_percentage_and_reset"] = Formatting.VisibleWindows(claude).Any(window => window.Key == "seven_day_fable" && window.DisplayPercent == 0 && window.ResetAt == "2026-10-08T12:00:00Z");
        claude.Plan = "pro";
        report.Checks["pro_keeps_its_reported_fable_reading_and_opus_is_no_alias"] = Formatting.VisibleWindows(claude).Select(window => window.Key).SequenceEqual(new[] { "seven_day_fable", "seven_day_opus" })
            && !Formatting.IsFable(claude.Windows[1]) && Formatting.IsWeeklyScoped(claude.Windows[1])
            && Formatting.WindowLabel(claude, claude.Windows[1]) == "Opus";
        var proFable = new DashboardAccount { Provider = "claude", Plan = "pro", Status = "ok", Windows = new List<QuotaWindow> { new() { Key = "seven_day_fable", Label = "Weekly Fable usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 7 } } };
        var proFailedFable = new DashboardAccount { Provider = "claude", Plan = "pro", Status = "ok", Windows = new List<QuotaWindow> { new() { Key = "seven_day_fable", Label = "Weekly Fable usage", Kind = "rate_limit", WindowMinutes = 10080 } } };
        var proNoFable = new DashboardAccount { Provider = "claude", Plan = "pro", Status = "ok", Windows = new List<QuotaWindow> { new() { Key = "seven_day", Label = "Weekly usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 34 } } };
        var maxNoFable = new DashboardAccount { Provider = "claude", Plan = "max", Status = "ok", Windows = new List<QuotaWindow>() };
        var failedMaxNoFable = new DashboardAccount { Provider = "claude", Plan = "max", Status = "error", Windows = new List<QuotaWindow>() };
        bool ShowsFable(params DashboardAccount[] accounts) => MainWindow.Columns("claude", accounts).Any(column => column.Key == "fable");
        report.Checks["a_reported_fable_window_outranks_the_pro_placeholder"] =
            MainWindow.FableCellOf(proFable) is (MainWindow.FableCell.Window, { DisplayPercent: 7.0 })
            && MainWindow.FableCellOf(proFailedFable).Cell == MainWindow.FableCell.Unavailable
            && MainWindow.FableCellOf(proNoFable).Cell == MainWindow.FableCell.NotOnPlan
            && MainWindow.FableCellOf(maxNoFable).Cell == MainWindow.FableCell.NotReported
            && MainWindow.FableCellOf(failedMaxNoFable).Cell == MainWindow.FableCell.Unavailable
            && ShowsFable(proFable) && ShowsFable(proNoFable, proFable) && ShowsFable(proNoFable, maxNoFable) && !ShowsFable(proNoFable);
        var fiveHour = new QuotaWindow { Key = "five_hour", Label = "Five-hour usage", Kind = "rate_limit", WindowMinutes = 300, UsedPercent = 5 };
        var weekly = new QuotaWindow { Key = "seven_day", Label = "Weekly usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 18 };
        var surfaceWindow = new QuotaWindow { Key = "seven_day_fable_code", Label = "Weekly Fable (Code) usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 90 };
        var globalFable = new QuotaWindow { Key = "seven_day_fable", Label = "Weekly Fable usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 10 };
        bool SurfaceAndGlobalSeparated(DashboardAccount account)
        {
            var visible = Formatting.VisibleWindows(account);
            var fablePick = visible.FirstOrDefault(Formatting.IsFable);
            var surface = visible.FirstOrDefault(window => window.Key == "seven_day_fable_code");
            if (surface is null || fablePick is null) return false;
            return visible.Any(window => window.Key == "seven_day_fable" && window.DisplayPercent == 10)
                && surface.DisplayPercent == 90
                && fablePick.Key == "seven_day_fable" && fablePick.DisplayPercent == 10
                && !Formatting.IsFable(surface) && Formatting.IsWeeklyScoped(surface) && Formatting.IsWeeklyScoped(globalFable)
                && Formatting.WindowLabel(account, surface) == "Fable (Code)" && Formatting.WindowLabel(account, globalFable) == "Fable"
                && MainWindow.ClaudeWindow(account, "seven_day")?.DisplayPercent == 18 && MainWindow.ClaudeWindow(account, "five_hour")?.DisplayPercent == 5;
        }
        report.Checks["scoped_fable_surface_and_global_stay_separate_in_either_order"] =
            SurfaceAndGlobalSeparated(new DashboardAccount { Provider = "claude", Plan = "max", Windows = new List<QuotaWindow> { fiveHour, weekly, surfaceWindow, globalFable } })
            && SurfaceAndGlobalSeparated(new DashboardAccount { Provider = "claude", Plan = "max", Windows = new List<QuotaWindow> { fiveHour, weekly, globalFable, surfaceWindow } });
        var proSurfaceOnly = new DashboardAccount { Provider = "claude", Plan = "pro", Windows = new List<QuotaWindow> { weekly, new() { Key = "seven_day_fable_code", Label = "Weekly Fable (Code) usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 90 } } };
        var proSurface = proSurfaceOnly.Windows[1];
        report.Checks["scoped_fable_surface_only_on_pro_stays_visible_no_fable_invented"] =
            Formatting.VisibleWindows(proSurfaceOnly).Select(window => window.Key).SequenceEqual(new[] { "seven_day", "seven_day_fable_code" })
            && Formatting.VisibleWindows(proSurfaceOnly).FirstOrDefault(Formatting.IsFable) is null
            && !Formatting.IsFable(proSurface) && Formatting.IsWeeklyScoped(proSurface)
            && Formatting.WindowLabel(proSurfaceOnly, proSurface) == "Fable (Code)";
        var scopedOnly = new DashboardAccount { Provider = "claude", Plan = "pro", Windows = new List<QuotaWindow> { new() { Key = "seven_day_opus", Label = "Weekly Opus usage", Kind = "rate_limit", WindowMinutes = 10080, UsedPercent = 92 } } };
        report.Checks["claude_core_cells_never_borrow_scoped_weekly"] = MainWindow.ClaudeWindow(scopedOnly, "seven_day") is null && MainWindow.ClaudeWindow(scopedOnly, "five_hour") is null;
        var grant = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"label\":\"Session rate-limit reset grant 1\",\"kind\":\"balance\",\"unit\":\"resets\",\"used\":1,\"limit\":2,\"remaining\":1,\"clears\":[\"five_hour\",\"seven_day\"]}", Formatting.Json)!;
        var overageGrant = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"kind\":\"balance\",\"unit\":\"resets\",\"clears\":[\"seven_day_overage_included\"]}", Formatting.Json)!;
        var opusGrant = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"kind\":\"balance\",\"unit\":\"resets\",\"clears\":[\"seven_day_opus\"]}", Formatting.Json)!;
        var oauthGrant = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"kind\":\"balance\",\"unit\":\"resets\",\"clears\":[\"seven_day_oauth_apps\"]}", Formatting.Json)!;
        var unknownGrant = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"kind\":\"balance\",\"unit\":\"resets\",\"clears\":[\"future_reset\"]}", Formatting.Json)!;
        var fableGrant = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"kind\":\"balance\",\"unit\":\"resets\",\"clears\":[\"seven_day_fable\"]}", Formatting.Json)!;
        var noClears = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"reset_credit_session_grant_1\",\"kind\":\"balance\",\"unit\":\"resets\",\"remaining\":1}", Formatting.Json)!;
        report.Checks["reset_grant_clears_decode_and_refill_text"] = grant.Clears is not null && grant.Clears.Count == 2 && grant.Clears[0] == "five_hour" && grant.Clears[1] == "seven_day"
            && Formatting.ClearsText(grant) == "refills session + weekly"
            && Formatting.ClearsText(overageGrant) == "refills Fable included usage"
            && Formatting.ClearsText(opusGrant) == "refills Opus weekly"
            && Formatting.ClearsText(oauthGrant) == "refills Oauth Apps weekly"
            && Formatting.ClearsText(unknownGrant) == "refills future reset"
            && Formatting.ClearsText(fableGrant) == "" && noClears.Clears is null && Formatting.ClearsText(noClears) == "";
        var allowance = JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"session_reset_allowance\",\"label\":\"Weekly session reset\",\"kind\":\"balance\",\"unit\":\"resets\",\"remaining\":1,\"limit\":2,\"used\":1,\"resetAt\":\"2026-10-04T15:15:00Z\"}", Formatting.Json)!;
        var allowanceAccount = new DashboardAccount { Provider = "claude", Plan = "max", SampledAt = "2026-10-01T00:00:00Z", Windows = new List<QuotaWindow> { allowance } };
        var allowanceNoKind = new QuotaWindow { Key = "session_reset_allowance", Label = "Weekly session reset", ResetAt = "2026-10-04T15:15:00Z", Remaining = 1, Unit = "resets" };
        report.Checks["session_reset_allowance_is_an_amount_with_next_available"] = allowance.Kind == "balance" && allowance.Unit == "resets"
            && Formatting.VisibleWindows(allowanceAccount).Any(window => window.Key == "session_reset_allowance")
            && !Formatting.IsFable(allowance) && !Formatting.IsWeeklyScoped(allowance) && Formatting.ClearsText(allowance) == ""
            && Formatting.NextAvailable(allowance.ResetAt).StartsWith("Next available ", StringComparison.Ordinal)
            && Formatting.PendingReset(allowanceAccount, allowance) is null
            && Formatting.PendingReset(allowanceAccount, allowanceNoKind) is null && Formatting.NextAvailable(null) == "";
        var qwen = new DashboardAccount { Provider = "qwen", Windows = new List<QuotaWindow> { rawQuota, new() { Key = "subscription", Label = "Plan subscription" }, new() { Key = "plan_subscription", Label = "Plan subscription" } } };
        report.Checks["qwen_usage_retains_numeric_quota_without_subscription"] = Formatting.VisibleWindows(qwen).Length == 1 && Formatting.WindowLabel(qwen, rawQuota) == "Monthly";
        qwen.Windows.AddRange(new[] { new QuotaWindow { Key = "addon-pack-a", Remaining = 10, ExpiresAt = "2027-01-01T00:00:00Z" }, new QuotaWindow { Key = "addon-pack-b", Remaining = 0 }, new QuotaWindow { Key = "addon-pack-c", Remaining = 9, ExpiresAt = "2025-01-01T00:00:00Z" }, new QuotaWindow { Key = "addon-pack-d" }, new QuotaWindow { Key = "addon-listed-packs", Remaining = 4 } });
        var packs = Formatting.QwenPacks(qwen);
        report.Checks["qwen_individual_pack_inventory_includes_zero_and_unknown"] = packs.Length == 4 && packs.Select(pack => pack.Key).SequenceEqual(new[] { "addon-pack-a", "addon-pack-b", "addon-pack-c", "addon-pack-d" });
        report.Checks["qwen_pack_status_uses_actual_amount_and_expiry"] = packs.Select(pack => Formatting.PackStatus(pack, DateTimeOffset.Parse("2026-01-01T00:00:00Z"))).SequenceEqual(new[] { "Available", "Depleted", "Expired", "Status unavailable" });
        report.Checks["qwen_unknown_pack_expiry_not_inferred"] = Formatting.Expiration(packs[1].ExpiresAt) == "Expiration date unavailable" && packs[1].ExpiresAt is null;
        var zai = new DashboardAccount { Provider = "zai", Windows = new List<QuotaWindow> { new() { Key = "reset-packs-5h", Remaining = 0 }, new() { Key = "reset-packs-weekly" }, new() { Key = "reset-packs-positive", Remaining = 2 }, new() { Key = "pack-record", Remaining = 0, ExpiresAt = "2027-01-01T00:00:00Z" } } };
        report.Checks["zai_empty_pack_summaries_hidden_actual_packs_retained"] = Formatting.VisibleWindows(zai).Select(window => window.Key).SequenceEqual(new[] { "reset-packs-positive", "pack-record" });
        var rolled = new DashboardAccount { Provider = "zai", Windows = new List<QuotaWindow> { new() { Key = "reset-packs-5h", Unit = "packs", Remaining = 3, Used = 2, Limit = 5, ExpiresAt = "2027-01-01T00:00:00Z" }, new() { Key = "reset-packs-weekly", Unit = "packs", Remaining = 0, Used = 5, Limit = 5 }, new() { Key = "reset-packs-none", Unit = "packs", Remaining = 0, Used = 0, Limit = 0 } } };
        report.Checks["zai_reset_pack_rollup_counts_left_used_and_next_expiry"] = Formatting.VisibleWindows(rolled).Select(window => window.Key).SequenceEqual(new[] { "reset-packs-5h", "reset-packs-weekly" })
            && Formatting.IsResetPackRollup(rolled, rolled.Windows[0]) && MainWindow.RowAmount(rolled, rolled.Windows[0]) == "3 of 5 packs left"
            && MainWindow.CountWordsOf(rolled, rolled.Windows[0]) is { } first && first.Beside.SequenceEqual(new[] { "2 used" })
            && MainWindow.PackExpiry(rolled.Windows[0]).StartsWith("Next expires ", StringComparison.Ordinal)
            && MainWindow.CountWordsOf(rolled, rolled.Windows[1]) is { } second && second.Beside.SequenceEqual(new[] { "5 used" })
            && MainWindow.PackExpiry(rolled.Windows[1]) == "";
        var availableGrant = new QuotaWindow { Key = "reset_credit_available_grant_1", Label = "Available rate-limit reset grant 1", Kind = "balance", Unit = "resets", Remaining = 2, Used = 1, Limit = 3 };
        var availableGrantAccount = new DashboardAccount { Provider = "claude", Windows = new List<QuotaWindow> { availableGrant } };
        report.Checks["reset_grant_says_its_left_and_the_used_pair"] = MainWindow.RowAmount(availableGrantAccount, availableGrant) == "2 resets left"
            && MainWindow.AmountValue(availableGrantAccount, availableGrant) == "2 resets left"
            && MainWindow.MoneyDetail(availableGrantAccount, availableGrant).SequenceEqual(new[] { "1 of 3 resets used" });
        var balance = JsonSerializer.Deserialize<QuotaWindow>("{\"kind\":\"balance\",\"remaining\":42.75,\"expiresAt\":\"2027-01-01T00:00:00Z\",\"unlimited\":true,\"enabled\":false}", Formatting.Json)!;
        report.Checks["optional_usage_metadata_decoded"] = balance.Kind == "balance" && balance.Remaining == 42.75 && balance.ExpiresAt == "2027-01-01T00:00:00Z" && balance.Unlimited && balance.Enabled == false && balance.DisplayPercent is null;
        var cachedWindow = JsonSerializer.Deserialize<QuotaWindow>("{\"kind\":\"balance\",\"remaining\":42.75,\"status\":\"cached\",\"sampledAt\":\"2026-09-28T13:00:00Z\"}", Formatting.Json)!;
        report.Checks["retained_window_cache_decodes_original_sample_timestamp"] = cachedWindow.Status == "cached" && cachedWindow.SampledAt == "2026-09-28T13:00:00Z" && cachedWindow.Remaining == 42.75;
        report.Checks["cached_window_missing_sample_time_stays_unknown"] = Formatting.WindowSample(new QuotaWindow { Status = "cached" }.SampledAt) == "Sample time unavailable" && Formatting.WindowSample("invalid") == "Sample time unavailable";
        report.Checks["profile_path_and_uri_injection_rejected"] = !Formatting.IsSafeProfile("../gmail") && !Formatting.IsSafeProfile("gmail?x=1") && !Formatting.IsSafeClaudeProfile("gmail/../../") && !Formatting.IsSafeClaudeProfile("me?x=1") && !Formatting.IsSafeClaudeProfile("") && !Formatting.IsSafeClaudeProfile(null) && !Formatting.IsSafeClaudeProfile("-leading") && !Formatting.IsSafeClaudeProfile(new string('a', 65));
        report.Checks["claude_launch_ids_follow_the_data"] = new[] { "fixture-a", "fixture-b", "me", "claude-example-1", "work_2" }.All(Formatting.IsSafeClaudeProfile);
        CompactListCheck(report);
        NumberWordsCheck(report);
        CountUpCheck(report);
        CallSiteChecks(report);
        NewBehaviourChecks(report);
        report.Checks["connection_with_path_rejected"] = RejectConnection("http://127.0.0.1:3000/account");
        report.Checks["cleartext_remote_connection_rejected"] = RejectConnection("http://example.com");
        report.Checks["dpapi_round_trip"] = SecureStore.CheckRoundTrip(Encoding.UTF8.GetBytes("test-only-secret-value"));
        await PublicErrorChecks(report);
        report.Checks["authenticated_cookie_origin_contract"] = await MockServer();
        ResetPendingChecks(report);
        HiddenRenderChecks(report);
        await SignInChangeChecks(report);
        await ClaudeOpenChecks(report);
        await RefreshMutationChecks(report);
        await PairingChecks(report);
        await EnergyChecks(report);
        await OpenFrameChecks(report);
        await TrayDismissChecks(report);
        report.Passed = report.Checks.Values.All(value => value);
        return report;
    }

    public static async Task<CheckReport> Live()
    {
        var report = new CheckReport();
        try
        {
            var settings = SecureStore.Load();
            report.Checks["private_connection_decrypted"] = settings is not null;
            if (settings is null) return report;
            using var client = new DashboardClient(settings);
            var dashboard = await client.Dashboard(false);
            report.Checks["schema_v1"] = dashboard.SchemaVersion == 1;
            report.Checks["account_inventory_present"] = dashboard.Accounts.Count > 0;
            report.Checks["provider_ids_are_safe"] = dashboard.Accounts.All(a => Formatting.IsSafeId(a.Provider));
            report.Checks["safe_claude_action_ids"] = dashboard.Accounts.Where(a => a.Capabilities.ClaudeProfileId is not null).All(a => a.Provider == "claude" && Formatting.IsSafeClaudeProfile(a.Capabilities.ClaudeProfileId));
            report.Accounts = dashboard.Accounts.Count;
            report.Providers = dashboard.Accounts.GroupBy(a => a.Provider).ToDictionary(g => g.Key, g => g.Count());
            report.Passed = report.Checks.Values.All(value => value);
        }
        catch { report.Checks["live_dashboard_read"] = false; }
        return report;
    }

    private static bool RejectConnection(string url)
    {
        try { new ConnectionSettings { BaseURL = url, Username = "test", Password = "test" }.Validate(); return false; }
        catch (ArgumentException) { return true; }
    }

    private static async Task ReviewR2Checks(CheckReport report)
    {
        var proxy = JsonSerializer.Deserialize<AuthCheck>("{\"secureTransport\":true,\"accessMode\":\"login\"}", Formatting.Json)!;
        report.Checks["r2_https_proxy_supports_pairing_without_trust_field"] = proxy.SupportsPairing && proxy.CanPair;
        report.Checks["r2_pairing_capability_is_presence_of_any_supported_field"] = new AuthCheck { SecureTransport = false }.SupportsPairing
            && new AuthCheck { Connection = new AuthConnection() }.SupportsPairing && !new AuthCheck().SupportsPairing;
        report.Checks["r2_dashboard_without_retired_codex_policy_is_supported"] = DashboardClient.SupportedDashboard(
            JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[]}", Formatting.Json)!);
        var now = DateTimeOffset.Parse("2026-10-15T12:00:00Z");
        report.Checks["r2_qwen_expired_credit_is_not_usable_unknown_expiry_is_retained"] =
            !Formatting.HasUsableCredit(new QuotaWindow { Remaining = 4, ExpiresAt = now.AddSeconds(-1).ToString("O") }, now)
            && Formatting.HasUsableCredit(new QuotaWindow { Remaining = 4 }, now);
        var host = JsonSerializer.Deserialize<DashboardAccount>("{\"platform\":\"ubuntu\",\"host\":\"nas1\"}", Formatting.Json)!;
        report.Checks["r2_host_provenance_preserves_activation_platform"] = host.Provenance == "nas1" && host.Platform == "ubuntu";
        var labelled = JsonSerializer.Deserialize<DashboardAccount>("{\"platform\":\"ubuntu\",\"host\":\"alexis\",\"hostLabel\":\"Alexis PC\"}", Formatting.Json)!;
        var unlabelledHost = JsonSerializer.Deserialize<DashboardAccount>("{\"platform\":\"ubuntu\",\"hostLabel\":\"Alexis PC\"}", Formatting.Json)!;
        report.Checks["fallback_computer_is_named_by_its_registry_label"] = labelled.ProvenanceLabel == "Alexis PC" && labelled.Provenance == "alexis"
            && host.ProvenanceLabel == "Nas1" && unlabelledHost.ProvenanceLabel == "Ubuntu";
        var codex = new DashboardAccount { Provider = "codex" };
        report.Checks["r2_codex_details_use_core_cadence_titles_only"] = Formatting.WindowLabel(codex, new QuotaWindow { Key = "seven_day", Label = "week" }) == "Weekly"
            && Formatting.WindowLabel(codex, new QuotaWindow { Key = "five_hour", Label = "5h" }) == "5-hour"
            && Formatting.WindowLabel(codex, new QuotaWindow { Key = "extra", Label = "Other" }) == "Other";
        report.Checks["r2_partial_claude_copy_is_reported"] = ClaudeOpenFlow.TextFor(new ClaudeOpenOperation { State = "opened", ConfirmedCount = 3, TotalCount = 18 }) == "Opened · copied 3 of 18"
            && ClaudeOpenFlow.TextFor(new ClaudeOpenOperation { State = "opened", ConfirmedCount = 18, TotalCount = 18 }) == "Opened";

        var lookups = 0;
        Task<bool?> Resolve(string _, TimeSpan __) { lookups++; return Task.FromResult<bool?>(false); }
        foreach (var address in new[] { "https://dashboard.local", "http://127.0.0.1", "http://[::1]" })
            await LocalNetwork.RequireLocalHTTP(new Uri(address), Resolve);
        report.Checks["r2_https_and_literal_hosts_do_not_resolve_again"] = lookups == 0;
        var refused = 0;
        foreach (var name in new[] { "dashboard.local", "dashboard", "dashboard.lan", "dashboard.internal" })
        {
            try { await LocalNetwork.RequireLocalHTTP(new Uri("http://" + name), Resolve); }
            catch (InvalidOperationException error) when (error.Message.Contains("isn't on your local network", StringComparison.Ordinal)) { refused++; }
        }
        report.Checks["r2_saved_http_hostnames_are_checked_each_request"] = refused == 4 && lookups == 4;
        var unresolved = false;
        try { await LocalNetwork.RequireLocalHTTP(new Uri("http://dashboard.local"), (_, _) => Task.FromResult<bool?>(null)); }
        catch (InvalidOperationException) { unresolved = true; }
        await LocalNetwork.RequireLocalHTTP(new Uri("http://dashboard.local"), (_, _) => Task.FromResult<bool?>(true));
        report.Checks["r2_unresolved_http_names_are_refused_local_names_pass"] = unresolved;

        report.Checks["r2_setup_skips_code_only_for_explicit_false"] = MainWindow.SetupProblem("fixture", "summit-ledger-4242", "summit-ledger-4242", "", false) is null
            && MainWindow.SetupProblem("fixture", "summit-ledger-4242", "summit-ledger-4242", "")?.Field == "code";
        var signIn = new SignInView();
        signIn.Model.SetupCodeRequired = false; signIn.Apply(SignInState.SetupCode, instant: true);
        report.Checks["r2_optional_setup_hides_only_code"] = signIn.Code.Visibility == System.Windows.Visibility.Collapsed
            && signIn.Confirm.Visibility == System.Windows.Visibility.Visible;
        signIn.Model.SetupCodeRequired = true; signIn.Apply(SignInState.SetupCode, instant: true);
        report.Checks["r2_required_setup_keeps_code_visible"] = signIn.Code.Visibility == System.Windows.Visibility.Visible;

        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
        try
        {
            window.UseFixtureConnection();
            var fixture = FixtureRender.LoadFixture(out _);
            foreach (var status in new[] { "ok", "cached", "error", "unavailable" })
            {
                fixture.Accounts = new List<DashboardAccount> { new() { Id = "r2", Provider = "antigravity", Label = "Fixture", Status = status } };
                window.ApplyDashboardSample(fixture);
                var planLine = Walk(window.ContentPanel).OfType<System.Windows.Controls.TextBlock>().Any(block => block.Text == "No Antigravity quota on this plan");
                var cells = Walk(window.ContentPanel).OfType<Meter>().Where(meter => meter.Kind == MeterKind.Compact && meter.Key.StartsWith("r2|", StringComparison.Ordinal)).ToArray();
                var expectedCells = status is "ok" or "cached" ? 0 : 4;
                report.Checks[$"r2_old_plan_key_{status}_read"] = !window.IsStale && !planLine && cells.Length == expectedCells
                    && cells.All(meter => meter is { Target: null, DrawnUnavailable: true, ValueShown: "Unavailable" });
            }
            foreach (var setup in new[] { true, false })
            {
                fixture.Accounts = new List<DashboardAccount> { new() { Id = "r2", Provider = "antigravity", Label = "Fixture", Status = setup ? "needs_sign_in" : "ok" } };
                window.ApplyDashboardSample(fixture);
                report.Checks[setup ? "r2_lone_setup_row_renders" : "r2_lone_empty_antigravity_row_renders"] = !window.IsStale
                    && FixtureRender.FindUid(window.ContentPanel, "row:r2") is not null;
            }
            var shown = fixture.Accounts[0]; shown.Status = "error"; shown.Host = "nas1";
            shown.Windows.Add(new QuotaWindow { Key = "gemini-5h", PoolId = "other", UsedPercent = 20 });
            shown.Windows.Add(new QuotaWindow { Key = "3p-5h", PoolId = "watched", UsedPercent = 30 });
            fixture.Accounts.Add(new DashboardAccount { Id = "hidden", Provider = "antigravity", TrayHidden = true, Status = "unavailable" });
            window.ApplyDashboardSample(fixture);
            report.Checks["r2_no_switch_controls_render"] = !Walk(window.ContentPanel).OfType<System.Windows.Controls.Button>().Any(button => button.Uid == "mutation:activate")
                && !Walk(window.ContentPanel).OfType<ToggleSwitch>().Any();
            var rowText = Walk(window.ContentPanel).OfType<System.Windows.Controls.TextBlock>().Select(block => new System.Windows.Documents.TextRange(block.ContentStart, block.ContentEnd).Text).ToArray();
            report.Checks["r2_error_row_meta_and_host_are_visible"] = rowText.Any(text => text.Contains("nas1", StringComparison.OrdinalIgnoreCase) && text.Contains("Refresh failed", StringComparison.OrdinalIgnoreCase));
            fixture.Accounts.RemoveAt(1);
            fixture.Accounts[0].Windows = null!;
            window.ApplyDashboardSample(fixture);
            report.Checks["r2_render_failure_is_inline_without_recursive_render"] = window.IsStale
                && Walk(window.ContentPanel).OfType<System.Windows.Controls.TextBlock>().Any(block => block.Text.Contains("Usage could not be displayed", StringComparison.Ordinal));
            fixture.Accounts[0].Windows = new List<QuotaWindow>();
            window.ApplyDashboardSample(fixture);
            window.SimulateHideForCheck(); window.ResetRenderPassesForCheck();
            window.SetOpenProgress("r2", new ClaudeOpenProgress("windows", "Copying history", false, false));
            report.Checks["r2_hidden_open_progress_defers_render"] = window.RenderDirtyForCheck && window.RenderPassesForCheck == 0;
        }
        finally { window.AllowClose = true; window.Close(); }

        var oldMotion = Motion.Enabled;
        Motion.UseSystemPreference(); Motion.UpdateSystemPreference(false);
        var reduced = !Motion.Enabled;
        Motion.UpdateSystemPreference(true);
        report.Checks["r2_motion_tracks_system_changes_and_keeps_fixture_override"] = reduced && Motion.Enabled;
        Motion.Enabled = false; Motion.UpdateSystemPreference(true);
        report.Checks["r2_motion_fixture_override_survives_system_change"] = !Motion.Enabled;
        Motion.UpdateSystemPreference(System.Windows.SystemParameters.ClientAreaAnimation); Motion.Enabled = oldMotion;

        System.Diagnostics.ProcessStartInfo Child(string command)
        {
            var info = new System.Diagnostics.ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "WindowsPowerShell", "v1.0", "powershell.exe"))
            { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
            foreach (var argument in new[] { "-NoProfile", "-NonInteractive", "-Command", command }) info.ArgumentList.Add(argument);
            return info;
        }
        var bothPipes = await StartupTask.ReadProcess(Child("[Console]::Out.Write('x' * 131072); [Console]::Error.Write('y' * 131072)"), TimeSpan.FromSeconds(10));
        report.Checks["r2_startup_drains_both_pipes_concurrently"] = bothPipes?.Length == 131072;
        var began = System.Diagnostics.Stopwatch.StartNew();
        var timeout = await StartupTask.ReadProcess(Child("Start-Sleep -Seconds 30"), TimeSpan.FromMilliseconds(200));
        report.Checks["r2_startup_deadline_covers_reads_and_exit"] = timeout is null && began.Elapsed < TimeSpan.FromSeconds(5);
    }

    private static void StartupArgumentChecks(CheckReport report)
    {
        bool Accepts(params string[] args) => StartupArguments.Validate(args) is null;
        string? Refuses(params string[] args) => StartupArguments.Validate(args);
        report.Checks["tray_arguments_accept_every_installed_option"] =
            Accepts() && Accepts("--background") && Accepts("--configure-stdin")
            && Accepts("--check", "checks.json") && Accepts("--check-live", "live.json")
            && Accepts("--render-fixture", "render") && Accepts("--render-fixture", "render", "light")
            && Accepts("--render-fixture", "render", "dark")
            && Accepts("--render-proof", "panel.png") && Accepts("--e2e", "pair", "shots");
        report.Checks["tray_arguments_refuse_unknown_or_extra_options"] =
            Refuses("--check-tray-cards")?.Contains("--check-tray-cards", StringComparison.Ordinal) == true
            && Refuses("--background", "--evil")?.Contains("--evil", StringComparison.Ordinal) == true
            && Refuses("--check", "checks.json", "--evil")?.Contains("--evil", StringComparison.Ordinal) == true
            && Refuses("--configure-stdin", "extra")?.Contains("extra", StringComparison.Ordinal) == true
            && Refuses("--render-fixture", "render", "--evil")?.Contains("--evil", StringComparison.Ordinal) == true
            && Refuses("--e2e", "pair")?.Contains("--e2e", StringComparison.Ordinal) == true
            && Refuses("--render-proof")?.Contains("--render-proof", StringComparison.Ordinal) == true
            && Refuses("--check")?.Contains("--check", StringComparison.Ordinal) == true;
    }

    private static async Task StartupArgumentRefusalChecks(CheckReport report)
    {
        var entry = System.Reflection.Assembly.GetEntryAssembly()?.Location ?? "";
        var host = Environment.ProcessPath ?? "";
        var info = new System.Diagnostics.ProcessStartInfo
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
        };
        if (Path.GetFileNameWithoutExtension(host).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
        {
            info.FileName = host;
            info.ArgumentList.Add(entry);
        }
        else info.FileName = host;
        info.ArgumentList.Add("--check-tray-cards");
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        System.Diagnostics.Process? process = null;
        var exited = false;
        var code = 0;
        var error = "";
        try
        {
            process = System.Diagnostics.Process.Start(info);
            if (process is null) throw new InvalidOperationException();
            var stdout = process.StandardOutput.ReadToEndAsync(deadline.Token);
            var stderr = process.StandardError.ReadToEndAsync(deadline.Token);
            await Task.WhenAll(stdout, stderr, process.WaitForExitAsync(deadline.Token)).WaitAsync(deadline.Token);
            exited = true;
            code = process.ExitCode;
            error = await stderr;
        }
        catch (OperationCanceledException)
        {
            try { process?.Kill(entireProcessTree: true); } catch { }
        }
        catch { }
        finally { process?.Dispose(); }
        report.Checks["tray_unknown_flag_prints_its_name_and_exits_nonzero"] =
            exited && code != 0 && error.Contains("--check-tray-cards", StringComparison.Ordinal);
    }

    private static async Task<bool> MockServer()
    {
        var socket = new TcpListener(IPAddress.Loopback, 0); socket.Start();
        var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
        var origin = $"http://127.0.0.1:{port}";
        using var listener = new HttpListener(); listener.Prefixes.Add(origin + "/"); listener.Start();
        var valid = true;
        var loop = Task.Run(async () =>
        {
            for (int i = 0; i < 4; i++)
            {
                var context = await listener.GetContextAsync();
                var request = context.Request;
                valid &= request.Headers["Origin"] == origin;
                var path = request.Url!.AbsolutePath;
                object payload;
                if (path == "/api/auth/login")
                {
                    using var reader = new StreamReader(request.InputStream);
                    using var json = JsonDocument.Parse(await reader.ReadToEndAsync());
                    valid &= request.HttpMethod == "POST" && json.RootElement.GetProperty("username").GetString() == "fixture" && json.RootElement.GetProperty("password").GetString() == "fixture-only";
                    context.Response.SetCookie(new Cookie("fixture-session", "yes", "/") { HttpOnly = true });
                    payload = new { success = true };
                }
                else if (request.Cookies["fixture-session"]?.Value != "yes")
                {
                    context.Response.StatusCode = 401; payload = new { error = "Authentication required" };
                }
                else if (path == "/api/accounts/dashboard")
                {
                    valid &= request.QueryString["platform"] == "windows" && request.QueryString["refresh"] == "true";
                    payload = new AccountDashboard { SchemaVersion = 1, UpdatedAt = DateTimeOffset.UtcNow.ToString("O") };
                }
                else
                {
                    valid &= request.HttpMethod == "POST" && path == "/api/claude/desktop-profiles/fixture-a/open";
                    payload = new { success = true };
                }
                var bytes = JsonSerializer.SerializeToUtf8Bytes(payload, Formatting.Json);
                context.Response.ContentType = "application/json"; context.Response.ContentLength64 = bytes.Length;
                await context.Response.OutputStream.WriteAsync(bytes); context.Response.Close();
            }
        });
        using var client = new DashboardClient(new ConnectionSettings { BaseURL = origin, Username = "fixture", Password = "fixture-only" });
        try
        {
            var summary = await client.Dashboard(true); valid &= summary.SchemaVersion == 1;
            await client.OpenClaude("fixture-a", "mac");
            await loop.WaitAsync(TimeSpan.FromSeconds(10));
        }
        catch { valid = false; }
        finally { listener.Stop(); }
        return valid;
    }

    private static void NewBehaviourChecks(CheckReport report)
    {
        report.Checks["max_plan_detection_for_fable"] = new[] { "max", "Max", "max_5x", "Max 20x", "claude_max" }.All(Formatting.IsMaxPlan) && !new[] { "pro", "maximum", "", null }.Any(Formatting.IsMaxPlan);
        var classUltra = new DashboardAccount { Provider = "claude", Plan = "Ultra", PlanClass = "max" };
        var classProNamedMax = new DashboardAccount { Provider = "claude", Plan = "Max 20x", PlanClass = "pro" };
        var namedMaxNoClass = new DashboardAccount { Provider = "claude", Plan = "claude-max-20x" };
        var classOnlyOnClaude = new DashboardAccount { Provider = "codex", Plan = "Pro", PlanClass = "max" };
        var nameOnlyOnClaude = new DashboardAccount { Provider = "codex", Plan = "Max 20x" };
        report.Checks["plan_class_gate_agrees_with_the_other_layers"] = classUltra.IsMaxPlanAccount && !classProNamedMax.IsMaxPlanAccount
            && namedMaxNoClass.IsMaxPlanAccount && !classOnlyOnClaude.IsMaxPlanAccount && !nameOnlyOnClaude.IsMaxPlanAccount;
        var namedProNoClass = new DashboardAccount { Provider = "claude", Plan = "Claude Pro" };
        var unknownClaudePlan = new DashboardAccount { Provider = "claude", Plan = "Future plan" };
        report.Checks["pro_entitlement_labels_fable_only_for_known_claude_plans"] =
            classProNamedMax.IsProPlanAccount && namedProNoClass.IsProPlanAccount && !classUltra.IsProPlanAccount
            && !unknownClaudePlan.IsProPlanAccount && !classOnlyOnClaude.IsProPlanAccount;
        var mixed = new[] { "zai", "newcode", "codex", "claude", "antigravity", "zai" }.Select(provider => new DashboardAccount { Provider = provider }).ToArray();
        var goAccounts = new[]
        {
            new DashboardAccount { Id = "opencode-go:acct:a", Provider = "opencode-go", Label = "Account 2", Status = "ok", SampledAt = Formatting.Now().AddMinutes(-1).ToString("O") },
            new DashboardAccount { Id = "opencode-go:acct:b", Provider = "opencode-go", Label = "Account 3", Email = "go-b@example.com", Status = "cached", SampledAt = Formatting.Now().AddMinutes(-3).ToString("O") },
            new DashboardAccount { Id = "opencode-go:acct:c", Provider = "opencode-go", Label = "Account 4", Status = "unavailable" },
        };
        var kimiAccounts = new[] { new DashboardAccount { Id = "kimi:a", Provider = "kimi-code" }, new DashboardAccount { Id = "kimi:b", Provider = "kimi-code" } };
        var goRows = Formatting.TrayRows("opencode-go", goAccounts);
        report.Checks["opencode_go_accounts_are_separate_rows"] = goRows.Length == 3 && goRows.All(row => row.Length == 1)
            && goRows.Select(row => row[0].Id).SequenceEqual(goAccounts.Select(account => account.Id))
            && Formatting.TrayRows("opencode-go", goAccounts[..1]).Length == 1
            && Formatting.TrayRows("kimi-code", kimiAccounts) is { Length: 1 } kimiRows && kimiRows[0].Length == 2;
        report.Checks["opencode_go_row_names_its_account_and_status"] = Formatting.AccountRowMeta(goAccounts[0]) == ("Account 2", "Live 1m ago")
            && Formatting.AccountRowMeta(goAccounts[1]) == ("go-b", "Cached 3m ago")
            && Formatting.AccountRowMeta(goAccounts[2]) == ("Account 4", "Unavailable");
        report.Checks["opencode_go_key_row_never_repeats_the_title"] =
            Formatting.AccountRowMeta(new DashboardAccount { Provider = "opencode-go", Label = "OpenCode Go beadcafe", Status = "unavailable" }).Who == "beadcafe"
            && Formatting.AccountRowMeta(new DashboardAccount { Provider = "opencode-go", Label = "Key beadcafe", Status = "unavailable" }).Who == "beadcafe"
            && Formatting.AccountRowMeta(new DashboardAccount { Provider = "opencode-go", Label = "Key ring", Status = "unavailable" }).Who == "Key ring";
        var fitted = Formatting.FitMiddle("opencode-go-account-number-1", Formatting.TextWidth("opencode-go-1", 11.5));
        report.Checks["opencode_go_row_name_is_cut_in_the_middle"] = fitted.Contains('…') && fitted.EndsWith("1", StringComparison.Ordinal)
            && fitted.StartsWith("op", StringComparison.Ordinal) && Formatting.TextWidth(fitted, 11.5) <= Formatting.TextWidth("opencode-go-1", 11.5)
            && Formatting.FitMiddle("Account 2", 170) == "Account 2";
        var mistralAccounts = new[]
        {
            new DashboardAccount { Id = "mistral:acct:first", Provider = "mistral", ProviderLabel = "Mistral Vibe", Label = "first@example.com", Email = "first@example.com", Plan = "Individual", Status = "ok", SampledAt = Formatting.Now().AddMinutes(-1).ToString("O") },
            new DashboardAccount { Id = "mistral:acct:second", Provider = "mistral", ProviderLabel = "Mistral Vibe", Label = "second@example.com", Plan = "Individual", Status = "cached", SampledAt = Formatting.Now().AddMinutes(-3).ToString("O") },
        };
        var mistralRows = Formatting.TrayRows("mistral", mistralAccounts);
        report.Checks["mistral_accounts_are_separate_rows"] = mistralRows.Length == 2 && mistralRows.All(row => row.Length == 1)
            && mistralRows.Select(row => row[0].Id).SequenceEqual(mistralAccounts.Select(account => account.Id))
            && Formatting.TrayRows("mistral", mistralAccounts[..1]).Length == 1
            && Formatting.PerAccountProviders.Contains("mistral")
            && Formatting.ProviderOrder(mistralAccounts).SequenceEqual(new[] { "mistral" });
        report.Checks["mistral_row_names_its_account_and_status"] = Formatting.AccountRowMeta(mistralAccounts[0]) == ("first", "Live 1m ago")
            && Formatting.AccountRowMeta(mistralAccounts[1]) == ("second", "Cached 3m ago");
        var nexusAccounts = new[]
        {
            new DashboardAccount { Id = "nexus:acct:home", Provider = "nexus", ProviderLabel = "Nexus", Label = "Home", Email = "home@example.com", Plan = "pro", Status = "ok", SampledAt = Formatting.Now().AddMinutes(-1).ToString("O") },
            new DashboardAccount { Id = "nexus:acct:work", Provider = "nexus", ProviderLabel = "Nexus", Label = "Work", Email = "work@example.com", Plan = "pro", Status = "ok", SampledAt = Formatting.Now().AddMinutes(-2).ToString("O") },
            new DashboardAccount { Id = "nexus:acct:backup", Provider = "nexus", ProviderLabel = "Nexus", Label = "Backup", Email = null, Plan = null, Status = "unavailable" },
        };
        var nexusRows = Formatting.TrayRows("nexus", nexusAccounts);
        report.Checks["nexus_accounts_are_separate_rows"] = nexusRows.Length == 3 && nexusRows.All(row => row.Length == 1)
            && nexusRows.Select(row => row[0].Id).SequenceEqual(nexusAccounts.Select(account => account.Id))
            && Formatting.PerAccountProviders.Contains("nexus")
            && Formatting.ProviderOrder(nexusAccounts).SequenceEqual(new[] { "nexus" });
        report.Checks["nexus_row_names_its_account_and_status"] = Formatting.AccountRowMeta(nexusAccounts[0]) == ("home", "Live 1m ago")
            && Formatting.AccountRowMeta(nexusAccounts[2]) == ("Backup", "Unavailable");
        report.Checks["provider_order_keeps_any_provider"] = Formatting.ProviderOrder(mixed).SequenceEqual(new[] { "claude", "codex", "antigravity", "zai", "newcode" });
        var trayHidden = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[],\"providers\":[{\"id\":\"kimi-code\",\"visible\":true,\"trayVisible\":false},{\"id\":\"qwen\",\"visible\":false,\"trayVisible\":true},{\"id\":\"zai\",\"visible\":false},{\"id\":\"../x\",\"trayVisible\":false}]}", Formatting.Json)!;
        var trayHiddenNested = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[],\"settings\":{\"refreshIntervalSeconds\":60,\"hiddenProviders\":[\"muse\"],\"trayHiddenProviders\":[\"qwen\"]}}", Formatting.Json)!;
        var dashboardOnly = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[],\"settings\":{\"refreshIntervalSeconds\":60,\"hiddenProviders\":[\"muse\"]},\"providers\":[{\"id\":\"muse\",\"visible\":false}]}", Formatting.Json)!;
        var hiddenNone = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[]}", Formatting.Json)!;
        report.Checks["tray_visibility_follows_show_in_tray_only"] = trayHidden.Hidden.SetEquals(new[] { "kimi-code" }) && trayHiddenNested.Hidden.SetEquals(new[] { "qwen" })
            && dashboardOnly.Hidden.Count == 0 && dashboardOnly.HiddenOnDashboard.SetEquals(new[] { "muse" }) && !dashboardOnly.ReportsTrayVisibility
            && hiddenNone.Hidden.Count == 0 && !hiddenNone.ReportsTrayVisibility && trayHidden.ReportsTrayVisibility && trayHiddenNested.ReportsTrayVisibility;
        var accountsHidden = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[{\"id\":\"codex:both\",\"provider\":\"codex\",\"hidden\":false,\"trayHidden\":false},{\"id\":\"codex:dash\",\"provider\":\"codex\",\"hidden\":true,\"trayHidden\":false},{\"id\":\"codex:tray\",\"provider\":\"codex\",\"hidden\":false,\"trayHidden\":true},{\"id\":\"codex:none\",\"provider\":\"codex\",\"hidden\":true,\"trayHidden\":true},{\"id\":\"codex:old\",\"provider\":\"codex\",\"hidden\":true}]}", Formatting.Json)!;
        report.Checks["hidden_accounts_from_the_server_are_left_out"] = accountsHidden.ShownAccounts.Select(account => account.Id).SequenceEqual(new[] { "codex:both", "codex:dash", "codex:old" });
        report.Checks["account_tray_switch_four_combinations_independent_of_the_dashboard"] = accountsHidden.ShownAccounts.Select(account => account.Id).SequenceEqual(new[] { "codex:both", "codex:dash", "codex:old" })
            && accountsHidden.TrayHiddenAccountCount == 2 && accountsHidden.ReportsTrayVisibility;
        var providerTray = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"providers\":[{\"id\":\"codex\",\"visible\":true,\"trayVisible\":false},{\"id\":\"zai\",\"visible\":false,\"trayVisible\":true}],\"accounts\":[{\"id\":\"codex:a\",\"provider\":\"codex\",\"trayHidden\":false},{\"id\":\"zai:usage\",\"provider\":\"zai\",\"hidden\":true,\"trayHidden\":false}]}", Formatting.Json)!;
        var shownProviders = providerTray.ShownAccounts.GroupBy(account => account.Provider).Where(group => !providerTray.Hidden.Contains(group.Key)).Select(group => group.Key).ToArray();
        report.Checks["provider_tray_switch_wins_and_dashboard_switch_is_ignored"] = shownProviders.SequenceEqual(new[] { "zai" });
        var oneOfTwo = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[{\"id\":\"kimi-code:a\",\"provider\":\"kimi-code\"},{\"id\":\"kimi-code:b\",\"provider\":\"kimi-code\",\"trayHidden\":true},{\"id\":\"antigravity:a\",\"provider\":\"antigravity\",\"status\":\"ok\"},{\"id\":\"antigravity:b\",\"provider\":\"antigravity\",\"status\":\"ok\",\"trayHidden\":true}]}", Formatting.Json)!;
        report.Checks["provider_details_list_only_tray_shown_accounts"] = MainWindow.DetailAccounts(oneOfTwo, "kimi-code").Select(account => account.Id).SequenceEqual(new[] { "kimi-code:a" });
        report.Checks["antigravity_tray_hidden_account_is_not_listed"] = oneOfTwo.ShownAccounts.Where(account => account.Provider == "antigravity").Select(account => account.Id).SequenceEqual(new[] { "antigravity:a" });
        var signIn = JsonSerializer.Deserialize<AccountDashboard>("{\"schemaVersion\":1,\"accounts\":[{\"id\":\"claude:fake-a\",\"provider\":\"claude\",\"email\":\"fake-a@example.com\",\"signInNeeded\":[\"windows\"],\"capabilities\":{\"claudeProfileId\":\"fake-a\",\"claudePlatforms\":[\"mac\",\"windows\"]}},{\"id\":\"claude:fake-b\",\"provider\":\"claude\",\"signInNeeded\":[\"windows\",\"mac\",7,\"ubuntu\"],\"capabilities\":{\"claudeProfileId\":\"fake-b\",\"claudePlatforms\":[\"mac\",\"windows\"]}},{\"id\":\"claude:fake-c\",\"provider\":\"claude\",\"signInNeeded\":\"windows\",\"capabilities\":{\"claudeProfileId\":\"fake-c\",\"claudePlatforms\":[\"mac\",\"windows\"]}},{\"id\":\"claude:fake-d\",\"provider\":\"claude\",\"signInNeeded\":[\"windows\"],\"capabilities\":{\"claudeProfileId\":\"fake-d\",\"claudePlatforms\":[\"mac\"]}},{\"id\":\"claude:fake-e\",\"provider\":\"claude\",\"capabilities\":{\"claudeProfileId\":\"fake-e\",\"claudePlatforms\":[\"mac\",\"windows\"]}}]}", Formatting.Json)!;
        report.Checks["claude_sign_in_needed_is_named_per_computer_before_open"] = signIn.Accounts[0].SignInNeededText == "Sign-in needed on Windows"
            && signIn.Accounts[1].SignInNeededText == "Sign-in needed on Mac and Windows"
            && signIn.Accounts[2].SignInNeededText is null && signIn.Accounts[3].SignInNeededText is null && signIn.Accounts[4].SignInNeededText is null
            && MainWindow.OpenTip(signIn.Accounts[0], "windows").StartsWith("Claude Desktop needs a sign-in on Windows. Open shows the Claude Desktop sign-in window", StringComparison.Ordinal)
            && MainWindow.OpenTip(signIn.Accounts[0], "windows").EndsWith("Claude Code sign-ins are checked separately.", StringComparison.Ordinal)
            && MainWindow.OpenTip(signIn.Accounts[0], "mac") == "Open fake-a@example.com in Claude on Mac";
        var dashboard = new AccountDashboard { Accounts = { new DashboardAccount { Provider = "codex", Email = "codex-2@example.com", Windows = { new QuotaWindow { Key = "seven_day", Label = "Weekly", UsedPercent = 9.25, WindowMinutes = 10080 } } } } };
        var tooltip = Formatting.TrayTooltip(dashboard);
        report.Checks["tray_tooltip_shows_usage_percent"] = tooltip == "AI Account Center · Codex: codex-2, 90.75% weekly left" && Formatting.TrayTooltip(dashboard, stale: true).EndsWith("· last sample", StringComparison.Ordinal)
            && Formatting.TrayTooltip(null, configured: false) == "AI Account Center · Not paired" && Formatting.TrayTooltip(new AccountDashboard()) == "AI Account Center"
            && Formatting.TrayTooltip(new AccountDashboard { Accounts = { new DashboardAccount { Provider = "codex", Email = new string('x', 200) + "@example.com", Windows = { new QuotaWindow { Key = "seven_day", UsedPercent = 1 } } } } }).Length <= 127;
        report.Checks["value_easing_never_overshoots"] = Motion.NeverOvershoots(Motion.Out) && Motion.NeverOvershoots(Motion.InOut) && !Motion.NeverOvershoots(Motion.Spring);
        report.Checks["severity_ramp_matches_dashboard"] = Theme.Severity(79.99) == "calm" && Theme.Severity(80) == "warn" && Theme.Severity(95) == "crit" && Theme.Severity(100) == "crit" && Theme.Severity(100.01) == "over" && Theme.Severity(null) == "na" && Theme.Severity(double.NaN) == "na";
        report.Checks["percent_is_one_run_two_decimals_max"] = Formatting.Percent(0.0886) == "0.09%" && Formatting.Percent(9) == "9%" && Formatting.Percent(25.06101624978289) == "25.06%" && Formatting.Percent(91) == "91%" && Formatting.Percent(12.345) == "12.35%";
        var saved = Formatting.Now;
        try
        {
            var now = DateTimeOffset.Parse("2026-10-01T15:00:00Z");
            Formatting.Now = () => now;
            report.Checks["reset_short_forms"] = Formatting.ResetShort("2026-10-08T05:00:00Z") == "6d 14h" && Formatting.ResetShort("2026-10-01T20:15:00Z") == Formatting.Clock(DateTimeOffset.Parse("2026-10-01T20:15:00Z")) && Formatting.ResetShort("2026-10-01T14:00:00Z") == "due" && Formatting.ResetShort(null) == ""
                && Formatting.Relative("2026-10-01T14:59:21Z") == "39s ago" && Formatting.Relative("2026-10-01T14:59:58Z") == "just now"
                && Formatting.ResetFallbacks("2026-10-01T20:15:00Z").SequenceEqual(new[] { "5h 15m", "5h" }) && Formatting.ResetFallbacks("2026-10-01T15:45:00Z").SequenceEqual(new[] { "45m" })
                && Formatting.ResetFallbacks("2026-10-08T05:00:00Z").SequenceEqual(new[] { "6d" }) && Formatting.ResetFallbacks("2026-10-01T14:00:00Z").Length == 0;
        }
        finally { Formatting.Now = saved; }
        var temporary = Path.Combine(Path.GetTempPath(), "aac-preferences-check-" + Guid.NewGuid().ToString("N") + ".json");
        try
        {
            new Preferences { Theme = "dark", Hotkey = false }.Save(temporary);
            var loaded = Preferences.Load(temporary);
            File.WriteAllText(temporary, "{\"theme\":\"neon\"}");
            report.Checks["preferences_round_trip_and_reject_unknown_theme"] = loaded.Mode == ThemeMode.Dark && !loaded.Hotkey && Preferences.Load(temporary).Mode == ThemeMode.Auto && Preferences.Load(temporary + ".missing").Hotkey;
        }
        finally { File.Delete(temporary); }
        bool icons = true;
        foreach (var data in Icons.Lucide.Values.Concat(Icons.Platform.Values.Select(item => item.Path)).Append(Icons.ApexInk).Append(Icons.ApexMeter))
        {
            try { icons &= !Icons.Geometry(data).Bounds.IsEmpty; } catch { icons = false; }
        }
        report.Checks["vector_icons_parse"] = icons;
        report.Checks["tabular_instrument_sans_embedded"] = FixtureRender.FontResolves();
        try
        {
            using var light = TrayIcon.LoadIcon(true, 16); using var dark = TrayIcon.LoadIcon(false, 32);
            report.Checks["apex_tray_icons_load_light_and_dark"] = light.Width == 16 && dark.Width == 32;
            static double Ink(bool lightTaskbar)
            {
                using var icon = TrayIcon.LoadIcon(lightTaskbar, 16); using var bitmap = icon.ToBitmap();
                double sum = 0, weight = 0;
                for (int y = 0; y < bitmap.Height; y++) for (int x = 0; x < bitmap.Width; x++)
                {
                    var c = bitmap.GetPixel(x, y); if (c.A < 128) continue;
                    sum += (0.2126 * c.R + 0.7152 * c.G + 0.0722 * c.B) / 255; weight++;
                }
                return weight == 0 ? double.NaN : sum / weight;
            }
            var lightInk = Ink(true); var darkInk = Ink(false);
            report.Measurements["tray_icon_ink_light_taskbar"] = Math.Round(lightInk, 3); report.Measurements["tray_icon_ink_dark_taskbar"] = Math.Round(darkInk, 3);
            report.Checks["tray_icon_ink_contrasts_with_taskbar"] = lightInk < 0.35 && darkInk > 0.65;
        }
        catch (Exception error) { report.Checks["apex_tray_icons_load_light_and_dark"] = false; report.Notes["apex_tray_icons"] = error.GetType().Name + ": " + error.Message; }
        try
        {
            using var stream = TrayIcon.AppIconStream();
            using var reader = new BinaryReader(stream);
            reader.ReadUInt16(); var type = reader.ReadUInt16(); var count = reader.ReadUInt16();
            var sizes = new List<int>();
            for (int i = 0; i < count; i++) { var width = reader.ReadByte(); reader.ReadBytes(15); sizes.Add(width == 0 ? 256 : width); }
            report.Checks["app_icon_is_plated_apex_at_shell_sizes"] = type == 1 && new[] { 16, 20, 24, 32, 40, 48, 64, 256 }.All(sizes.Contains);
        }
        catch (Exception error) { report.Checks["app_icon_is_plated_apex_at_shell_sizes"] = false; report.Notes["app_icon"] = error.GetType().Name; }
        report.Checks["menu_font_is_instrument_sans"] = PrivateFonts.Family.Name == "Instrument Sans";
        var fixture = FixtureRender.LoadFixture(out _);
        report.Checks["fixture_is_sanitized"] = fixture.Accounts.Count > 0 && fixture.Accounts.All(account => account.Email is null || account.Email.EndsWith("@example.com", StringComparison.Ordinal));
    }

    private static void ResetPendingChecks(CheckReport report)
    {
        var saved = Formatting.Now;
        try
        {
            var now = DateTimeOffset.Parse("2026-10-02T12:00:00Z", System.Globalization.CultureInfo.InvariantCulture);
            Formatting.Now = () => now;
            const string past = "2026-10-02T11:00:00Z", future = "2026-10-02T15:00:00Z";
            static QuotaWindow Window(string reset, string? sampled = null) => new() { Key = "five_hour", Label = "5h", Kind = "rate_limit", WindowMinutes = 300, UsedPercent = 37, ResetAt = reset, SampledAt = sampled };
            var older = new DashboardAccount { Provider = "claude", Plan = "max", SampledAt = "2026-10-02T10:00:00Z" };
            var newer = new DashboardAccount { Provider = "claude", Plan = "max", SampledAt = "2026-10-02T11:30:00Z" };
            var unknown = new DashboardAccount { Provider = "claude", Plan = "max" };
            var resetAt = DateTimeOffset.Parse(past, System.Globalization.CultureInfo.InvariantCulture);
            report.Checks["reset_passed_with_older_sample_is_pending"] = Formatting.PendingReset(older, Window(past)) == resetAt;
            report.Checks["reset_passed_with_newer_sample_shows_normally"] = Formatting.PendingReset(newer, Window(past)) is null;
            report.Checks["reset_in_future_shows_normally"] = Formatting.PendingReset(older, Window(future)) is null && Formatting.PendingReset(unknown, Window(future)) is null;
            report.Checks["reset_passed_with_unknown_sample_is_pending"] = Formatting.PendingReset(unknown, Window(past)) == resetAt && Formatting.PendingReset(unknown, Window(past, "not-a-time")) == resetAt;
            report.Checks["reset_pending_reads_window_sample_before_account_sample"] = Formatting.PendingReset(older, Window(past, "2026-10-02T11:45:00Z")) is null && Formatting.PendingReset(newer, Window(past, "2026-10-02T10:30:00Z")) == resetAt;
            report.Checks["reset_pending_leaves_amounts_unlimited_and_disabled"] = Formatting.PendingReset(older, new QuotaWindow { Key = "credits", Kind = "balance", Remaining = 4, ResetAt = past }) is null
                && Formatting.PendingReset(older, new QuotaWindow { Key = "x", Unlimited = true, ResetAt = past }) is null && Formatting.PendingReset(older, new QuotaWindow { Key = "y", Enabled = false, ResetAt = past }) is null;
            var serverMarked = Window(future); serverMarked.ResetPassed = true;
            report.Checks["reset_pending_honours_the_servers_reset_passed"] = Formatting.PendingReset(newer, serverMarked) == DateTimeOffset.Parse(future, System.Globalization.CultureInfo.InvariantCulture)
                && JsonSerializer.Deserialize<QuotaWindow>("{\"key\":\"five_hour\",\"usedPercent\":12,\"resetAt\":\"2026-10-02T11:00:00Z\",\"resetPassed\":true}", Formatting.Json)!.ResetPassed == true
                && Formatting.PendingReset(older, new QuotaWindow { Key = "credits", Kind = "balance", Remaining = 4, ResetAt = past, ResetPassed = true }) is null;
            var forms = Formatting.PendingForms(resetAt);
            report.Checks["reset_pending_text_names_the_reset_and_no_number"] = forms[0] == Formatting.ResetAt(resetAt) + " · new reading pending" && forms[0].StartsWith("Reset at ", StringComparison.Ordinal)
                && forms.All(form => !form.Contains('%')) && Formatting.ResetPendingLong(resetAt).EndsWith(" · new reading pending", StringComparison.Ordinal);
            report.Notes["reset_pending_text"] = forms[0];
            var codex = new AccountDashboard { Accounts = { new DashboardAccount { Provider = "codex", Email = "codex-2@example.com", SampledAt = "2026-10-02T10:00:00Z", Windows = { new QuotaWindow { Key = "seven_day", Label = "Weekly", UsedPercent = 9.25, WindowMinutes = 10080, ResetAt = past } } } } };
            var pendingTip = Formatting.TrayTooltip(codex);
            codex.Accounts[0].SampledAt = "2026-10-02T11:30:00Z";
            report.Checks["tray_tooltip_hides_weekly_percent_after_its_reset"] = pendingTip == "AI Account Center · Codex: codex-2, weekly reset, new reading pending" && Formatting.TrayTooltip(codex) == "AI Account Center · Codex: codex-2, 90.75% weekly left";
        }
        finally { Formatting.Now = saved; }
    }

    private static void HiddenRenderChecks(CheckReport report)
    {
        var fixture = FixtureRender.LoadFixture(out _);
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
        try
        {
            window.UseFixtureConnection();
            var samples = 0;
            window.SampleChanged += () => samples++;
            window.ApplyDashboardSample(fixture);
            report.Checks["hidden_render_paints_before_first_show"] =
                !window.RenderDirtyForCheck && FixtureRender.FindUid(window.ContentPanel, "section:codex") is not null;
            window.SimulateHideForCheck();
            var hidden = JsonSerializer.Deserialize<AccountDashboard>(JsonSerializer.Serialize(fixture, Formatting.Json), Formatting.Json)!;
            hidden.Accounts.RemoveAll(account => account.Provider == "codex");
            var children = window.ContentPanel.Children.Count;
            window.ApplyDashboardSample(hidden);
            report.Checks["hidden_render_defers_while_hidden"] = window.RenderDirtyForCheck
                && window.Dashboard is not null && window.Dashboard.Accounts.All(account => account.Provider != "codex")
                && window.ContentPanel.Children.Count == children
                && FixtureRender.FindUid(window.ContentPanel, "section:codex") is not null
                && samples == 2;
            window.RenderDeferredForCheck();
            report.Checks["hidden_render_rebuilds_on_open"] = !window.RenderDirtyForCheck
                && FixtureRender.FindUid(window.ContentPanel, "section:codex") is null;
        }
        finally { window.AllowClose = true; window.Close(); }
    }

    private static async Task SignInChangeChecks(CheckReport report)
    {
        var folder = Path.Combine(Path.GetTempPath(), "aac-signin-check-" + Guid.NewGuid().ToString("N"));
        var store = Path.Combine(folder, "connection.dpapi");
        var firstRunStore = Path.Combine(folder, "first-run", "connection.dpapi");
        var real = Path.GetFullPath(SecureStore.StateDirectory).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
        var isolated = !Path.GetFullPath(store).StartsWith(real, StringComparison.OrdinalIgnoreCase) && !Path.GetFullPath(firstRunStore).StartsWith(real, StringComparison.OrdinalIgnoreCase)
            && !string.Equals(Path.GetFullPath(store), Path.GetFullPath(SecureStore.SettingsPath), StringComparison.OrdinalIgnoreCase);
        report.Checks["sign_in_checks_use_an_isolated_store"] = isolated;
        if (!isolated) return;
        using var fixture = new SignInFixture();
        using var elsewhere = new NotDashboardFixture();
        MainWindow? window = null, first = null, third = null;
        try
        {
            Directory.CreateDirectory(folder);
            SecureStore.Save(new ConnectionSettings { BaseURL = fixture.Origin, Username = "fixture", Password = "fixture-old" }, store);
            var panel = window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            panel.UseConnectionStoreForCheck(store);
            var bytes = File.ReadAllBytes(store);
            var liveClient = panel.ClientForCheck; var liveConnection = panel.ConnectionForCheck;
            bool Unchanged() => liveClient is not null && File.ReadAllBytes(store).AsSpan().SequenceEqual(bytes) && ReferenceEquals(panel.ClientForCheck, liveClient)
                && ReferenceEquals(panel.ConnectionForCheck, liveConnection) && !Directory.EnumerateFiles(folder, "*.tmp-*", SearchOption.AllDirectories).Any() && !panel.CheckingConnection;

            var refused = await panel.SubmitConnection(ClosedLoopbackOrigin(), "fixture", "fixture-new");
            report.Notes["sign_in_wrong_address_message"] = refused ?? "";
            report.Checks["sign_in_wrong_address_keeps_saved_connection_and_client"] = refused == "Could not reach a dashboard at that address. The saved connection was not changed." && Unchanged();
            var wrongServer = await panel.SubmitConnection(elsewhere.Origin, "fixture", "fixture-new");
            report.Checks["sign_in_address_that_is_not_the_dashboard_keeps_saved_connection"] = wrongServer == "That address answered, but not as an AI Account Center dashboard. The saved connection was not changed." && Unchanged();

            var rejected = await panel.SubmitConnection(fixture.Origin, "fixture", "wrong-password");
            report.Notes["sign_in_wrong_login_message"] = rejected ?? "";
            report.Checks["sign_in_wrong_login_keeps_saved_connection_and_client"] = rejected == "The dashboard did not accept that username and password. The saved connection was not changed." && Unchanged() && fixture.SettingsReads == 0;

            fixture.ArmSlowLogin();
            var slow = panel.SubmitConnection(fixture.Origin, "fixture-slow", "fixture-new");
            var arrived = await Task.WhenAny(fixture.SlowLoginArrived, Task.Delay(10000)) == fixture.SlowLoginArrived;
            var checking = panel.CheckingConnection;
            panel.CancelConnectionCheck();
            var cancelled = await slow;
            report.Notes["sign_in_cancel_message"] = cancelled ?? "";
            report.Checks["sign_in_cancel_mid_check_keeps_saved_connection_and_client"] = arrived && checking && cancelled == "Connection check cancelled. The saved connection was not changed." && Unchanged();

            fixture.ArmSlowLogin();
            panel.ConnectionCheckTimeout = TimeSpan.FromMilliseconds(500);
            var late = await panel.SubmitConnection(fixture.Origin, "fixture-slow", "fixture-new");
            panel.ConnectionCheckTimeout = TimeSpan.FromSeconds(15);
            report.Checks["sign_in_timeout_keeps_saved_connection_and_client"] = late == "The dashboard took too long to answer. The saved connection was not changed." && Unchanged();

            var invalid = await panel.SubmitConnection("http://127.0.0.1:3000/account", "fixture", "fixture-new");
            report.Checks["sign_in_invalid_address_never_contacts_or_saves"] = invalid is not null && Unchanged();

            var before = fixture.Requests.Count;
            var ok = await panel.SubmitConnection(fixture.Origin, " fixture ", "fixture-new");
            var saved = SecureStore.Load(store);
            var sequence = fixture.Requests.Skip(before).ToArray();
            report.Checks["sign_in_success_logs_in_then_reads_with_the_session"] = sequence.SequenceEqual(new[] { "POST /api/auth/login 200", "GET /api/accounts/settings 200" });
            report.Checks["sign_in_success_replaces_saved_connection_and_client"] = ok is null && !File.ReadAllBytes(store).AsSpan().SequenceEqual(bytes)
                && saved is { Username: "fixture", Password: "fixture-new" } && saved.BaseURL == fixture.Origin
                && panel.ClientForCheck is { } replaced && !ReferenceEquals(replaced, liveClient) && replaced.BaseURL == new Uri(fixture.Origin + "/")
                && panel.ConnectionForCheck is { Password: "fixture-new" } && !Directory.EnumerateFiles(folder, "*.tmp-*", SearchOption.AllDirectories).Any();
            report.Checks["sign_in_success_keeps_the_dpapi_json_shape"] = SecureStore.StoredKeysForCheck(store).SequenceEqual(new[] { "baseURL", "username", "password" });

            var verifiedClient = panel.ClientForCheck;
            var blank = await panel.SubmitConnection(fixture.Origin, "fixture", "");
            report.Checks["sign_in_blank_password_rechecks_the_saved_password"] = blank is null && SecureStore.Load(store)?.Password == "fixture-new" && !ReferenceEquals(panel.ClientForCheck, verifiedClient);

            var fresh = first = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            fresh.UseConnectionStoreForCheck(firstRunStore);
            var firstRejected = await fresh.SubmitConnection(fixture.Origin, "fixture", "wrong-password");
            var firstRefused = await fresh.SubmitConnection(ClosedLoopbackOrigin(), "fixture", "fixture-new");
            report.Checks["first_run_failure_saves_nothing"] = firstRejected == "The dashboard did not accept that username and password. Nothing was saved."
                && firstRefused == "Could not reach a dashboard at that address. Nothing was saved."
                && !File.Exists(firstRunStore) && fresh.ClientForCheck is null && fresh.ConnectionForCheck is null;
            var firstOk = await fresh.SubmitConnection(fixture.Origin, "fixture", "fixture-new");
            report.Checks["first_run_success_saves_the_verified_connection"] = firstOk is null && SecureStore.Load(firstRunStore) is { Password: "fixture-new" } && fresh.ClientForCheck is not null;
            var withToken = Path.Combine(folder, "with-token", "connection.dpapi");
            using (var token = JsonDocument.Parse("{\"futureSetting\":\"kept\",\"futureCount\":1}"))
                SecureStore.Save(new ConnectionSettings { BaseURL = fixture.Origin, Username = "fixture", Password = "fixture-old", Extra = token.RootElement.EnumerateObject().ToDictionary(item => item.Name, item => item.Value.Clone()) }, withToken);
            var paired = third = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            paired.UseConnectionStoreForCheck(withToken);
            var pairedFailed = await paired.SubmitConnection(fixture.Origin, "fixture", "wrong-password");
            var pairedOk = await paired.SubmitConnection(fixture.Origin, "fixture", "fixture-new");
            var reloaded = SecureStore.Load(withToken);
            report.Checks["sign_in_change_keeps_other_stored_members_exactly"] = pairedFailed is not null && pairedOk is null && reloaded is { Password: "fixture-new" }
                && reloaded.Extra?["futureSetting"].GetString() == "kept" && reloaded.Extra?["futureCount"].GetInt32() == 1
                && SecureStore.StoredKeysForCheck(withToken).OrderBy(key => key, StringComparer.Ordinal).SequenceEqual(new[] { "baseURL", "futureCount", "futureSetting", "password", "username" });
            report.Checks["sign_in_requests_reach_only_the_loopback_fixtures"] = fixture.Requests.Count > 0 && fixture.Unexpected == 0;
        }
        catch (Exception error)
        {
            report.Checks["sign_in_change_checks_completed"] = false;
            report.Notes["sign_in_change_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally
        {
            foreach (var shown in new[] { window, first, third }) if (shown is not null) { shown.AllowClose = true; shown.Close(); }
            try { Directory.Delete(folder, true); } catch { }
        }
    }

    private static async Task ClaudeOpenChecks(CheckReport report)
    {
        const string accepted = "{\"id\":\"gmail\",\"platform\":\"mac\",\"state\":\"checking\",\"operationId\":\"op_fixture_0001\"}";
        const string openedReply = "{\"opened\":true,\"id\":\"gmail\",\"platform\":\"mac\"}";
        static string Operation(string state, int? confirmed = null, int? total = null, string? message = null, string id = "op_fixture_0001", string platform = "mac") =>
            "{\"id\":\"" + id + "\",\"platform\":\"" + platform + "\",\"state\":\"" + state + "\","
            + "\"confirmedCount\":" + (confirmed is int c ? c.ToString() : "null") + ",\"totalCount\":" + (total is int t ? t.ToString() : "null") + ","
            + "\"message\":" + (message is null ? "null" : "\"" + message + "\"") + "}";
        static string ProfileList(string? operation, string id = "gmail") =>
            "{\"profiles\":[{\"id\":\"" + id + "\",\"email\":\"" + id + "@example.invalid\",\"openOperation\":" + (operation ?? "null") + "}]}";
        static ClaudeOpenOperation Decode(string json) => JsonSerializer.Deserialize<ClaudeDesktopProfile>(
            "{\"id\":\"gmail\",\"openOperation\":" + json + "}", Formatting.Json)!.OpenOperation!;

        using var fixture = new ClaudeOpenFixture();
        using var client = new DashboardClient(new ConnectionSettings { BaseURL = fixture.Origin, Username = "fixture", Password = "fixture-only" });
        await client.Verify(TimeSpan.FromSeconds(10), CancellationToken.None);
        var texts = new List<string>();
        Func<ClaudeOpenProgress, Task> record = progress => { lock (texts) texts.Add(progress.Text); return Task.CompletedTask; };
        void Arm(string openBody, int openStatus, string? profileFallback, params string[] profiles)
        {
            fixture.OpenReplies.Clear(); fixture.OpenReplies.Add((openStatus, openBody));
            fixture.ProfileReplies.Clear(); fixture.ResetProfileQueue();
            foreach (var body in profiles) fixture.ProfileReplies.Add((200, body));
            fixture.ProfileFallback = profileFallback is null ? (500, "{}") : (200, profileFallback);
            lock (texts) texts.Clear();
        }
        string[] Said() { lock (texts) return texts.ToArray(); }

        var posts = fixture.Opens;
        Arm(openedReply, 200, null);
        var plain = await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record, new ClaudeOpenPolling());
        report.Notes["claude_open_200_texts"] = string.Join(" | ", Said());
        report.Checks["claude_open_200_finishes_at_once"] = plain is { Opened: true, Finished: true, Text: "Opened" }
            && Said().SequenceEqual(new[] { "Opening", "Opened" })
            && fixture.Opens - posts == 1 && fixture.ProfileReads == 0;
        report.Checks["claude_open_post_opts_into_the_async_answer"] = fixture.PreferHeaders.Count == 1
            && fixture.PreferHeaders[0] == "respond-async" && fixture.OpenBodies.Count == 1
            && fixture.OpenBodies[0] == "{\"platform\":\"mac\"}";

        posts = fixture.Opens;
        var reads = fixture.ProfileReads;
        Arm(accepted, 202, null,
            ProfileList(Operation("checking")),
            ProfileList(Operation("copying", 3, 18)),
            ProfileList(Operation("copying", 18, 18)),
            ProfileList(Operation("opening")),
            ProfileList(Operation("opened")));
        var clock = new OpenClock();
        var polled = await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record,
            new ClaudeOpenPolling(), clock.Now, clock.Advance);
        report.Notes["claude_open_202_texts"] = string.Join(" | ", Said());
        report.Checks["claude_open_202_polls_to_opened_with_counts"] = polled is { Opened: true, Finished: true }
            && Said().SequenceEqual(new[] { "Opening", "Copying history", "Copying history 3 of 18", "Copying history 18 of 18", "Opening", "Opened" })
            && fixture.Opens - posts == 1 && fixture.ProfileReads - reads == 5
            && clock.Slept.SequenceEqual(Enumerable.Repeat(TimeSpan.FromSeconds(1), 5));

        posts = fixture.Opens;
        Arm(accepted, 202, null,
            ProfileList(Operation("copying", 2, 9)),
            ProfileList(Operation("failed", message: "Claude desktop request timed out.")));
        var failed = await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record, new ClaudeOpenPolling());
        report.Notes["claude_open_failed_text"] = failed?.Text ?? "";
        report.Checks["claude_open_202_failed_shows_the_server_message"] = failed is { Opened: false, Finished: true, Text: "Claude desktop request timed out." }
            && fixture.Opens - posts == 1;

        Arm(accepted, 202, null, ProfileList(Operation("blocked_uncertain")));
        var blocked = await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record, new ClaudeOpenPolling());
        report.Checks["claude_open_202_blocked_uncertain_uses_the_fixed_sentence"] = blocked is { Opened: false, Finished: true }
            && blocked.Text == ClaudeOpenFlow.HistoryUnconfirmed;
        report.Checks["claude_open_only_a_bounded_single_line_server_sentence_reaches_the_row"] =
            ClaudeOpenFlow.PublicMessage(new string('x', 301)) == ClaudeOpenFlow.HistoryUnconfirmed
            && ClaudeOpenFlow.PublicMessage("line\nFIXTURE_ONLY_PRIVATE") == ClaudeOpenFlow.HistoryUnconfirmed
            && ClaudeOpenFlow.PublicMessage("") == ClaudeOpenFlow.HistoryUnconfirmed
            && ClaudeOpenFlow.PublicMessage(null) == ClaudeOpenFlow.HistoryUnconfirmed
            && ClaudeOpenFlow.PublicMessage("Claude history copy is unconfirmed.") == "Claude history copy is unconfirmed.";

        posts = fixture.Opens;
        reads = fixture.ProfileReads;
        Arm("{\"error\":\"FIXTURE_ONLY_PRIVATE canary\",\"code\":\"history_unconfirmed\"}", 409, null);
        string? refused = null;
        try { await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record, new ClaudeOpenPolling()); }
        catch (InvalidOperationException error) { refused = error.Message; }
        report.Notes["claude_open_409_text"] = refused ?? "";
        report.Checks["claude_open_409_history_unconfirmed_uses_the_fixed_sentence"] =
            refused is not null && refused == ClaudeOpenFlow.HistoryUnconfirmed
            && !refused.Contains("FIXTURE_ONLY", StringComparison.Ordinal)
            && fixture.Opens - posts == 1 && fixture.ProfileReads == reads;

        posts = fixture.Opens;
        reads = fixture.ProfileReads;
        Arm(accepted, 202, profileFallback: ProfileList(Operation("checking")));
        var deadline = new OpenClock();
        var gaveUp = await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record,
            new ClaudeOpenPolling(), deadline.Now, deadline.Advance);
        var slept = deadline.Slept;
        report.Measurements["claude_open_poll_reads"] = fixture.ProfileReads - reads;
        report.Checks["claude_open_poll_gives_up_after_three_minutes"] = gaveUp is { Opened: false, Finished: true }
            && gaveUp.Text == ClaudeOpenFlow.StillWorking
            && Said().SequenceEqual(new[] { "Opening", "Copying history", ClaudeOpenFlow.StillWorking })
            && slept.Length == 132 && slept.Take(120).All(step => step == TimeSpan.FromSeconds(1))
            && slept.Skip(120).All(step => step == TimeSpan.FromSeconds(5))
            && slept.Aggregate(TimeSpan.Zero, (total, step) => total + step) == TimeSpan.FromMinutes(3)
            && fixture.ProfileReads - reads == 132 && fixture.Opens - posts == 1;

        posts = fixture.Opens;
        Arm(accepted, 202, null, ProfileList(Operation("copying", 1, 4)), ProfileList(Operation("opened")));
        var coordinator = new ClaudeOpenCoordinator();
        var gate = new OpenGate();
        var first = ClaudeOpenFlow.Run(client, "gmail", "mac", coordinator, record, new ClaudeOpenPolling(), null, gate.Hold);
        var waited = 0;
        while (!gate.Arrived && waited < 1000) { await Task.Delay(5); waited++; }
        var running = coordinator.IsRunning("gmail");
        var second = await ClaudeOpenFlow.Run(client, "gmail", "windows", coordinator, _ => Task.CompletedTask, new ClaudeOpenPolling());
        gate.Release();
        var outcome = await first;
        report.Checks["claude_open_never_sends_a_second_post_while_one_runs"] = waited < 1000 && running
            && second is null && outcome is { Opened: true } && !coordinator.IsRunning("gmail")
            && fixture.Opens - posts == 1;

        reads = fixture.ProfileReads;
        Arm(accepted, 202, null,
            ProfileList(Operation("opened"), id: "party"),
            ProfileList(Operation("opened", platform: "windows")),
            ProfileList(Operation("opened", id: "op_other")));
        fixture.ProfileReplies.Add((500, "{}"));
        fixture.ProfileReplies.Add((200, "{\"notProfiles\":true}"));
        fixture.ProfileReplies.Add((200, ProfileList(Operation("fixture_unknown_state"))));
        fixture.ProfileReplies.Add((200, ProfileList(null)));
        fixture.ProfileReplies.Add((200, ProfileList(Operation("opened"))));
        var matched = await ClaudeOpenFlow.Run(client, "gmail", "mac", new ClaudeOpenCoordinator(), record, new ClaudeOpenPolling());
        report.Checks["claude_open_reads_only_its_own_operation"] = matched is { Opened: true }
            && Said().SequenceEqual(new[] { "Opening", "Opened" }) && fixture.ProfileReads - reads == 8;

        report.Checks["claude_open_row_text_comes_only_from_the_state"] =
            ClaudeOpenFlow.TextFor(Decode(Operation("checking"))) == "Copying history"
            && ClaudeOpenFlow.TextFor(Decode(Operation("copying"))) == "Copying history"
            && ClaudeOpenFlow.TextFor(Decode(Operation("copying", 3, 18))) == "Copying history 3 of 18"
            && ClaudeOpenFlow.TextFor(Decode(Operation("copying", 0, 18))) == "Copying history 0 of 18"
            && ClaudeOpenFlow.TextFor(Decode(Operation("copying", 3))) == "Copying history"
            && ClaudeOpenFlow.TextFor(Decode(Operation("opening"))) == "Opening"
            && ClaudeOpenFlow.TextFor(Decode(Operation("opened"))) == "Opened"
            && ClaudeOpenFlow.TextFor(Decode(Operation("failed", message: "Claude account could not be opened safely."))) == "Claude account could not be opened safely."
            && ClaudeOpenFlow.TextFor(Decode(Operation("blocked_uncertain"))) == ClaudeOpenFlow.HistoryUnconfirmed
            && ClaudeOpenFlow.TextFor(Decode(Operation("fixture_unknown_state"))) is null;
        report.Checks["claude_open_only_terminal_states_end_the_poll"] =
            Decode(Operation("opened")).IsTerminal && Decode(Operation("failed")).IsTerminal && Decode(Operation("blocked_uncertain")).IsTerminal
            && !Decode(Operation("checking")).IsTerminal && !Decode(Operation("copying")).IsTerminal
            && !Decode(Operation("opening")).IsTerminal && !Decode(Operation("fixture_unknown_state")).IsTerminal
            && Decode(Operation("opened")).IsOpened && !Decode(Operation("failed")).IsOpened;
        report.Checks["claude_open_requests_reach_only_the_loopback_fixture"] = fixture.Opens > 0 && fixture.Unexpected == 0;

        var folder = Path.Combine(Path.GetTempPath(), "aac-open-check-" + Guid.NewGuid().ToString("N"));
        var store = Path.Combine(folder, "connection.dpapi");
        var real = Path.GetFullPath(SecureStore.StateDirectory).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
        report.Checks["claude_open_checks_use_an_isolated_store"] = !Path.GetFullPath(store).StartsWith(real, StringComparison.OrdinalIgnoreCase)
            && !string.Equals(Path.GetFullPath(store), Path.GetFullPath(SecureStore.SettingsPath), StringComparison.OrdinalIgnoreCase);
        var launched = new List<string>();
        var realLaunch = MainWindow.Launch;
        MainWindow? panel = null, disconnected = null;
        try
        {
            Directory.CreateDirectory(folder);
            SecureStore.Save(new ConnectionSettings { BaseURL = ClosedLoopbackOrigin(), Username = "fixture", Password = "fixture-only" }, store);
            MainWindow.Launch = info => { lock (launched) launched.Add(info.FileName); return null; };
            panel = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            panel.UseConnectionStoreForCheck(store);
            var account = new DashboardAccount
            {
                Id = "claude:gmail", Provider = "claude", Label = "fixture", Email = "fixture@example.com", Platform = "windows", Status = "ok",
                Capabilities = new AccountCapabilities { ClaudeProfileId = "gmail", ClaudePlatforms = new List<string> { "mac", "windows" } }
            };
            await panel.OpenClaudeForCheck(account, "windows");
            report.Notes["windows_unreachable_message"] = panel.StatusFlashForCheck ?? "";
            report.Checks["windows_open_never_starts_a_uri_when_the_dashboard_is_unreachable"] =
                panel.StatusFlashForCheck == ClaudeOpenFlow.Unreachable && launched.Count == 0 && !panel.OpenRunningForCheck(account.Id);
            panel.OpenDashboard();
            report.Checks["windows_launch_seam_is_the_only_shell_launch_path"] = launched.Count == 1
                && launched[0].StartsWith("http", StringComparison.Ordinal);
            disconnected = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            await disconnected.OpenClaudeForCheck(account, "windows");
            report.Checks["windows_open_without_a_connection_says_the_dashboard_is_unreachable"] =
                disconnected.StatusFlashForCheck == ClaudeOpenFlow.Unreachable && launched.Count == 1;
        }
        catch (Exception error)
        {
            report.Checks["claude_open_checks_completed"] = false;
            report.Notes["claude_open_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally
        {
            MainWindow.Launch = realLaunch;
            foreach (var shown in new[] { panel, disconnected }) if (shown is not null) { shown.AllowClose = true; shown.Close(); }
            try { Directory.Delete(folder, true); } catch { }
        }
    }

    private sealed class OpenClock
    {
        private readonly object gate = new();
        private readonly List<TimeSpan> steps = new();
        private DateTimeOffset current = DateTimeOffset.Parse("2026-10-02T12:00:00Z", System.Globalization.CultureInfo.InvariantCulture);
        public DateTimeOffset Now() { lock (gate) return current; }
        public TimeSpan[] Slept { get { lock (gate) return steps.ToArray(); } }
        public Task Advance(TimeSpan delay) { lock (gate) { current += delay; steps.Add(delay); } return Task.CompletedTask; }
    }

    private sealed class OpenGate
    {
        private readonly object gate = new();
        private bool arrived, released;
        public bool Arrived { get { lock (gate) return arrived; } }
        public bool Released { get { lock (gate) return released; } }
        public void Release() { lock (gate) released = true; }
        public Task Hold(TimeSpan delay)
        {
            lock (gate) arrived = true;
            return Wait();
        }
        private async Task Wait()
        {
            var waited = 0;
            while (!Released && waited < 1000) { await Task.Delay(5); waited++; }
        }
    }

    private sealed class ClaudeOpenFixture : IDisposable
    {
        private readonly HttpListener listener = new();
        private readonly object gate = new();
        private readonly List<string> requests = new();
        private readonly List<string> preferHeaders = new();
        private readonly List<string> openBodies = new();
        private readonly List<(int Status, string Body)> openReplies = new();
        private readonly List<(int Status, string Body)> profileReplies = new();
        private int opens, reads, unexpected, index;

        public string Origin { get; }
        public (int Status, string Body) ProfileFallback { get; set; } = (500, "{}");
        public List<(int Status, string Body)> OpenReplies => openReplies;
        public List<(int Status, string Body)> ProfileReplies => profileReplies;
        public int Opens { get { lock (gate) return opens; } }
        public int ProfileReads { get { lock (gate) return reads; } }
        public int Unexpected { get { lock (gate) return unexpected; } }
        public List<string> Requests { get { lock (gate) return requests.ToList(); } }
        public List<string> PreferHeaders { get { lock (gate) return preferHeaders.ToList(); } }
        public List<string> OpenBodies { get { lock (gate) return openBodies.ToList(); } }
        public void ResetProfileQueue() { lock (gate) index = 0; }

        public ClaudeOpenFixture()
        {
            var socket = new TcpListener(IPAddress.Loopback, 0); socket.Start();
            var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
            Origin = $"http://127.0.0.1:{port}";
            listener.Prefixes.Add(Origin + "/"); listener.Start();
            _ = Task.Run(Loop);
        }

        private async Task Loop()
        {
            while (true)
            {
                HttpListenerContext context;
                try { context = await listener.GetContextAsync(); } catch { return; }
                _ = Task.Run(() => Handle(context));
            }
        }

        private async Task Handle(HttpListenerContext context)
        {
            try
            {
                var request = context.Request; var path = request.Url!.AbsolutePath;
                var signedIn = request.Cookies["fixture-session"]?.Value == "yes";
                var isOpen = request.HttpMethod == "POST" && path.StartsWith("/api/claude/desktop-profiles/", StringComparison.Ordinal)
                    && path.EndsWith("/open", StringComparison.Ordinal);
                int status; string body;
                if (request.HttpMethod == "POST" && path == "/api/auth/login")
                {
                    using var json = JsonDocument.Parse(await Read(request));
                    if (json.RootElement.GetProperty("username").GetString() == "fixture" && json.RootElement.GetProperty("password").GetString() == "fixture-only")
                    {
                        context.Response.SetCookie(new Cookie("fixture-session", "yes", "/") { HttpOnly = true });
                        (status, body) = (200, "{\"success\":true}");
                    }
                    else (status, body) = (401, "{\"error\":\"Invalid credentials\"}");
                }
                else if (!signedIn) (status, body) = (401, "{\"error\":\"Authentication required\"}");
                else if (request.HttpMethod == "GET" && path == "/api/accounts/settings") (status, body) = (200, "{\"refreshIntervalSeconds\":60}");
                else if (isOpen)
                {
                    var sent = await Read(request);
                    lock (gate)
                    {
                        opens++;
                        preferHeaders.Add(request.Headers["Prefer"] ?? "");
                        openBodies.Add(sent);
                        var reply = openReplies.Count > 0 ? openReplies[0] : (Status: 500, Body: "{}");
                        status = reply.Status; body = reply.Body;
                    }
                }
                else if (request.HttpMethod == "GET" && path == "/api/claude/desktop-profiles")
                {
                    lock (gate)
                    {
                        var reply = index < profileReplies.Count ? profileReplies[index] : ProfileFallback;
                        index++; reads++;
                        status = reply.Status; body = reply.Body;
                    }
                }
                else { lock (gate) unexpected++; (status, body) = (404, "{\"error\":\"Not found\"}"); }
                lock (gate) requests.Add($"{request.HttpMethod} {path} {status}");
                var bytes = Encoding.UTF8.GetBytes(body);
                context.Response.StatusCode = status;
                context.Response.ContentType = "application/json";
                context.Response.ContentLength64 = bytes.Length;
                await context.Response.OutputStream.WriteAsync(bytes);
                context.Response.Close();
            }
            catch { try { context.Response.Abort(); } catch { } }
        }

        private static async Task<string> Read(HttpListenerRequest request)
        {
            using var reader = new StreamReader(request.InputStream);
            return await reader.ReadToEndAsync();
        }

        public void Dispose() { try { listener.Stop(); listener.Close(); } catch { } }
    }

    private static string ClosedLoopbackOrigin()
    {
        var socket = new TcpListener(IPAddress.Loopback, 0); socket.Start();
        var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
        return $"http://127.0.0.1:{port}";
    }

    internal static void ApiCreditsChecks(CheckReport report)
    {
        var now = DateTimeOffset.Parse("2026-12-09T18:00:00Z", System.Globalization.CultureInfo.InvariantCulture);
        var providers = new[] { "claude", "codex", "antigravity", "muse" };
        bool visibleAll = true;
        bool excludedFromMetersAll = true;
        foreach (var provider in providers)
        {
            var meterKey = provider == "antigravity" ? "cli-gemini-5h" : provider == "muse" ? "weekly" : "seven_day";
            var account = new DashboardAccount
            {
                Id = provider + ":one",
                Provider = provider,
                Status = "ok",
                Windows = new List<QuotaWindow>
                {
                    new() { Key = meterKey, Label = "Quota", Kind = "rate_limit", UsedPercent = 12 },
                    new()
                    {
                        Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD",
                        Used = 12.5, Limit = 200, Remaining = 187.5,
                        ResetAt = "2027-01-01T00:00:00Z", ExpiresAt = "2027-01-01T00:00:00Z"
                    }
                }
            };
            if (provider == "antigravity")
                account.Windows.Add(new QuotaWindow { Key = "google-ai-credits", Label = "Google AI credits", Kind = "balance", Remaining = 250, Unit = "credits" });

            var visible = Formatting.VisibleWindows(account);
            if (!visible.Any(w => w.Key == "api_credits")) visibleAll = false;
            if (provider == "antigravity" && visible.Any(w => w.Key == "google-ai-credits")) visibleAll = false;
            if (MainWindow.Meters(account).Any(w => w.Key == "api_credits")) excludedFromMetersAll = false;
        }
        report.Checks["api_credits_visible_for_claude_codex_antigravity_muse"] = visibleAll;
        report.Checks["api_credits_excluded_from_compact_meters"] = excludedFromMetersAll;

        var expiring = new QuotaWindow
        {
            Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD",
            Used = 12.5, Limit = 200, Remaining = 187.5,
            ResetAt = "2027-01-01T00:00:00Z", ExpiresAt = "2027-01-01T00:00:00Z"
        };
        var rolling = new QuotaWindow
        {
            Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD",
            Used = 0, Limit = 100, Remaining = 100,
            ResetAt = "2027-01-01T00:00:00Z"
        };
        var expiringDetail = Formatting.ApiCreditsDetail(expiring, now);
        var rollingDetail = Formatting.ApiCreditsDetail(rolling, now);
        report.Checks["api_credits_value_and_detail_format"] =
            Formatting.ApiCreditsValue(expiring) == "$187.50 of $200.00 left"
            && Formatting.ApiCreditsValue(rolling) == "$100.00 of $100.00 left"
            && expiringDetail.Contains("$12.50 used", StringComparison.Ordinal)
            && expiringDetail.Contains("Resets ", StringComparison.Ordinal)
            && !expiringDetail.Contains("Expires ", StringComparison.Ordinal)
            && !rollingDetail.Contains("used", StringComparison.Ordinal)
            && rollingDetail.Contains("Resets ", StringComparison.Ordinal)
            && !rollingDetail.Contains("Expiration", StringComparison.Ordinal);
        var estimated = new QuotaWindow
        {
            Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD",
            Used = 40.26, Limit = 200, Remaining = 159.74, Estimated = true,
            ResetAt = "2027-01-01T00:00:00Z"
        };
        var exhausted = new QuotaWindow
        {
            Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD",
            Used = null, Limit = 200, Remaining = 0, Estimated = false, Exhausted = true,
            ResetAt = "2027-01-01T00:00:00Z"
        };
        var unknown = new QuotaWindow { Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD" };
        var legacy = new QuotaWindow
        {
            Key = "api_credits", Label = "API credits", Kind = "balance", Unit = "USD",
            Used = null, Limit = 200, Remaining = 0, ResetAt = "2027-01-01T00:00:00Z"
        };
        var estimatedDetail = Formatting.ApiCreditsDetail(estimated, now);
        var exhaustedDetail = Formatting.ApiCreditsDetail(exhausted, now);
        var unknownDetail = Formatting.ApiCreditsDetail(unknown, now);
        report.Checks["api_credits_estimate_exhausted_unknown"] =
            Formatting.ApiCreditsValue(estimated) == "$159.74 of $200.00 left"
            && estimatedDetail.Contains("Estimate", StringComparison.Ordinal)
            && Formatting.ApiCreditsValue(exhausted) == "Exhausted"
            && !exhaustedDetail.Contains("$0", StringComparison.Ordinal)
            && !exhaustedDetail.Contains("Estimate", StringComparison.Ordinal)
            && Formatting.ApiCreditsValue(unknown) == "Unavailable"
            && Formatting.ApiCreditsValue(legacy) == "$0.00 of $200.00 left";
        Console.WriteLine($"windows api credits estimated: {Formatting.ApiCreditsValue(estimated)} || {estimatedDetail}");
        Console.WriteLine($"windows api credits exhausted: {Formatting.ApiCreditsValue(exhausted)} || {exhaustedDetail}");
        Console.WriteLine($"windows api credits unknown: {Formatting.ApiCreditsValue(unknown)} || {unknownDetail}");
        Console.WriteLine($"windows api credits legacy exhausted form: {Formatting.ApiCreditsValue(legacy)}");
    }

    internal static void AntigravityHomeParityChecks(CheckReport report)
    {
        var account = new DashboardAccount { Provider = "antigravity", Status = "ok" };
        var weekly = new QuotaWindow { Key = "cli-gemini-weekly", UsedPercent = 0 };
        var extra = new QuotaWindow { Key = "cli-argon-5h", Label = "Argon 5-hour", UsedPercent = 8 };
        account.Windows.AddRange([extra, weekly]);
        var columns = MainWindow.Columns("antigravity", [account]);
        report.Checks["antigravity_partial_reading_keeps_home_column_order"] = columns.Select(c => c.Key).SequenceEqual(
            new[] { "cli-gemini-5h", "cli-gemini-weekly", "cli-3p-5h", "cli-3p-weekly", extra.Key });
        report.Checks["antigravity_canonical_columns_use_home_short_captions"] = columns.Take(4).Select(c => c.Caption).SequenceEqual(
            new[] { "T3 Gemini 5hr", "T3 Gemini wk", "T3 Claude GPT 5hr", "T3 Claude GPT wk" });

        account.Windows = [weekly];
        report.Checks["antigravity_live_t3_reading_explains_missing_extra_pool"] =
            MainWindow.AntigravityMissingLabel(account, extra.Key) == "Not reported";
        weekly.Status = "cached";
        report.Checks["antigravity_cached_t3_reading_cannot_explain_missing_extra_pool"] =
            MainWindow.AntigravityMissingLabel(account, extra.Key) == "Unavailable";
        weekly.Status = null;
        weekly.Cached = true;
        report.Checks["antigravity_cached_flag_cannot_explain_missing_extra_pool"] =
            MainWindow.AntigravityMissingLabel(account, extra.Key) == "Unavailable";
        account.Windows = [new() { Key = "gemini-weekly", UsedPercent = 29 }];
        report.Checks["antigravity_missing_canonical_t3_cells_read_unavailable"] =
            MainWindow.AntigravityMissingLabel(account, "cli-3p-5h") == "Unavailable"
            && MainWindow.AntigravityMissingLabel(account, "cli-gemini-5h") == "Unavailable"
            && MainWindow.AntigravityMissingLabel(account, "cli-gemini-weekly") == "Unavailable";
        report.Checks["antigravity_app_reading_cannot_explain_missing_extra_pool"] =
            MainWindow.AntigravityMissingLabel(account, extra.Key) == "Unavailable";
        var unlimited = new DashboardAccount { Id = "agy-unlimited", Provider = "antigravity", Status = "ok", QuotaMethod = "agy-usage" };
        unlimited.Windows.AddRange([
            new QuotaWindow { Key = "gemini-5h", Label = "Gemini Models · 5-hour", UsedPercent = 5, WindowMinutes = 300, Unlimited = true },
            new QuotaWindow { Key = "gemini-weekly", Label = "Gemini Models · Weekly", UsedPercent = 32, WindowMinutes = 10080 },
        ]);
        var limited = new DashboardAccount { Id = "agy-limited", Provider = "antigravity", Status = "ok", QuotaMethod = "agy-usage" };
        limited.Windows.AddRange([
            new QuotaWindow { Key = "gemini-5h", Label = "Gemini Models · 5-hour", UsedPercent = 5, WindowMinutes = 300 },
            new QuotaWindow { Key = "gemini-weekly", Label = "Gemini Models · Weekly", UsedPercent = 32, WindowMinutes = 10080 },
        ]);
        report.Checks["antigravity_unlimited_pool_is_not_a_tray_meter"] =
            MainWindow.Columns("antigravity", [unlimited]).Select(column => column.Key).SequenceEqual(new[] { "gemini-weekly" })
            && MainWindow.Meters(unlimited).Select(window => window.Key).SequenceEqual(new[] { "gemini-weekly" })
            && Formatting.VisibleWindows(unlimited).Any(window => window.Key == "gemini-5h")
            && MainWindow.Columns("antigravity", [limited]).Select(column => column.Key)
                .SequenceEqual(new[] { "gemini-5h", "gemini-weekly" })
            && MainWindow.Meters(limited).First(window => window.Key == "gemini-5h").DisplayPercent == 5;
        var noQuotaMarked = new DashboardAccount { Id = "agy-no-quota", Provider = "antigravity", Status = "no_quota", QuotaMethod = "agy-usage" };
        var failedMarked = new DashboardAccount { Id = "agy-failed-lone", Provider = "antigravity", Status = "error", QuotaMethod = "agy-usage" };
        report.Checks["antigravity_failed_lone_marked_row_gets_canonical_columns"] =
            MainWindow.Columns("antigravity", [failedMarked]).Select(column => column.Key)
                .SequenceEqual(new[] { "gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly" });
        report.Checks["antigravity_no_quota_lone_marked_row_has_no_columns"] =
            MainWindow.Columns("antigravity", [noQuotaMarked]).Count == 0;
        var banked = new DashboardAccount { Id = "agy-banked", Provider = "antigravity", Status = "ok", QuotaMethod = "agy-usage" };
        banked.Windows.AddRange([
            new QuotaWindow { Key = "gemini-weekly", Label = "Gemini Models · Weekly", UsedPercent = 32, WindowMinutes = 10080 },
            new QuotaWindow { Key = "banked_resets", Label = "Weekly reset", Kind = "balance", Unit = "resets", Remaining = 2, Clears = ["gemini-weekly"] },
            new QuotaWindow { Key = "banked_resets_2", Label = "Banked reset", Kind = "balance", Unit = "resets", Remaining = 1 },
        ]);
        report.Checks["antigravity_banked_resets_are_amounts_the_tray_shows"] =
            Formatting.VisibleWindows(banked).Count(window => window.Key.StartsWith("banked_resets", StringComparison.Ordinal)) == 2
            && !MainWindow.Meters(banked).Any(window => window.Key.StartsWith("banked_resets", StringComparison.Ordinal))
            && MainWindow.CountWordsOf(banked, banked.Windows[1])?.Value == "2 resets left"
            && MainWindow.CountWordsOf(banked, banked.Windows[2])?.Value == "1 reset left";
    }

    private sealed record TrayTable(string Now, TrayWords TrayWords, Dictionary<string, DashboardAccount> Rows, AntigravityCase[] Antigravity, UsageCase[] Usage);
    private sealed record TrayWords(Dictionary<string, Dictionary<string, string>> Amounts, Dictionary<string, string> SignInLine)
    {
        public string Own(string home) => string.Join(" · ", home.Split(" · ").Select(part => Amounts["windows"].GetValueOrDefault(part, part)));
    }
    private sealed record AntigravityCase(string Name, string[] Rows, string[][] Columns, Dictionary<string, string[]> Cells);
    private sealed record UsageCase(string Name, string? Note, ShownWindow[]? Row, ShownWindow[] Meters, ShownWindow[] Amounts);
    private sealed record ShownWindow(string Key, string Text, bool UnlimitedBeside, bool ResetBeside, bool EstimateBeside, string[]? Numbers = null, bool? OffBeside = null, string? Amount = null);

    private static void SharedTrayTableChecks(CheckReport report)
    {
        using var stream = typeof(FixtureRender).Assembly.GetManifestResourceStream("CCSBar.Fixtures.tray-shared-rows.json")
            ?? throw new InvalidOperationException("Shared tray table missing.");
        var table = JsonSerializer.Deserialize<TrayTable>(stream, Formatting.Json) ?? throw new InvalidOperationException("Shared tray table unreadable.");
        var savedNow = Formatting.Now;
        var now = DateTimeOffset.Parse(table.Now, System.Globalization.CultureInfo.InvariantCulture);
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
        try
        {
            Formatting.Now = () => now;
            window.UseFixtureConnection();
            foreach (var entry in table.Antigravity) AntigravityTableCase(report, window, table, entry);
            foreach (var entry in table.Usage) UsageTableCase(report, window, table, entry);
            var cachedMoney = new DashboardAccount
            {
                Id = "cursor:cached-money", Provider = "cursor", Status = "ok",
                Windows = new List<QuotaWindow>
                {
                    new() { Key = "onDemand", Label = "On-demand usage", Kind = "extra_usage", Used = 12.34,
                        Unit = "USD", Unlimited = true, Enabled = true, Status = "cached", SampledAt = "2026-09-01T12:00:00Z" },
                },
            };
            window.ApplyDashboardSample(new AccountDashboard { Accounts = { cachedMoney } });
            var cachedControls = Walk(window.ContentPanel).ToArray();
            var amountBlock = cachedControls.OfType<System.Windows.Controls.TextBlock>()
                .FirstOrDefault(block => block.Uid == "row-money:" + cachedMoney.Id + "|onDemand");
            var linePanel = amountBlock?.Parent as System.Windows.FrameworkElement;
            var tipContent = (linePanel?.ToolTip as System.Windows.Controls.ToolTip)?.Content as System.Windows.Controls.TextBlock;
            report.Checks["shared_table: cached money tooltip names its cached sample"] =
                tipContent is not null && tipContent.Text.Contains("Cached", StringComparison.Ordinal);
        }
        finally { Formatting.Now = savedNow; window.AllowClose = true; window.Close(); }
    }

    private static void SameAsTable(CheckReport report, string name, IEnumerable<string> shown, IEnumerable<string> expected)
    {
        string has = string.Join(" | ", shown), wants = string.Join(" | ", expected);
        report.Checks["shared_table: " + name] = has == wants;
        if (has != wants) report.Notes["shared_table: " + name] = $"shows [{has}], the table says [{wants}]";
    }

    private static string MeterText(Meter meter) => meter.Target is double used ? Formatting.Percent(used) : meter.ValueShown;

    private static bool IsStateWord(string text) => text is "Unlimited" or "Disabled";

    private static string HoverText(Meter meter) => ((meter.ToolTip as System.Windows.Controls.ToolTip)?.Content as System.Windows.Controls.TextBlock)?.Text ?? "";

    private static string UidText(IEnumerable<System.Windows.FrameworkElement> controls, string uid) =>
        controls.OfType<System.Windows.Controls.TextBlock>().FirstOrDefault(block => block.Uid == uid)?.Text ?? "";

    private static string? CutCaptionWithoutItsWords(IEnumerable<System.Windows.FrameworkElement> controls, MainWindow.Column column)
    {
        var block = controls.OfType<System.Windows.Controls.TextBlock>().FirstOrDefault(candidate => candidate.Uid == "agy-caption:" + column.Key);
        if (block is null) return column.Key + " is not drawn";
        if (block.TextTrimming == System.Windows.TextTrimming.None) return null;
        var tip = (block.ToolTip as System.Windows.Controls.ToolTip)?.Content as System.Windows.Controls.TextBlock;
        return tip?.Text == block.Text ? null : column.Key + " is cut and its whole caption is not readable";
    }

    private static void AntigravityTableCase(CheckReport report, MainWindow window, TrayTable table, AntigravityCase entry)
    {
        var accounts = entry.Rows.Select(name => table.Rows[name]).ToArray();
        var sample = new AccountDashboard();
        sample.Accounts.AddRange(accounts);
        window.ApplyDashboardSample(sample);
        var controls = Walk(window.ContentPanel).ToArray();
        var columns = MainWindow.Columns("antigravity", accounts);
        SameAsTable(report, entry.Name + " columns", columns.Select(column => column.Key + "=" + column.Caption), entry.Columns.Select(column => column[0] + "=" + column[1]));
        SameAsTable(report, entry.Name + " captions a cut shows whole",
            columns.Select(column => CutCaptionWithoutItsWords(controls, column)).OfType<string>(), []);
        var meters = controls.OfType<Meter>().Where(meter => meter.Kind == MeterKind.Compact).ToDictionary(meter => meter.Key, MeterText);
        foreach (var name in entry.Rows)
        {
            var account = table.Rows[name];
            if (account.Status == "needs_sign_in")
                SameAsTable(report, entry.Name + " sign-in line of " + name, [UidText(controls, "sign-in:" + account.Id)], [table.TrayWords.SignInLine["windows"]]);
            else
                SameAsTable(report, entry.Name + " cells of " + name,
                    columns.Select(column => meters.GetValueOrDefault(account.Id + "|" + column.Key, "")), entry.Cells[name]);
        }
    }

    private static bool NamesAnAmount(string part) =>
        part.StartsWith("Limit ", StringComparison.Ordinal)
        || (part.Length > 0 && (part[0] == '$' || char.IsAsciiDigit(part[0]))
            && (part.Contains(" of ", StringComparison.Ordinal)
                || new[] { " left", " used", " spent" }.Any(end => part.EndsWith(end, StringComparison.Ordinal))));

    private static void UsageTableCase(CheckReport report, MainWindow window, TrayTable table, UsageCase entry)
    {
        var account = table.Rows[entry.Name];
        window.ApplyDashboardSample(new AccountDashboard { Accounts = { account } });
        var closed = Walk(window.ContentPanel).ToArray();
        if (entry.Row is not null)
        {
            var row = closed.OfType<Meter>().Where(meter => meter.Kind == MeterKind.Labeled).Select(meter => (meter.Key, Text: MeterText(meter)))
                .Concat(closed.OfType<System.Windows.Controls.TextBlock>().Where(block => block.Uid.StartsWith("row-money:", StringComparison.Ordinal))
                    .Select(block => (Key: block.Uid["row-money:".Length..], block.Text)));
            SameAsTable(report, entry.Name + " row", row.Select(shown => shown.Key + "=" + shown.Text),
                entry.Row.Select(shown => account.Id + "|" + shown.Key + "=" + table.TrayWords.Own(shown.Text)));
            SameAsTable(report, entry.Name + " hover",
                closed.OfType<Meter>().Where(meter => meter.Kind == MeterKind.Labeled).SelectMany(meter => HoverText(meter).Split(" · ").Where(IsStateWord).Select(word => meter.Key + "=" + word)),
                entry.Row.Where(shown => IsStateWord(shown.Text)).Select(shown => account.Id + "|" + shown.Key + "=" + shown.Text));
            SameAsTable(report, entry.Name + " note", [UidText(closed, "row-note:" + account.Id)], [entry.Note ?? ""]);
        }
        var toggled = entry.Row is null ? account.Id : "prov:" + account.Provider;
        window.ToggleDetailsForCheck(toggled);
        var open = Walk(window.ContentPanel).ToArray();
        window.ToggleDetailsForCheck(toggled);
        SameAsTable(report, entry.Name + " details meters",
            open.OfType<Meter>().Where(meter => meter.Kind == MeterKind.Detail).Select(meter => meter.Key + "=" + MeterText(meter)).Order(StringComparer.Ordinal),
            entry.Meters.Select(shown => "detail:" + account.Id + "|" + shown.Key + "=" + shown.Text).Order(StringComparer.Ordinal));
        foreach (var shown in entry.Meters)
        {
            var meter = open.OfType<Meter>().FirstOrDefault(candidate => candidate.Kind == MeterKind.Detail && candidate.Key == "detail:" + account.Id + "|" + shown.Key);
            SameAsTable(report, entry.Name + " meter amount " + shown.Key, [meter?.AmountShown ?? "meter missing"], [shown.Amount ?? ""]);
        }
        SameAsTable(report, entry.Name + " details amounts",
            open.OfType<System.Windows.Controls.TextBlock>().Where(block => block.Uid.StartsWith("amount:", StringComparison.Ordinal))
                .Select(block => block.Uid + "=" + block.Text).Order(StringComparer.Ordinal),
            entry.Amounts.Select(shown => "amount:" + account.Id + "|" + shown.Key + "=" + table.TrayWords.Own(shown.Text)).Order(StringComparer.Ordinal));
        foreach (var shown in entry.Amounts)
        {
            var sub = UidText(open, "amount-sub:" + account.Id + "|" + shown.Key);
            var beside = sub.Split(" · ");
            SameAsTable(report, entry.Name + " beside " + shown.Key,
                [beside.Contains("Unlimited").ToString(), (!shown.ResetBeside || beside.Any(part => part.StartsWith("Resets ", StringComparison.Ordinal))).ToString()],
                [shown.UnlimitedBeside.ToString(), true.ToString()]);
            SameAsTable(report, entry.Name + " numbers beside " + shown.Key,
                beside.Where(NamesAnAmount), (shown.Numbers ?? []).Select(table.TrayWords.Own));
            SameAsTable(report, entry.Name + " off beside " + shown.Key,
                [beside.Contains("Disabled").ToString()], [(shown.OffBeside == true).ToString()]);
            SameAsTable(report, entry.Name + " estimate " + shown.Key,
                [beside.Contains("Estimate").ToString()], [shown.EstimateBeside.ToString()]);
            SameAsTable(report, entry.Name + " cached mark " + shown.Key,
                [beside.Any(part => part == "Cached").ToString()],
                [(account.Windows.First(candidate => candidate.Key == shown.Key).Status == "cached").ToString()]);
            if (shown.Key == "api_credits")
                Console.WriteLine($"windows tray {entry.Name} api_credits: {UidText(open, "amount:" + account.Id + "|" + shown.Key)} || {sub}");
        }
    }

    private static double NumberWordsScale(int power)
    {
        var value = 1.0;
        for (var step = 0; step < Math.Abs(power); step++)
        {
            if (power > 0) value *= 10; else value /= 10;
        }
        return value;
    }

    private static List<double> NumberWordsNumbers()
    {
        ulong seed = 0x5eed_2024_1224;
        ulong Next()
        {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            return seed;
        }
        var numbers = new List<double>
        {
            0, -0.0, 1e-7, 5e-5, -0.005, 0.005, 0.015, 0.125, 1.005, 2.675, 8.345, 1.045, 0.575,
            999.995, 999.999, 1000.005, 9999.995, 999_999.995, 1_000_000.005, 999_994_999.0,
            999_995_000.0, 1e15, -1e15, 1e-22, 1,
        };
        for (var step = 0; step < 40_000; step++)
        {
            numbers.Add(Next() % 2_000_000 / 1000.0);
            var power = (int)(Next() % 16) - 3;
            numbers.Add(Next() % 1_000_000 / 1000.0 * NumberWordsScale(power));
            numbers.Add(-(double)(Next() % 1_000_000) / 1000.0);
        }
        return numbers;
    }

    private static void CallSiteChecks(CheckReport report)
    {
        var packs = new QuotaWindow { Remaining = 7, Used = 5, Limit = 10, Unit = "credits", Kind = "balance", Label = "Credit pack 1" };
        var dollars = new QuotaWindow { Remaining = 12.5, Used = 5, Limit = 10, Unit = "USD", Kind = "balance", Label = "Credit pack 1" };
        report.Checks["pack_button_names_one_pack_and_two"] =
            MainWindow.PackButtonWords(1, 1) == "1 pack \u00b7 1 with credit" && MainWindow.PackButtonWords(2, 1) == "2 packs \u00b7 1 with credit";
        report.Checks["pack_amounts_ask_the_writer_that_knows_dollars"] =
            string.Join(" \u00b7 ", MainWindow.PackAmountWords(packs)) == "Used 5 credits \u00b7 Limit 10 credits \u00b7 Remaining 7 credits"
            && string.Join(" \u00b7 ", MainWindow.PackAmountWords(dollars)) == "Used $5.00 \u00b7 Limit $10.00 \u00b7 Remaining $12.50";
        var meter = new Meter("count-up-check", MeterKind.Compact);
        meter.Update(new MeterSpec(42.5, "", Label: "Weekly"), animate: false);
        meter.Shown = 17;
        var mid = meter.ValueShown;
        meter.Shown = 42.5;
        var last = meter.ValueShown;
        report.Checks["meter_counts_up_with_the_target_s_width"] = mid == "17.0%" && last == "42.5%" && last == Formatting.Percent(42.5);
        if (!report.Checks["meter_counts_up_with_the_target_s_width"])
            report.Notes["meter_counts_up_with_the_target_s_width"] = $"mid {mid}, last {last}, Home {Formatting.Percent(42.5)}";
        Console.WriteLine($"windows meter count-up to {Formatting.Percent(42.5)}: {mid} ... {last}");
    }

    private static void CountUpCheck(CheckReport report)
    {
        var wrong = new List<string>();
        foreach (var target in new[] { 42.0, 42.5, 12.345, 100.0 })
        {
            var last = Formatting.Percent(target);
            var places = Formatting.Places(last);
            var frames = Enumerable.Range(0, 21).Select(step => Formatting.Counting(target * step / 20, target)).ToList();
            foreach (var frame in frames.Where(frame => Formatting.Places(frame) != places).Take(2))
                wrong.Add($"to {last}: {frame} keeps {Formatting.Places(frame)} of {places} places");
            if (frames[^1] != last) wrong.Add($"to {last}: the last frame is {frames[^1]}");
            Console.WriteLine($"windows count-up to {last}: {string.Join(" ", frames.Take(4))} ... {frames[^1]}");
        }
        if (Formatting.Counting(17, 42.5) != "17.0%" || Formatting.Counting(34, 42.5) != "34.0%"
            || Formatting.Counting(3.7, 12.345) != "3.70%" || Formatting.Counting(17, 42) != "17%")
            wrong.Add($"kept zeros: {Formatting.Counting(17, 42.5)} {Formatting.Counting(34, 42.5)} {Formatting.Counting(3.7, 12.345)} {Formatting.Counting(17, 42)}");
        var two = Enumerable.Range(1, 4).Select(step => Formatting.Counting(12.345 * step / 4, 12.345)).ToList();
        if (two.Any(frame => Formatting.Places(frame) != 2)) wrong.Add($"a target with two decimals: {string.Join(" ", two)}");
        report.Checks["count_up_keeps_the_target_s_precision"] = wrong.Count == 0;
        if (wrong.Count > 0) report.Notes["count_up_keeps_the_target_s_precision"] = string.Join("; ", wrong.Take(4));
    }

    private static void NumberWordsCheck(CheckReport report)
    {
        using var stream = typeof(FixtureRender).Assembly.GetManifestResourceStream("CCSBar.Fixtures.tray-number-words.txt");
        if (stream is null)
        {
            report.Checks["number_writers_are_home_s"] = false;
            report.Notes["number_writers_are_home_s"] = "tests/fixtures/tray-number-words.txt is not in the build";
            return;
        }
        var writers = new[] { "usd", "compact", "decimal2", "counted", "packs", "percent" };
        var said = 0;
        var home = new Dictionary<string, ulong>();
        var samples = new List<(int Index, string[] Words)>();
        using (var reader = new StreamReader(stream))
        {
            while (reader.ReadLine() is { } line)
            {
                var parts = line.Split('\t');
                if (parts.Length == 8 && parts[0] == "sample" && int.TryParse(parts[1], out var index))
                {
                    samples.Add((index, parts[2..]));
                    continue;
                }
                var pair = line.Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
                if (pair.Length == 2 && pair[0] == "numbers" && int.TryParse(pair[1], out var count)) said = count;
                else if (pair.Length == 2 && ulong.TryParse(pair[1], System.Globalization.NumberStyles.HexNumber, System.Globalization.CultureInfo.InvariantCulture, out var hash)) home[pair[0]] = hash;
            }
        }
        var words = NumberWordsNumbers().Select(value => new[]
        {
            Formatting.UsdAmount(value), Formatting.Compact(value), Formatting.Decimal2(value),
            Formatting.Amount(value, "credits"), Formatting.Amount(value, "packs"), Formatting.Percent(value),
        }).ToList();
        var differ = new List<string>();
        for (var column = 0; column < writers.Length; column++)
        {
            var hash = 0xcbf29ce484222325UL;
            foreach (var line in words)
            {
                foreach (var item in System.Text.Encoding.UTF8.GetBytes(line[column] + "\u001f"))
                {
                    hash ^= item;
                    hash *= 0x100000001b3UL;
                }
            }
            if (!home.TryGetValue(writers[column], out var wanted) || wanted != hash) differ.Add(writers[column]);
        }
        foreach (var (index, want) in samples.Where(sample => sample.Index < words.Count))
        {
            for (var column = 0; column < writers.Length; column++)
            {
                if (words[index][column] != want[column]) differ.Add($"#{index} {writers[column]}: tray {words[index][column]} | Home {want[column]}");
            }
        }
        Console.WriteLine($"windows number words: {words.Count} numbers against Home's {said}; differ: {(differ.Count == 0 ? "none" : string.Join(", ", differ.Take(6)))}");
        report.Checks["number_writers_are_home_s"] = said == words.Count && differ.Count == 0;
        if (said != words.Count || differ.Count > 0)
            report.Notes["number_writers_are_home_s"] = $"Home's words for {said} numbers, dollars, compact, counted, packs and percent: {string.Join("; ", differ.Take(6))}";
    }

    private static void CompactListCheck(CheckReport report)
    {
        using var stream = typeof(FixtureRender).Assembly.GetManifestResourceStream("CCSBar.Fixtures.tray-compact-numbers.txt");
        if (stream is null)
        {
            report.Checks["compact_list_is_home_s_words"] = false;
            report.Notes["compact_list_is_home_s_words"] = "tests/fixtures/tray-compact-numbers.txt is not in the build";
            return;
        }
        using var reader = new StreamReader(stream);
        var culture = System.Globalization.CultureInfo.InvariantCulture;
        var counted = 0;
        var different = 0;
        var first = new List<string>();
        while (reader.ReadLine() is { } line)
        {
            var parts = line.Split('\t', 2);
            if (parts.Length != 2 || !double.TryParse(parts[0], System.Globalization.NumberStyles.Float, culture, out var number)) continue;
            counted++;
            var mine = Formatting.Compact(number);
            if (mine == parts[1]) continue;
            different++;
            if (first.Count < 8) first.Add($"{parts[0]}: shows {mine}, Home says {parts[1]}");
        }
        Console.WriteLine($"windows compact list: {counted} counted, {different} different");
        report.Checks["compact_list_is_home_s_words"] = counted >= 1000 && different == 0;
        if (counted < 1000 || different > 0) report.Notes["compact_list_is_home_s_words"] = $"{different} of {counted} differ: {string.Join("; ", first)}";
    }

    private static AccountDashboard AgyExtraPoolsFixture()
    {
        using var stream = typeof(FixtureRender).Assembly.GetManifestResourceStream("CCSBar.Fixtures.agy-extra-pools.json") ?? throw new InvalidOperationException("Fixture missing.");
        return JsonSerializer.Deserialize<AccountDashboard>(stream, Formatting.Json) ?? throw new InvalidOperationException("Fixture unreadable.");
    }

    internal static AccountDashboard MixedAgyExtraPoolsFixture()
    {
        var sample = AgyExtraPoolsFixture();
        var marked = sample.Accounts[0];
        var legacy = sample.Accounts[1];
        marked.Windows.AddRange([
            new() { Key = "cli-per-widget-weekly", Label = "Widget model family · Weekly", UsedPercent = 92.75, WindowMinutes = 10080 },
            new() { Key = "seven_day_custom", Label = "Custom model family · Weekly", UsedPercent = 81.24, WindowMinutes = 10080 },
        ]);
        foreach (var key in new[] { "gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly" })
            legacy.Windows.Add(new() { Key = "cli-" + key, Label = key, UsedPercent = 63 });
        legacy.Windows.AddRange([
            new() { Key = "cli-legacy-first", Label = "Legacy Jade · Weekly", UsedPercent = 72 },
            new() { Key = "cli-legacy-second", Label = "Legacy Ruby · Weekly", UsedPercent = 82 },
            new() { Key = "cli-per-widget-weekly", Label = "Legacy Widgets · Weekly", UsedPercent = 98 },
        ]);
        sample.Accounts.Reverse();
        return sample;
    }

    private static void AntigravityServiceChecks(CheckReport report)
    {
        const string cli = "In T3 (Antigravity CLI)";
        var keys = new[] { "gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly" };
        var cliKeys = keys.Select(key => "cli-" + key).ToArray();
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
        try
        {
            window.UseFixtureConnection();
            foreach (var scenario in new[] { "cli_only_rows", "cli_unavailable", "legacy_app_only" })
            {
                var legacy = scenario == "legacy_app_only";
                var unavailable = scenario == "cli_unavailable";
                var account = new DashboardAccount { Id = "fixture", Provider = "antigravity", Status = "ok" };
                for (var i = 0; i < keys.Length; i++)
                    account.Windows.Add(new() { Key = keys[i], Label = legacy ? keys[i] : $"{keys[i]} · In the Antigravity app", UsedPercent = 60 + i });
                if (!legacy)
                    for (var i = 0; i < cliKeys.Length; i++)
                        account.Windows.Add(new()
                        {
                            Key = cliKeys[i], Label = $"{keys[i]} · {cli}",
                            Status = unavailable ? "unavailable" : null, UsedPercent = unavailable ? null : 20 + i,
                        });

                window.ApplyDashboardSample(new AccountDashboard { Accounts = { account } });
                var section = FixtureRender.FindUid(window.ContentPanel, "section:antigravity");
                if (section is System.Windows.FrameworkElement element)
                {
                    element.Measure(new System.Windows.Size(730, double.PositiveInfinity));
                    element.Arrange(new System.Windows.Rect(0, 0, 730, element.DesiredSize.Height));
                }
                var controls = Walk(window.ContentPanel).ToArray();
                var meters = controls.OfType<Meter>().Where(meter => meter.Kind == MeterKind.Compact).ToArray();
                window.ToggleDetailsForCheck(account.Id);
                var details = Walk(window.ContentPanel).OfType<Meter>().Where(meter => meter.Kind == MeterKind.Detail).ToArray();
                var detailText = Walk(window.ContentPanel).OfType<System.Windows.Controls.TextBlock>().Select(block => block.Text).ToArray();
                window.ToggleDetailsForCheck(account.Id);
                var legacyOnly = legacy
                    && MainWindow.Columns("antigravity", [account]).Count == 0
                    && !controls.OfType<System.Windows.Controls.TextBlock>().Any(block => block.Text == cli)
                    && meters.Length == 0 && details.Length == 0 && detailText.Contains("Unavailable");
                report.Checks["antigravity_" + scenario] = !window.IsStale
                    && !detailText.Any(label => label.Contains("In the Antigravity app", StringComparison.Ordinal))
                    && (legacy ? legacyOnly
                        : controls.OfType<System.Windows.Controls.TextBlock>().Any(block => block.Text == cli)
                            && meters.Select(meter => meter.Key).SequenceEqual(cliKeys.Select(key => "fixture|" + key))
                            && meters.All(meter => !meter.ValueClipped)
                            && details.Select(meter => meter.Key).SequenceEqual(cliKeys.Select(key => "detail:fixture|" + key))
                            && (unavailable
                                ? meters.Concat(details).All(meter => meter is { Target: null, DrawnUnavailable: true, ValueShown: "Unavailable" })
                                : meters.Select(meter => meter.Target).SequenceEqual(new double?[] { 20, 21, 22, 23 })));
            }

            var agy = JsonSerializer.Deserialize<AccountDashboard>("""
                {"accounts":[{"id":"agy-full","provider":"antigravity","status":"ok","quotaMethod":"agy-usage","windows":[
                  {"key":"gemini-5h","label":"Gemini Models · 5-hour","kind":"rate_limit","usedPercent":21,"windowMinutes":300},
                  {"key":"gemini-weekly","label":"Gemini Models · Weekly","kind":"rate_limit","usedPercent":32,"windowMinutes":10080},
                  {"key":"3p-5h","label":"Claude and GPT models · 5-hour","kind":"rate_limit","usedPercent":43,"windowMinutes":300},
                  {"key":"3p-weekly","label":"Claude and GPT models · Weekly","kind":"rate_limit","usedPercent":54,"windowMinutes":10080}]},
                  {"id":"agy-weekly","provider":"antigravity","status":"ok","quotaMethod":"agy-usage","windows":[
                  {"key":"gemini-weekly","label":"Gemini Models · Weekly","kind":"rate_limit","usedPercent":32,"windowMinutes":10080}]}]}
                """, Formatting.Json)!;
            window.ApplyDashboardSample(agy);
            var agySection = FixtureRender.FindUid(window.ContentPanel, "section:antigravity");
            var agyMeters = agySection is null ? Array.Empty<Meter>() : Walk(agySection).OfType<Meter>()
                .Where(meter => meter.Kind == MeterKind.Compact && meter.Target.HasValue).ToArray();
            var agyColumns = MainWindow.Columns("antigravity", agy.Accounts.ToArray());
            report.Checks["antigravity_agy_full_and_weekly_only_rows"] =
                agyColumns.Select(column => column.Caption).SequenceEqual(new[] { "Gemini 5hr", "Gemini wk", "Claude GPT 5hr", "Claude GPT wk" })
                && agyMeters.Where(meter => meter.Key.StartsWith("agy-full|", StringComparison.Ordinal)).Select(meter => meter.Target)
                    .SequenceEqual(new double?[] { 21, 32, 43, 54 })
                && agyMeters.Where(meter => meter.Key.StartsWith("agy-weekly|", StringComparison.Ordinal)).Select(meter => meter.Target)
                    .SequenceEqual(new double?[] { 32 });

            const string extraKey = "gemini-argon-wtu-weekly";
            var extraFixture = AgyExtraPoolsFixture();
            var markedExtra = extraFixture.Accounts.First(account => account.QuotaMethod == "agy-usage");
            var unmarkedExtra = extraFixture.Accounts.First(account => account.QuotaMethod is null);
            var markedColumns = MainWindow.Columns("antigravity", [markedExtra]);
            window.ApplyDashboardSample(new AccountDashboard { Accounts = { markedExtra } });
            var extraMeter = Walk(window.ContentPanel).OfType<Meter>()
                .FirstOrDefault(meter => meter.Key == markedExtra.Id + "|" + extraKey);
            var unmarkedColumns = MainWindow.Columns("antigravity", [unmarkedExtra]);
            report.Checks["antigravity_agy_extra_pool_columns_follow_snapshot"] =
                markedColumns.Select(column => column.Key).SequenceEqual(keys.Append(extraKey))
                && markedColumns.Last().Caption == "Gemini 4 Argon · Weekly"
                && unmarkedColumns.Count == 0;
            report.Checks["antigravity_agy_extra_pool_unknown_reading_stays_unavailable"] =
                extraMeter is { Target: null, DrawnUnavailable: true, ValueShown: "Unavailable", ResetShown: "" };
            var failedMarked = new DashboardAccount { Id = "agy-failed-extra", Provider = "antigravity", Status = "error", QuotaMethod = "agy-usage" };
            window.ApplyDashboardSample(new AccountDashboard { Accounts = { markedExtra, failedMarked } });
            var failedExtraTip = Walk(window.ContentPanel).OfType<Meter>()
                .FirstOrDefault(meter => meter.Key == failedMarked.Id + "|" + extraKey)?.ToolTip as System.Windows.Controls.ToolTip;
            report.Checks["antigravity_agy_failed_row_extra_pool_tip_names_the_pool"] =
                (failedExtraTip?.Content as System.Windows.Controls.TextBlock)?.Text == "Gemini 4 Argon · Weekly";

            var mixedExtras = MixedAgyExtraPoolsFixture();
            var legacyWithExtras = mixedExtras.Accounts[0];
            var markedWithExtras = mixedExtras.Accounts[1];
            window.ApplyDashboardSample(mixedExtras);
            var mixedColumns = MainWindow.Columns("antigravity", mixedExtras.Accounts.ToArray());
            var mixedMeters = Walk(window.ContentPanel).OfType<Meter>().Where(meter => meter.Kind == MeterKind.Compact).ToArray();
            report.Checks["antigravity_mixed_legacy_row_keeps_its_own_cli_columns_without_a_cap"] =
                mixedColumns.Select(column => column.Key).SequenceEqual(keys.Concat(
                    new[] { extraKey, "cli-per-widget-weekly", "seven_day_custom", "cli-legacy-first", "cli-legacy-second" }))
                && mixedMeters.Where(meter => meter.Key.StartsWith(legacyWithExtras.Id + "|", StringComparison.Ordinal))
                    .Select(meter => meter.Key).SequenceEqual(keys.Concat(new[] { "cli-per-widget-weekly", "cli-legacy-first", "cli-legacy-second" })
                        .Select(key => legacyWithExtras.Id + "|" + key))
                && MainWindow.Columns("antigravity", [legacyWithExtras]).Select(column => column.Key)
                    .SequenceEqual(cliKeys.Concat(new[] { "cli-legacy-first", "cli-legacy-second", "cli-per-widget-weekly" }));
            report.Checks["antigravity_mixed_marked_caption_and_reading_win_over_legacy_sample"] =
                mixedColumns.FirstOrDefault(column => column.Key == "cli-per-widget-weekly")?.Caption == "Widget model family · Weekly"
                && mixedMeters.SingleOrDefault(meter => meter.Key == markedWithExtras.Id + "|cli-per-widget-weekly") is { Target: 92.75 }
                && mixedMeters.SingleOrDefault(meter => meter.Key == markedWithExtras.Id + "|" + extraKey) is { Target: null, DrawnUnavailable: true };

            var failedAgy = new DashboardAccount { Id = "agy-failed", Provider = "antigravity", Status = "error", QuotaMethod = "agy-usage" };
            window.ApplyDashboardSample(new AccountDashboard { Accounts = { failedAgy } });
            var failedControls = Walk(window.ContentPanel).ToArray();
            var failedAgyMeters = failedControls.OfType<Meter>().Where(meter => meter.Kind == MeterKind.Compact).ToArray();
            report.Checks["antigravity_agy_failed_first_read_shows_unavailable"] = !window.IsStale
                && failedAgyMeters.Select(meter => meter.Key).SequenceEqual(keys.Select(key => "agy-failed|" + key))
                && failedAgyMeters.All(meter => meter is { Target: null, DrawnUnavailable: true, ValueShown: "Unavailable" });

            var noQuotaMarked = new DashboardAccount { Id = "agy-no-quota", Provider = "antigravity", Status = "no_quota", QuotaMethod = "agy-usage" };
            window.ApplyDashboardSample(new AccountDashboard { Accounts = { agy.Accounts[0], noQuotaMarked } });
            var noQuotaMeters = Walk(window.ContentPanel).OfType<Meter>()
                .Where(meter => meter.Kind == MeterKind.Compact && meter.Key.StartsWith(noQuotaMarked.Id + "|", StringComparison.Ordinal)).ToArray();
            var noQuotaMeta = Walk(window.ContentPanel).OfType<System.Windows.Controls.TextBlock>()
                .FirstOrDefault(block => block.Uid == "account-meta:" + noQuotaMarked.Id);
            var noQuotaMetaText = noQuotaMeta is null ? ""
                : new System.Windows.Documents.TextRange(noQuotaMeta.ContentStart, noQuotaMeta.ContentEnd).Text;
            report.Checks["antigravity_no_quota_marked_row_stays_blank"] = !window.IsStale
                && noQuotaMeters.Length == 0
                && noQuotaMetaText.Contains("No quota", StringComparison.Ordinal)
                && Walk(window.ContentPanel).OfType<Meter>().Any(meter => meter.Kind == MeterKind.Compact
                    && meter.Key == agy.Accounts[0].Id + "|gemini-5h" && meter.Target == 21);

            var failedBesideLive = new DashboardAccount { Id = "agy-failed-beside", Provider = "antigravity", Status = "error", QuotaMethod = "agy-usage" };
            window.ApplyDashboardSample(new AccountDashboard { Accounts = { agy.Accounts[0], failedBesideLive } });
            var failedBesideMeters = Walk(window.ContentPanel).OfType<Meter>()
                .Where(meter => meter.Kind == MeterKind.Compact && meter.Key.StartsWith(failedBesideLive.Id + "|", StringComparison.Ordinal)).ToArray();
            report.Checks["antigravity_failed_marked_row_keeps_unavailable_cells"] = !window.IsStale
                && failedBesideMeters.Length == 4
                && failedBesideMeters.All(meter => meter is { Target: null, DrawnUnavailable: true, ValueShown: "Unavailable" });

            var legacyWeekly = new DashboardAccount { Id = "legacy-weekly", Provider = "antigravity", Status = "ok" };
            legacyWeekly.Windows.Add(new() { Key = "cli-gemini-weekly", Label = "Gemini Models · Weekly", UsedPercent = 63, WindowMinutes = 10080 });
            var mixedAgy = new AccountDashboard { Accounts = { agy.Accounts[1], legacyWeekly } };
            window.ApplyDashboardSample(mixedAgy);
            var mixedWeeklyKeys = MainWindow.Columns("antigravity", mixedAgy.Accounts.ToArray()).Select(column => column.Key)
                .Where(key => key is "gemini-weekly" or "cli-gemini-weekly");
            var mixedReadings = Walk(window.ContentPanel).OfType<Meter>()
                .Where(meter => meter.Kind == MeterKind.Compact && meter.Target.HasValue)
                .Select(meter => (meter.Key, meter.Target));
            report.Checks["antigravity_agy_live_and_legacy_share_the_weekly_column"] = mixedWeeklyKeys.SequenceEqual(new[] { "gemini-weekly" })
                && mixedReadings.SequenceEqual(new (string, double?)[] { ("agy-weekly|gemini-weekly", 32), ("legacy-weekly|gemini-weekly", 63) });

            var retired = JsonSerializer.Deserialize<AccountDashboard>("""
                {"accounts":[{"id":"codex:old","provider":"codex","isActive":true},
                 {"id":"antigravity:old","provider":"antigravity","isActive":true},
                 {"id":"antigravity:other","provider":"antigravity","isActive":false}],
                 "codexAutoSwitch":{"enabled":true},"antigravityAutoSwitch":{"enabled":true}}
                """, Formatting.Json)!;
            window.ApplyDashboardSample(retired);
            window.ToggleDetailsForCheck("codex:old");
            window.ToggleDetailsForCheck("antigravity:old");
            var switching = Walk(window.ContentPanel).ToArray();
            report.Checks["retired_account_switching_ui_is_absent"] = !window.IsStale
                && FixtureRender.FindUid(window.ContentPanel, "row:codex:old") is not null
                && FixtureRender.FindUid(window.ContentPanel, "row:antigravity:old") is not null
                && !switching.Any(element => element is ToggleSwitch
                    || element.Uid is "mutation:activate" or "active-label" or "section-meta" or "slot-ring");
        }
        finally { window.AllowClose = true; window.Close(); }
    }

    private static IEnumerable<System.Windows.FrameworkElement> Walk(System.Windows.DependencyObject parent)
    {
        foreach (var child in System.Windows.LogicalTreeHelper.GetChildren(parent).OfType<System.Windows.FrameworkElement>())
        {
            yield return child;
            foreach (var nested in Walk(child)) yield return nested;
        }
    }

    private static object MutationPayload() => new
    {
        schemaVersion = 1,
        updatedAt = "2026-10-02T12:00:00.000Z",
        accounts = new object[]
        {
            new
            {
                id = "claude:mutation-check", provider = "claude", providerLabel = "Claude", label = "Claude account", email = "claude-mc@example.com",
                plan = "pro", platform = "windows", status = "ok",
                capabilities = new { claudeProfileId = "mutation-check", claudePlatforms = new[] { "mac", "windows" } },
                windows = new object[]
                {
                    new { key = "five_hour", label = "5-hour", usedPercent = 12.5, remainingPercent = 87.5, resetAt = "2026-10-02T17:00:00.000Z", windowMinutes = 300.0, kind = "rate_limit" },
                    new { key = "seven_day", label = "Weekly", usedPercent = 34, remainingPercent = 66, resetAt = "2026-10-09T12:00:00.000Z", windowMinutes = 10080.0, kind = "rate_limit" },
                },
            },
            new
            {
                id = "codex:mutation-check", provider = "codex", providerLabel = "Codex", label = "Codex account", email = "codex-mc@example.com",
                platform = "ubuntu", status = "ok",
                capabilities = new { codexProfile = "mutation-check" },
                windows = new object[] { new { key = "seven_day", label = "Weekly", usedPercent = 40, remainingPercent = 60, resetAt = "2026-10-09T12:00:00.000Z", windowMinutes = 10080.0, kind = "rate_limit" } },
            },
        },
    };

    private static async Task RefreshMutationChecks(CheckReport report)
    {
        var folder = Path.Combine(Path.GetTempPath(), "aac-mutation-check-" + Guid.NewGuid().ToString("N"));
        var store = Path.Combine(folder, "connection.dpapi");
        var real = Path.GetFullPath(SecureStore.StateDirectory).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
        report.Checks["mutation_checks_use_an_isolated_store"] = !Path.GetFullPath(folder).StartsWith(real, StringComparison.OrdinalIgnoreCase);
        if (!report.Checks["mutation_checks_use_an_isolated_store"]) return;
        MainWindow? window = null;
        try
        {
            Directory.CreateDirectory(folder);
            using var fixture = new PairingFixture { DashboardPayload = MutationPayload() };
            SecureStore.Save(new ConnectionSettings { BaseURL = fixture.Origin, Username = "fixture", Password = "fixture-new" }, store);
            window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            window.UseConnectionStoreForCheck(store);
            window.ShowPanel();
            window.ResetRenderPassesForCheck();
            await window.Refresh(true);

            System.Windows.Controls.Button[] Buttons(string uid) => Walk(window!.ContentPanel).OfType<System.Windows.Controls.Button>().Where(button => button.Uid == uid).ToArray();
            var openIcons = Buttons("mutation");
            report.Checks["visible_refresh_reenables_the_mutation_controls"] = window.Dashboard is not null && !window.IsStale
                && openIcons.Length == 2 && openIcons.All(button => button.IsEnabled);
            report.Checks["visible_refresh_stays_one_visual_pass"] = window.RenderPassesForCheck == 1;

            fixture.DashboardMode = "500:down";
            await window.Refresh(true);
            report.Checks["failed_refresh_keeps_the_controls_resting"] = window.IsStale && FixtureRender.FindUid(window.ContentPanel, "stale") is not null
                && Buttons("mutation").All(button => !button.IsEnabled);
            fixture.DashboardMode = "200";
            await window.Refresh(true);
            report.Checks["fresh_read_wakes_the_controls_again"] = !window.IsStale && Buttons("mutation").All(button => button.IsEnabled);

            using var openFixture = new ClaudeOpenFixture();
            openFixture.OpenReplies.Add((200, "{\"opened\":true,\"id\":\"mutation-check\",\"platform\":\"mac\"}"));
            var openStore = Path.Combine(folder, "open", "connection.dpapi");
            SecureStore.Save(new ConnectionSettings { BaseURL = openFixture.Origin, Username = "fixture", Password = "fixture-only" }, openStore);
            var openWindow = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            openWindow.UseConnectionStoreForCheck(openStore);
            await openWindow.ClientForCheck!.Verify(TimeSpan.FromSeconds(10), CancellationToken.None);
            openWindow.ApplyDashboardSample(JsonSerializer.Deserialize<AccountDashboard>(JsonSerializer.Serialize(MutationPayload(), Formatting.Json), Formatting.Json)!);
            var row = FixtureRender.FindUid(openWindow.ContentPanel, "row:claude:mutation-check");
            var slot = row is null ? null : FixtureRender.FindUid(row, "slot");
            var icons = slot is null ? Array.Empty<System.Windows.Controls.Button>() : Walk(slot).OfType<System.Windows.Controls.Button>().Where(button => button.Uid == "mutation").ToArray();
            static System.Windows.Input.MouseButtonEventArgs Press() => new(System.Windows.Input.Mouse.PrimaryDevice, Environment.TickCount, System.Windows.Input.MouseButton.Left) { RoutedEvent = System.Windows.UIElement.MouseLeftButtonDownEvent };
            static System.Windows.Input.MouseButtonEventArgs Release() => new(System.Windows.Input.Mouse.PrimaryDevice, Environment.TickCount, System.Windows.Input.MouseButton.Left) { RoutedEvent = System.Windows.UIElement.MouseLeftButtonUpEvent };
            bool DetailsOpen() => FixtureRender.FindUid(openWindow.ContentPanel, "details") is not null;
            report.Checks["slot_holds_the_two_open_icons"] = row is not null && slot is not null && icons.Length == 2 && icons[0].IsEnabled && icons[1].IsEnabled;
            slot!.RaiseEvent(Press()); slot.RaiseEvent(Release());
            report.Checks["slot_press_never_expands_the_row"] = !DetailsOpen();
            icons[0].IsEnabled = false;
            slot.RaiseEvent(Press()); slot.RaiseEvent(Release());
            report.Checks["resting_icon_press_never_expands_the_row"] = !DetailsOpen() && !icons[0].IsEnabled;
            icons[0].IsEnabled = true;
            row!.RaiseEvent(Press()); row.RaiseEvent(Release());
            report.Checks["row_click_still_expands_the_row"] = DetailsOpen();
            row.RaiseEvent(Press()); row.RaiseEvent(Release());
            var opens = openFixture.Opens;
            typeof(System.Windows.Controls.Primitives.ButtonBase).GetMethod("OnClick", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance)!.Invoke(icons[0], null);
            await Task.Delay(800);
            report.Checks["enabled_icon_click_reaches_the_open_flow"] = openFixture.Opens == opens + 1 && openFixture.Unexpected == 0
                && (openWindow.StatusFlashForCheck ?? "").StartsWith("Opening ", StringComparison.Ordinal);
        }
        catch (Exception error)
        {
            report.Checks["mutation_checks_completed"] = false;
            report.Notes["mutation_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally
        {
            if (window is not null) { window.AllowClose = true; window.Close(); }
            try { Directory.Delete(folder, true); } catch { }
        }
    }


    private sealed class SignInFixture : IDisposable
    {
        private readonly HttpListener listener = new();
        private readonly CancellationTokenSource stop = new();
        private TaskCompletionSource slowArrived = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public string Origin { get; }
        public List<string> Requests { get; } = new();
        public int SettingsReads, Unexpected;
        public Task SlowLoginArrived => slowArrived.Task;

        public SignInFixture()
        {
            var socket = new TcpListener(IPAddress.Loopback, 0); socket.Start();
            var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
            Origin = $"http://127.0.0.1:{port}";
            listener.Prefixes.Add(Origin + "/"); listener.Start();
            _ = Task.Run(Loop);
        }

        public void ArmSlowLogin() => slowArrived = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        private async Task Loop()
        {
            while (!stop.IsCancellationRequested)
            {
                HttpListenerContext context;
                try { context = await listener.GetContextAsync(); } catch { return; }
                _ = Task.Run(() => Handle(context));
            }
        }

        private async Task Handle(HttpListenerContext context)
        {
            try
            {
                var request = context.Request; var path = request.Url!.AbsolutePath;
                int status; object payload;
                if (request.HttpMethod == "POST" && path == "/api/auth/login")
                {
                    using var reader = new StreamReader(request.InputStream);
                    using var json = JsonDocument.Parse(await reader.ReadToEndAsync());
                    var username = json.RootElement.GetProperty("username").GetString();
                    var password = json.RootElement.GetProperty("password").GetString();
                    if (username == "fixture-slow") { slowArrived.TrySetResult(); await Task.Delay(Timeout.Infinite, stop.Token); return; }
                    if (username == "fixture" && password == "fixture-new")
                    {
                        context.Response.SetCookie(new Cookie("fixture-session", "yes", "/") { HttpOnly = true });
                        status = 200; payload = new { success = true, username };
                    }
                    else { status = 401; payload = new { error = "Invalid credentials" }; }
                }
                else if (request.HttpMethod == "GET" && path == "/api/accounts/settings")
                {
                    Interlocked.Increment(ref SettingsReads);
                    if (request.Cookies["fixture-session"]?.Value == "yes") { status = 200; payload = new { refreshIntervalSeconds = 60 }; }
                    else { status = 401; payload = new { error = "Authentication required" }; }
                }
                else { Interlocked.Increment(ref Unexpected); status = 404; payload = new { error = "Not found" }; }
                lock (Requests) Requests.Add($"{request.HttpMethod} {path} {status}");
                var bytes = JsonSerializer.SerializeToUtf8Bytes(payload, Formatting.Json);
                context.Response.StatusCode = status; context.Response.ContentType = "application/json"; context.Response.ContentLength64 = bytes.Length;
                await context.Response.OutputStream.WriteAsync(bytes); context.Response.Close();
            }
            catch { try { context.Response.Abort(); } catch { } }
        }

        public void Dispose() { stop.Cancel(); try { listener.Stop(); listener.Close(); } catch { } }
    }

    private sealed class NotDashboardFixture : IDisposable
    {
        private readonly HttpListener listener = new();
        public string Origin { get; }
        public NotDashboardFixture()
        {
            var socket = new TcpListener(IPAddress.Loopback, 0); socket.Start();
            var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
            Origin = $"http://127.0.0.1:{port}";
            listener.Prefixes.Add(Origin + "/"); listener.Start();
            _ = Task.Run(async () =>
            {
                while (true)
                {
                    HttpListenerContext context;
                    try { context = await listener.GetContextAsync(); } catch { return; }
                    try
                    {
                        var bytes = Encoding.UTF8.GetBytes("<html><body>Not found</body></html>");
                        context.Response.StatusCode = 404; context.Response.ContentType = "text/html"; context.Response.ContentLength64 = bytes.Length;
                        await context.Response.OutputStream.WriteAsync(bytes); context.Response.Close();
                    }
                    catch { }
                }
            });
        }
        public void Dispose() { try { listener.Stop(); listener.Close(); } catch { } }
    }

    private static async Task PublicErrorChecks(CheckReport report)
    {
        const string canary = "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile";
        var cases = new (int Status, DashboardRequestKind Kind, string? Code, string? Reason, string BodyKind, string Expected)[]
        {
            (400, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this request. Refresh and try again."),
            (400, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this request. Refresh and try again."),
            (401, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Dashboard sign-in needs attention. Check Settings."),
            (401, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Dashboard sign-in needs attention. Check Settings."),
            (403, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this action. Check the connection origin."),
            (403, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this action. Check the connection origin."),
            (404, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The requested account action is not available on this server."),
            (404, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The selected Claude profile is not available on that computer."),
            (408, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard took too long to respond. Try Refresh."),
            (408, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard took too long to respond. Try Refresh."),
            (409, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Another account action is running. Try again when it finishes."),
            (409, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Another account action is running. Try again when it finishes."),
            (415, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this request. Refresh and try again."),
            (415, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this request. Refresh and try again."),
            (422, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this request. Refresh and try again."),
            (422, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard rejected this request. Refresh and try again."),
            (429, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard is limiting requests. Wait before trying again."),
            (429, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard is limiting requests. Wait before trying again."),
            (500, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Usage could not be refreshed. Try Refresh."),
            (500, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard could not complete this request. Try again later."),
            (502, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The requested account service is unavailable. Try Refresh."),
            (502, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Claude could not be opened on the selected computer. Check its profile setup and connection."),
            (503, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The requested account service is unavailable. Try Refresh."),
            (503, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "Claude could not be opened on the selected computer. Check its profile setup and connection."),
            (504, DashboardRequestKind.Usage, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard took too long to respond. Try Refresh."),
            (504, DashboardRequestKind.ClaudeOpen, "unknown-fixture-code", "FIXTURE_ONLY_PRIVATE_ERROR_CANARY token=fixture-token path=/fixture/private/profile", "json", "The dashboard took too long to respond. Try Refresh."),
            (400, DashboardRequestKind.Usage, null, null, "malformed", "The dashboard rejected this request. Refresh and try again."),
            (502, DashboardRequestKind.Usage, null, null, "html", "The requested account service is unavailable. Try Refresh."),
            (500, DashboardRequestKind.Usage, null, null, "large", "Usage could not be refreshed. Try Refresh."),
        };
        bool allFixed = true;
        foreach (var example in cases)
        {
            var body = example.BodyKind switch
            {
                "malformed" => "{broken" + canary,
                "html" => "<html>" + canary + "</html>",
                "large" => JsonSerializer.Serialize(new { error = string.Concat(Enumerable.Repeat(canary, 100)) }),
                _ => JsonSerializer.Serialize(new { error = canary, message = canary, code = example.Code, reason = example.Reason })
            };
            using var response = new System.Net.Http.HttpResponseMessage((HttpStatusCode)example.Status) { Content = new System.Net.Http.StringContent(body) };
            try { await DashboardClient.Decode<JsonElement>(response, example.Kind); allFixed = false; }
            catch (InvalidOperationException error) { allFixed &= error.Message == example.Expected && !error.Message.Contains("FIXTURE_ONLY") && !error.Message.Contains("fixture-token") && !error.Message.Contains("/fixture/private/profile"); }
        }
        report.Checks["all_29_server_error_canaries_use_fixed_public_messages"] = allFixed;
        bool scoped = true;
        foreach (var example in new[] { (Status: HttpStatusCode.BadRequest, Kind: DashboardRequestKind.Usage), (Status: HttpStatusCode.Conflict, Kind: DashboardRequestKind.ClaudeOpen), (Status: HttpStatusCode.BadGateway, Kind: DashboardRequestKind.Usage) })
        {
            using var response = new System.Net.Http.HttpResponseMessage(example.Status) { Content = new System.Net.Http.StringContent(JsonSerializer.Serialize(new { code = "invalid_profile", reason = "activation_running", error = canary })) };
            try { await DashboardClient.Decode<JsonElement>(response, example.Kind); scoped = false; }
            catch (InvalidOperationException error) { scoped &= error.Message != "The selected profile has no valid saved login." && !error.Message.Contains(canary); }
        }
        report.Checks["retired_codex_codes_map_to_generic_messages"] = scoped;
    }

    private static async Task EnergyChecks(CheckReport report)
    {
        var folder = Path.Combine(Path.GetTempPath(), "aac-energy-check-" + Guid.NewGuid().ToString("N"));
        var store = Path.Combine(folder, "connection.dpapi");
        var real = Path.GetFullPath(SecureStore.StateDirectory).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
        var isolated = !Path.GetFullPath(folder).StartsWith(real, StringComparison.OrdinalIgnoreCase);
        report.Checks["energy_checks_use_an_isolated_store"] = isolated;
        if (!isolated) return;
        MainWindow? window = null;
        try
        {
            using var fixture = new PairingFixture();
            Directory.CreateDirectory(folder);
            SecureStore.Save(new ConnectionSettings { BaseURL = fixture.Origin, Username = "fixture", Password = "fixture-new" }, store);
            window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            window.UseConnectionStoreForCheck(store);
            window.SimulateHideForCheck();
            window.ResetRenderPassesForCheck();
            await window.Refresh(false);
            var sampled = window.Dashboard;
            report.Checks["hidden_poll_samples_without_a_visual_pass"] =
                sampled is not null && window.RenderPassesForCheck == 0 && window.ContentPanel.Children.Count == 0 && !window.IsStale;
            window.ShowPanel();
            await Task.Delay(250);
            report.Checks["open_renders_the_deferred_sample_once"] = window.RenderPassesForCheck == 1 && window.ContentPanel.Children.Count > 0;
            window.ResetRenderPassesForCheck();
            await window.Refresh(true);
            report.Checks["visible_refresh_is_one_visual_pass"] = window.RenderPassesForCheck == 1;
            void Collect() { GC.Collect(); GC.WaitForPendingFinalizers(); GC.Collect(); }
            window.HidePopup();
            await Task.Delay(600);
            Collect();
            using var process = System.Diagnostics.Process.GetCurrentProcess();
            var gdiBefore = GuiObjects(process.Handle, 0); var userBefore = GuiObjects(process.Handle, 1);
            process.Refresh();
            var handlesBefore = process.HandleCount; var memoryBefore = GC.GetTotalMemory(false);
            for (var cycle = 0; cycle < 24; cycle++)
            {
                window.ApplyDashboardSample(sampled!);
                window.ShowPanel();
                await Task.Delay(30);
                window.HidePopup();
            }
            await Task.Delay(800);
            Collect();
            process.Refresh();
            var gdiAfter = GuiObjects(process.Handle, 0); var userAfter = GuiObjects(process.Handle, 1);
            report.Measurements["cycles24_gdi_before"] = gdiBefore; report.Measurements["cycles24_gdi_after"] = gdiAfter;
            report.Measurements["cycles24_user_before"] = userBefore; report.Measurements["cycles24_user_after"] = userAfter;
            report.Measurements["cycles24_handles_before"] = handlesBefore; report.Measurements["cycles24_handles_after"] = process.HandleCount;
            report.Measurements["cycles24_managed_mb_before"] = Math.Round(memoryBefore / 1048576.0, 1);
            report.Measurements["cycles24_managed_mb_after"] = Math.Round(GC.GetTotalMemory(false) / 1048576.0, 1);
            report.Checks["open_close_cycles_keep_gui_objects_handles_and_memory_bounded"] =
                gdiAfter <= gdiBefore + 8 && userAfter <= userBefore + 8
                && process.HandleCount <= handlesBefore + 64
                && GC.GetTotalMemory(false) <= memoryBefore + 4L * 1024 * 1024;
        }
        catch (Exception error)
        {
            report.Checks["energy_checks_completed"] = false;
            report.Notes["energy_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally
        {
            if (window is not null) { window.AllowClose = true; window.Close(); }
            try { Directory.Delete(folder, true); } catch { }
        }
    }

    private static async Task OpenFrameChecks(CheckReport report)
    {
        var fixture = FixtureRender.LoadFixture(out _);
        var window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
        var motion = Motion.Enabled; Motion.Enabled = true;
        try
        {
            window.UseFixtureConnection();
            window.SimulateHideForCheck();
            window.ApplyDashboardSample(fixture);
            window.ShowPanel();
            await Task.Delay(150);
            window.HidePopup();
            var maps = new List<(bool Dirty, bool LaidOut, bool Fresh, int Clears)>();
            var hides = 0;
            var source = System.Windows.Interop.HwndSource.FromHwnd(new System.Windows.Interop.WindowInteropHelper(window).Handle)!;
            System.Windows.Interop.HwndSourceHook hook = (IntPtr hwnd, int message, IntPtr wParam, IntPtr lParam, ref bool handled) =>
            {
                if (message == 0x0018)
                {
                    if (wParam == IntPtr.Zero) hides++;
                    else maps.Add((window.RenderDirtyForCheck, window.ContentPanel.IsMeasureValid && window.ContentPanel.IsArrangeValid,
                        FixtureRender.FindUid(window.ContentPanel, "section:codex") is null, window.RetainedFrameClearsForCheck));
                }
                return IntPtr.Zero;
            };
            source.AddHook(hook);
            var changed = JsonSerializer.Deserialize<AccountDashboard>(JsonSerializer.Serialize(fixture, Formatting.Json), Formatting.Json)!;
            changed.Accounts.RemoveAll(account => account.Provider == "codex");
            window.ApplyDashboardSample(changed);
            var deferred = window.RenderDirtyForCheck;
            var clears = window.RetainedFrameClearsForCheck;
            window.ShowPanel();
            await Task.Delay(150);
            source.RemoveHook(hook);
            report.Checks["reopen_maps_the_window_once"] = maps.Count == 1 && hides == 0;
            report.Checks["reopen_paints_the_deferred_sample_before_the_window_maps"] = deferred && maps.Count == 1 && !maps[0].Dirty && maps[0].Fresh;
            report.Checks["reopen_lays_out_before_the_window_maps"] = maps.Count == 1 && maps[0].Fresh && maps[0].LaidOut;
            report.Checks["reopen_clears_the_kept_frame_before_the_window_maps"] = maps.Count == 1 && maps[0].Clears == clears + 1;
            {
                window.HidePopup();
                await Task.Delay(400);
                window.ShowPanel();
                var rendered = new TaskCompletionSource();
                EventHandler once = (_, _) => rendered.TrySetResult();
                System.Windows.Media.CompositionTarget.Rendering += once;
                await Task.WhenAny(rendered.Task, Task.Delay(2000));
                System.Windows.Media.CompositionTarget.Rendering -= once;
                var before = window.ContentPanel.Children.OfType<System.Windows.FrameworkElement>().Select(block => (block.Uid, block.Opacity)).ToList();
                var footer = window.Footer.Opacity;
                report.Notes["reopen_first_frame"] = "blocks " + string.Join("/", before.Select(old => old.Opacity.ToString("F2", System.Globalization.CultureInfo.InvariantCulture)))
                    + " footer " + footer.ToString("F2", System.Globalization.CultureInfo.InvariantCulture);
                report.Checks["reopen_blocks_wait_transparent_for_their_entrance"] = rendered.Task.IsCompleted && before.Count > 0
                    && before.All(old => old.Opacity < 0.5) && footer < 0.5;
                window.ApplyDashboardSample(JsonSerializer.Deserialize<AccountDashboard>(JsonSerializer.Serialize(fixture, Formatting.Json), Formatting.Json)!);
                var after = window.ContentPanel.Children.OfType<System.Windows.FrameworkElement>().ToList();
                var matched = after.Where(block => block.Uid.Length > 0 && before.Any(old => old.Uid == block.Uid)).ToList();
                report.Checks["refresh_landing_mid_entrance_keeps_the_entrance"] = before.Count > 0 && before.All(old => old.Opacity < 0.5) && matched.Count == before.Count
                    && matched.All(block => Math.Abs(block.Opacity - before.First(old => old.Uid == block.Uid).Opacity) < 0.02);
            }
        }
        catch (Exception error)
        {
            report.Checks["open_frame_checks_completed"] = false;
            report.Notes["open_frame_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally { Motion.Enabled = motion; window.AllowClose = true; window.Close(); }
    }

    [System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true)]
    private static extern uint GetGuiResources(IntPtr process, uint flags);

    private static long GuiObjects(IntPtr process, uint flags)
    {
        var count = GetGuiResources(process, flags);
        return count == 0 && System.Runtime.InteropServices.Marshal.GetLastWin32Error() != 0 ? -1 : count;
    }
}
