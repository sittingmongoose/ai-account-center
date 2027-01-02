using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Net;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace CCSBar;

public sealed class ConnectionSettings
{
    public int? Version { get; set; }
    public string BaseURL { get; set; } = "";
    public string Username { get; set; } = "";
    public string? Password { get; set; }
    public string? DeviceId { get; set; }
    public string? DeviceToken { get; set; }
    public string? InstallId { get; set; }
    public string? PairedAt { get; set; }
    public string? RotateAfter { get; set; }
    public string? SignedOutReason { get; set; }
    public string? SignedOutAt { get; set; }
    public bool? SignedOutTold { get; set; }
    public string? RevokedBy { get; set; }
    [JsonExtensionData] public Dictionary<string, JsonElement>? Extra { get; set; }

    [JsonIgnore] public bool IsPaired => !string.IsNullOrEmpty(DeviceToken);
    [JsonIgnore] public bool HasPassword => !string.IsNullOrEmpty(Password);
    [JsonIgnore] public bool IsSignedOut => !IsPaired && !HasPassword;

    public Uri ValidateAddress()
    {
        if (!Uri.TryCreate(BaseURL.Trim(), UriKind.Absolute, out var uri) ||
            uri.Scheme is not ("http" or "https") ||
            !string.IsNullOrEmpty(uri.UserInfo) || uri.AbsolutePath != "/" ||
            !string.IsNullOrEmpty(uri.Query) || !string.IsNullOrEmpty(uri.Fragment))
            throw new ArgumentException("Enter the dashboard's http or https origin, without a path.");
        if (uri.Scheme == "http" && !LocalNetwork.IsLocalHostName(uri.Host))
            throw new ArgumentException("HTTP is supported for local network dashboards. Use HTTPS for other servers.");
        return uri;
    }

    public Uri Validate()
    {
        var uri = ValidateAddress();
        if (IsPaired)
        {
            if (!DeviceTokenFormat.IsToken(DeviceToken)) throw new ArgumentException("The stored device key is not valid. Pair again.");
            return uri;
        }
        if (string.IsNullOrWhiteSpace(Username) || string.IsNullOrEmpty(Password))
            throw new ArgumentException("Enter your dashboard username and password.");
        return uri;
    }

    public void ValidateStored()
    {
        if (IsSignedOut) { ValidateAddress(); if (Version != 2) throw new ArgumentException("The stored connection is incomplete."); return; }
        Validate();
    }

    public static bool SameOrigin(string? a, string? b) =>
        Uri.TryCreate((a ?? "").Trim(), UriKind.Absolute, out var x) && Uri.TryCreate((b ?? "").Trim(), UriKind.Absolute, out var y)
        && string.Equals(x.GetLeftPart(UriPartial.Authority), y.GetLeftPart(UriPartial.Authority), StringComparison.OrdinalIgnoreCase);
}

public static class DeviceTokenFormat
{
    private static readonly System.Text.RegularExpressions.Regex Shape = new("^aacd_[A-Za-z0-9_-]{43}$", System.Text.RegularExpressions.RegexOptions.CultureInvariant);
    public static bool IsToken(string? token) => token is not null && Shape.IsMatch(token);
}

public sealed class NotLocalNetworkException : InvalidOperationException
{
    public NotLocalNetworkException() : base("This address isn't on your local network. Use the dashboard's local address.") { }
}

public static class LocalNetwork
{
    public static bool IsLocalAddress(IPAddress address)
    {
        if (address.IsIPv4MappedToIPv6) address = address.MapToIPv4();
        if (IPAddress.IsLoopback(address)) return true;
        var bytes = address.GetAddressBytes();
        if (address.AddressFamily == System.Net.Sockets.AddressFamily.InterNetworkV6) return (bytes[0] & 0xfe) == 0xfc;
        if (address.AddressFamily != System.Net.Sockets.AddressFamily.InterNetwork) return false;
        return bytes[0] == 10 || (bytes[0] == 172 && bytes[1] is >= 16 and <= 31) || (bytes[0] == 192 && bytes[1] == 168);
    }

    public static bool IsLocalHostName(string host)
    {
        var name = host.Trim().TrimStart('[').TrimEnd(']').TrimEnd('.');
        if (name.Length == 0) return false;
        if (IPAddress.TryParse(name, out var address)) return IsLocalAddress(address);
        if (name.Equals("localhost", StringComparison.OrdinalIgnoreCase) || !name.Contains('.')) return true;
        var lower = name.ToLowerInvariant();
        return lower.EndsWith(".local", StringComparison.Ordinal) || lower.EndsWith(".lan", StringComparison.Ordinal)
            || lower.EndsWith(".home.arpa", StringComparison.Ordinal) || lower.EndsWith(".internal", StringComparison.Ordinal);
    }

    internal static async System.Threading.Tasks.Task RequireLocalHTTP(Uri origin,
        Func<string, TimeSpan, System.Threading.Tasks.Task<bool?>>? resolve = null)
    {
        if (origin.Scheme != "http" || IPAddress.TryParse(origin.Host.TrimStart('[').TrimEnd(']'), out _)) return;
        if (await (resolve ?? ResolvesLocally)(origin.Host, TimeSpan.FromSeconds(8)) != true)
            throw new NotLocalNetworkException();
    }

    public static async System.Threading.Tasks.Task<bool?> ResolvesLocally(string host, TimeSpan timeout)
    {
        var name = host.Trim().TrimStart('[').TrimEnd(']');
        if (IPAddress.TryParse(name, out var literal)) return IsLocalAddress(literal);
        try
        {
            var lookup = Dns.GetHostAddressesAsync(name);
            if (await System.Threading.Tasks.Task.WhenAny(lookup, System.Threading.Tasks.Task.Delay(timeout)) != lookup) return null;
            var addresses = await lookup;
            if (addresses.Length == 0) return null;
            return Array.TrueForAll(addresses, IsLocalAddress);
        }
        catch { return null; }
    }
}

public sealed class AccountDashboard
{
    public int SchemaVersion { get; set; }
    public string UpdatedAt { get; set; } = "";
    public List<DashboardAccount> Accounts { get; set; } = new();
    public AccountRefreshSettings? Settings { get; set; }
    public List<DashboardProvider>? Providers { get; set; }

    [JsonIgnore] public bool ReportsTrayVisibility => Providers?.Exists(provider => provider.TrayVisible is not null) == true || Settings?.TrayHiddenProviders is not null
        || Settings?.TrayHiddenAccountIds is not null || Accounts.Exists(account => account.TrayHidden is not null);

    [JsonIgnore] public IReadOnlySet<string> Hidden => new HashSet<string>(
        (Providers ?? new List<DashboardProvider>()).Where(provider => provider.TrayVisible == false).Select(provider => provider.Id)
            .Concat(Settings?.TrayHiddenProviders ?? new List<string>()).Where(Formatting.IsSafeId), StringComparer.Ordinal);

    [JsonIgnore] public IReadOnlySet<string> HiddenOnDashboard => new HashSet<string>(
        (Providers ?? new List<DashboardProvider>()).Where(provider => provider.Visible == false).Select(provider => provider.Id)
            .Concat(Settings?.HiddenProviders ?? new List<string>()).Where(Formatting.IsSafeId), StringComparer.Ordinal);

    [JsonIgnore] public IEnumerable<DashboardAccount> ShownAccounts => Accounts.Where(account => !account.HiddenInTray);

    [JsonIgnore] public int TrayHiddenAccountCount => Accounts.Count(account => account.HiddenInTray && !Hidden.Contains(account.Provider));
}

public sealed class DashboardProvider
{
    public string Id { get; set; } = "";
    public string? Label { get; set; }
    public int? Order { get; set; }
    public bool? Visible { get; set; }
    public bool? TrayVisible { get; set; }
}

public sealed class AccountRefreshSettings
{
    public int RefreshIntervalSeconds { get; set; } = 60;
    public List<string>? HiddenProviders { get; set; }
    public List<string>? TrayHiddenProviders { get; set; }
    public List<string>? HiddenAccountIds { get; set; }
    public List<string>? TrayHiddenAccountIds { get; set; }
    public int ValidatedInterval => RefreshIntervalSeconds is >= 30 and <= 3600 ? RefreshIntervalSeconds : 60;
}

public sealed class DashboardAccount
{
    public string Id { get; set; } = "";
    public string Provider { get; set; } = "";
    public string ProviderLabel { get; set; } = "";
    public string Label { get; set; } = "";
    public string? Email { get; set; }
    public string? Plan { get; set; }
    public string? PlanClass { get; set; }
    public bool IsMaxPlanAccount =>
        Provider == "claude" && (PlanClass != null ? PlanClass == "max" : Formatting.IsMaxPlan(Plan));
    public bool IsProPlanAccount =>
        Provider == "claude" && (PlanClass != null ? PlanClass == "pro" :
            Plan?.Trim().ToLowerInvariant().Replace('_', ' ').Replace('-', ' ') is "pro" or "claude pro");
    public string Platform { get; set; } = "";
    public string? Host { get; set; }
    public string? HostLabel { get; set; }
    [JsonIgnore] public string Provenance => Host ?? Platform;
    [JsonIgnore] public string ProvenanceLabel => Host != null && !string.IsNullOrEmpty(HostLabel) ? HostLabel : Formatting.PlatformName(Provenance);
    public string Source { get; set; } = "";
    public string? QuotaMethod { get; set; }
    [JsonIgnore] public bool UsesAgyQuota => Provider == "antigravity" && QuotaMethod == "agy-usage";
    public string Status { get; set; } = "unavailable";
    public string? Badge { get; set; }
    public string? Message { get; set; }
    public string? FetchedAt { get; set; }
    public string? SampledAt { get; set; }
    public bool? TrayHidden { get; set; }
    public List<QuotaWindow> Windows { get; set; } = new();
    public AccountCapabilities Capabilities { get; set; } = new();
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] public System.Text.Json.JsonElement SignInNeeded { get; set; }
    [JsonIgnore] public IReadOnlyList<string> SignInNeededPlatforms
    {
        get
        {
            if (Provider != "claude" || SignInNeeded.ValueKind != System.Text.Json.JsonValueKind.Array) return Array.Empty<string>();
            var listed = SignInNeeded.EnumerateArray().Where(item => item.ValueKind == System.Text.Json.JsonValueKind.String).Select(item => item.GetString()).ToHashSet(StringComparer.Ordinal);
            return new[] { "mac", "windows" }.Where(platform => listed.Contains(platform) && Capabilities.ClaudePlatforms.Contains(platform)).ToArray();
        }
    }
    [JsonIgnore] public string? SignInNeededText => SignInNeededPlatforms.Count == 0 ? null
        : "Sign-in needed on " + string.Join(" and ", SignInNeededPlatforms.Select(Formatting.PlatformName));
    [JsonIgnore] public bool HasUsableUsage => Windows.Exists(window => window.HasUsableUsage);
    [JsonIgnore] public bool HiddenInTray => TrayHidden == true;
}

public sealed class QuotaWindow
{
    public string? PoolId { get; set; }
    public string Key { get; set; } = "";
    public string Label { get; set; } = "";
    public double? UsedPercent { get; set; }
    public double? RemainingPercent { get; set; }
    public string? ResetAt { get; set; }
    public double? WindowMinutes { get; set; }
    public double? Used { get; set; }
    public double? Limit { get; set; }
    public string? Unit { get; set; }
    public string? Kind { get; set; }
    public string? Status { get; set; }
    public bool? Cached { get; set; }
    public string? SampledAt { get; set; }
    public double? Remaining { get; set; }
    public string? ExpiresAt { get; set; }
    public bool? Exhausted { get; set; }
    public bool? Estimated { get; set; }
    public bool Unlimited { get; set; }
    public bool? Enabled { get; set; }
    public bool? ResetPassed { get; set; }
    public List<string>? Clears { get; set; }
    [JsonIgnore] public double? DisplayPercent => UsedPercent is double used
        ? double.IsFinite(used) && used >= 0 ? used : null
        : RemainingPercent is >= 0 and <= 100 ? 100 - RemainingPercent : null;
    [JsonIgnore] public bool HasUsableUsage => DisplayPercent is not null || Unlimited || Enabled == false
        || UsableAmount(Used) || UsableAmount(Limit) || UsableAmount(Remaining);
    private static bool UsableAmount(double? amount) => amount is double value && double.IsFinite(value) && value >= 0;
}

public sealed class AccountCapabilities
{
    public string? ClaudeProfileId { get; set; }
    public List<string> ClaudePlatforms { get; set; } = new();
}

public sealed class ClaudeOpenOperation
{
    public string Id { get; set; } = "";
    public string Platform { get; set; } = "";
    public string State { get; set; } = "";
    public int? ConfirmedCount { get; set; }
    public int? TotalCount { get; set; }
    public string? Message { get; set; }
    [JsonIgnore] public bool IsTerminal => State is "opened" or "failed" or "blocked_uncertain";
    [JsonIgnore] public bool IsOpened => State == "opened";
}

public sealed class ClaudeDesktopProfile
{
    public string? Id { get; set; }
    public ClaudeOpenOperation? OpenOperation { get; set; }
}

public sealed class ClaudeDesktopProfileList
{
    public List<ClaudeDesktopProfile> Profiles { get; set; } = new();
}

public sealed class ClaudeOpenReply
{
    public bool Opened { get; set; }
    public string? Id { get; set; }
    public string? Platform { get; set; }
    public string? State { get; set; }
    public string? OperationId { get; set; }
}

public static class Formatting
{
    public static readonly JsonSerializerOptions Json = new() { PropertyNameCaseInsensitive = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase };

    public static string Reset(string? timestamp, DateTimeOffset? now = null)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var reset))
            return "Reset time unavailable";
        var remaining = reset - (now ?? Now());
        var local = reset.ToLocalTime();
        var at = local.ToString(local.Year == DateTime.Now.Year ? "ddd, MMM d h:mm tt" : "ddd, MMM d, yyyy h:mm tt", CultureInfo.CurrentCulture);
        if (remaining <= TimeSpan.Zero) return $"Reset {at} · awaiting update";
        var duration = remaining.TotalDays >= 1 ? $"{(int)remaining.TotalDays}d {remaining.Hours}h" :
            remaining.TotalHours >= 1 ? $"{(int)remaining.TotalHours}h {remaining.Minutes}m" : $"{Math.Max(1, (int)Math.Ceiling(remaining.TotalMinutes))}m";
        return $"Resets {at} · {duration}";
    }

    public static string ShortReset(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var reset))
            return "Reset unavailable";
        var local = reset.ToLocalTime();
        var at = local.ToString(local.Date == DateTime.Now.Date ? "H:mm" : local.Year == DateTime.Now.Year ? "MMM d H:mm" : "MMM d, yyyy H:mm", CultureInfo.CurrentCulture);
        return (reset <= Now() ? "Reset " : "Resets ") + at;
    }

    public static string Expiration(string? timestamp, string prefix = "Expires")
    {
        return DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var date)
            ? prefix + " " + date.ToLocalTime().ToString("MMM d, yyyy h:mm tt", CultureInfo.CurrentCulture)
            : "Expiration date unavailable";
    }

    public static bool IsResetPackRollup(DashboardAccount account, QuotaWindow window) =>
        account.Provider == "zai" && window.Key is "reset-packs-5h" or "reset-packs-weekly";

    public static bool IsApiCredits(QuotaWindow window) => window.Key == "api_credits";

    public static bool IsMoney(QuotaWindow window) => window.Kind is "balance" or "extra_usage" or "spend";

    public static bool IsUnlimitedMoney(QuotaWindow window) =>
        IsMoney(window) && window.Unlimited && window.Enabled != false && !IsApiCredits(window);

    public static bool IsUsd(string? unit) => string.Equals(unit, "USD", StringComparison.OrdinalIgnoreCase);

    public static string UsdAmount(double amount)
    {
        var negative = double.IsNegative(amount);
        if (!double.IsFinite(amount)) return (negative ? "-" : "") + (double.IsNaN(amount) ? "$NaN" : "$∞");
        var shortest = Math.Abs(amount).ToString("R", CultureInfo.InvariantCulture);
        var money = decimal.TryParse(shortest, NumberStyles.Float, CultureInfo.InvariantCulture, out var exact)
            ? Math.Round(exact, 2, MidpointRounding.AwayFromZero).ToString("N2", CultureInfo.InvariantCulture)
            : Math.Abs(amount).ToString("N2", CultureInfo.InvariantCulture);
        return (negative ? "-" : "") + "$" + money;
    }

    public static string Compact(double amount)
    {
        if (!double.IsFinite(amount)) return (double.IsNegative(amount) ? "-" : "") + (double.IsNaN(amount) ? "NaN" : "∞");
        var (start, startFraction) = ShortestDigits(Math.Abs(amount));
        var magnitude = Magnitude(start, startFraction);
        var multiplier = MultiplierFor(magnitude);
        var (whole, fraction) = Shifted(start, startFraction, multiplier);
        (whole, fraction) = RoundedDigits(whole, fraction, 2);
        if (!(whole == "0" && fraction.All(digit => digit == '0')) && whole.Length - 1 != magnitude - multiplier)
        {
            var next = MultiplierFor(magnitude + 1);
            if (next != multiplier)
            {
                (whole, fraction) = Shifted(whole, fraction, next - multiplier);
                (whole, fraction) = RoundedDigits(whole, fraction, 2);
                multiplier = next;
            }
        }
        var part = fraction.TrimEnd('0');
        return (double.IsNegative(amount) ? "-" : "") + Grouped(whole, 2) + (part.Length == 0 ? "" : "." + part) + MultiplierSuffix(multiplier);
    }

    public static string Decimal2(double amount)
    {
        if (!double.IsFinite(amount)) return (double.IsNegative(amount) ? "-" : "") + (double.IsNaN(amount) ? "NaN" : "∞");
        var (whole, fraction) = ShortestDigits(Math.Abs(amount));
        (whole, fraction) = RoundedDigits(whole, fraction, 2);
        var part = fraction.TrimEnd('0');
        return (double.IsNegative(amount) ? "-" : "") + Grouped(whole, 1) + (part.Length == 0 ? "" : "." + part);
    }

    private static (string Whole, string Fraction) ShortestDigits(double value)
    {
        var text = value.ToString("R", CultureInfo.InvariantCulture);
        var mantissa = text;
        var exponent = 0;
        var marker = text.IndexOfAny(new[] { 'E', 'e' });
        if (marker >= 0)
        {
            mantissa = text[..marker];
            exponent = int.Parse(text[(marker + 1)..], CultureInfo.InvariantCulture);
        }
        var point = mantissa.IndexOf('.');
        var whole = point < 0 ? mantissa : mantissa[..point];
        var fraction = point < 0 ? "" : mantissa[(point + 1)..];
        var digits = whole + fraction;
        var places = whole.Length + exponent;
        if (places <= 0) return ("0", new string('0', -places) + digits);
        if (places >= digits.Length) return (digits + new string('0', places - digits.Length), "");
        return (digits[..places], digits[places..]);
    }

    private static (string Whole, string Fraction) RoundedDigits(string whole, string fraction, int places)
    {
        if (fraction.Length <= places) return (whole, fraction);
        var digits = (whole + fraction[..places]).ToCharArray();
        if (fraction[places] >= '5')
        {
            var index = digits.Length;
            while (true)
            {
                if (index == 0)
                {
                    digits = ("1" + new string(digits)).ToCharArray();
                    break;
                }
                index--;
                if (digits[index] == '9')
                {
                    digits[index] = '0';
                    continue;
                }
                digits[index] = (char)(digits[index] + 1);
                break;
            }
        }
        var text = new string(digits);
        var cut = text.Length - places;
        var head = text[..cut].TrimStart('0');
        return (head.Length == 0 ? "0" : head, text[cut..]);
    }

    private static (string Whole, string Fraction) Shifted(string whole, string fraction, int places)
    {
        var padded = whole.Length <= places ? new string('0', places - whole.Length + 1) + whole : whole;
        var cut = padded.Length - places;
        var head = padded[..cut].TrimStart('0');
        return (head.Length == 0 ? "0" : head, padded[cut..] + fraction);
    }

    private static int Magnitude(string whole, string fraction)
    {
        if (whole != "0") return whole.Length - 1;
        var first = fraction.IndexOfAny("123456789".ToCharArray());
        return first < 0 ? 0 : -first - 1;
    }

    private static int MultiplierFor(int magnitude) => magnitude switch
    {
        <= 2 => 0,
        <= 5 => 3,
        <= 8 => 6,
        <= 11 => 9,
        _ => 12,
    };

    private static string MultiplierSuffix(int multiplier) => multiplier switch
    {
        3 => "K",
        6 => "M",
        9 => "B",
        12 => "T",
        _ => "",
    };

    private static string Grouped(string whole, int digits)
    {
        if (whole.Length < 3 + digits) return whole;
        var grouped = new System.Text.StringBuilder();
        for (var index = 0; index < whole.Length; index++)
        {
            if (index > 0 && (whole.Length - index) % 3 == 0) grouped.Append(',');
            grouped.Append(whole[index]);
        }
        return grouped.ToString();
    }

    public static string ApiCreditsValue(QuotaWindow window)
    {
        if (window.Exhausted == true) return "Exhausted";
        if (window.Enabled == false) return "Disabled";
        if (window.Unlimited) return "Unlimited";
        if (window.Remaining is double left && double.IsFinite(left) && left >= 0)
        {
            var leftText = Amount(left, window.Unit);
            if (window.Limit is double total && double.IsFinite(total) && total > 0)
                return leftText + " of " + Amount(total, window.Unit) + " left";
            return leftText + " left";
        }
        if (window.Used is double used && double.IsFinite(used) && used >= 0)
        {
            var usedText = Amount(used, window.Unit);
            if (window.Limit is double total && double.IsFinite(total) && total > 0)
                return usedText + " of " + Amount(total, window.Unit) + " used";
            return usedText + " used";
        }
        if (window.Limit is double limitOnly && double.IsFinite(limitOnly) && limitOnly >= 0)
            return "Limit " + Amount(limitOnly, window.Unit);
        return "Unavailable";
    }

    public static string ApiCreditsDetail(QuotaWindow window, DateTimeOffset? now = null)
    {
        var parts = new List<string>();
        if (window.Estimated == true) parts.Add("Estimate");
        bool hasRemaining = window.Remaining is double left && double.IsFinite(left) && left >= 0;
        if (hasRemaining && window.Used is double used && double.IsFinite(used) && used > 0)
            parts.Add(Amount(used, window.Unit) + " used");
        if (!string.IsNullOrWhiteSpace(window.ResetAt))
            parts.Add(Reset(window.ResetAt, now));
        if (!string.IsNullOrWhiteSpace(window.ExpiresAt)
            && !SameTimestamp(window.ExpiresAt, window.ResetAt))
            parts.Add(Expiration(window.ExpiresAt));
        return string.Join(" · ", parts);
    }

    private static bool SameTimestamp(string? a, string? b) =>
        DateTimeOffset.TryParse(a, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var da)
        && DateTimeOffset.TryParse(b, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var db)
        && da.ToUniversalTime() == db.ToUniversalTime();

    public static string Amount(double amount, string? unit)
    {
        if (IsUsd(unit)) return UsdAmount(amount);
        var number = Decimal2(amount);
        var word = unit ?? "";
        if (amount == 1 && word.Length > 2 && word.EndsWith("s", StringComparison.Ordinal)) word = word[..^1];
        return string.IsNullOrWhiteSpace(word) ? number : number + " " + word;
    }

    public static QuotaWindow[] CodexPrimaryWindows(DashboardAccount account)
    {
        var visible = VisibleWindows(account);
        return new[] { "five_hour", "seven_day" }
            .Select(key => visible.FirstOrDefault(window => window.Key == key))
            .Where(window => window is not null).Select(window => window!).ToArray();
    }

    public static bool IsChatPass(string? text) => Normalize(text).Contains("chatpass", StringComparison.Ordinal);

    public static bool IsAgyQuotaKey(string key) => key is "gemini-5h" or "gemini-weekly" or "3p-5h" or "3p-weekly";

    public static QuotaWindow[] VisibleWindows(DashboardAccount account) => account.Windows.Where(window =>
    {
        if (account.Provider == "antigravity" && window.Key == "google-ai-credits") return false;
        if (account.Provider == "antigravity" && window.Key == "api_credits") return true;
        if (account.Provider == "antigravity" && !window.Key.StartsWith("cli-", StringComparison.Ordinal))
        {
            bool antigravityPool = window.Key != "session_reset_allowance" && (!IsMoney(window) || window.Unit == "resets");
            if (!(account.UsesAgyQuota && (IsAgyQuotaKey(window.Key) || antigravityPool))) return false;
        }
        var key = Normalize(window.Key); var label = Normalize(window.Label);
        if (account.Provider == "claude" && IsFable(window) && window.DisplayPercent is null) return false;
        if (account.Provider == "codex")
        {
            if (IsChatPass(window.Key) || IsChatPass(window.Label)) return false;
            bool fiveHour = window.WindowMinutes == 300 || key is "fivehour" or "5h" or "fivehours";
            if (fiveHour && !window.HasUsableUsage && !DateTimeOffset.TryParse(window.ResetAt, out _)) return false;
        }
        if (account.Provider == "qwen" && (key is "subscription" or "plansubscription" || label == "plansubscription")) return false;
        if (account.Provider == "zai" && (key.Contains("pack", StringComparison.Ordinal) || label.Contains("pack", StringComparison.Ordinal)))
        {
            bool positive = Positive(window.Remaining) || Positive(window.Used) || Positive(window.Limit);
            bool individual = DateTimeOffset.TryParse(window.ExpiresAt, out _)
                || (key.Contains("grant", StringComparison.Ordinal) || key.Contains("record", StringComparison.Ordinal)) && window.HasUsableUsage;
            if (!positive && !individual) return false;
        }
        return true;
    }).ToArray();

    public static string WindowLabel(DashboardAccount account, QuotaWindow window)
    {
        if (account.Provider == "codex") return window.Key switch { "seven_day" => "Weekly", "five_hour" => "5-hour", _ => window.Label };
        if (account.Provider == "claude")
        {
            if (IsFable(window)) return "Fable";
            if (IsWeeklyScoped(window)) return ScopedModelLabel(window);
            return window.Label;
        }
        if (account.Provider != "qwen") return window.Label;
        return Normalize(window.Key) switch
        {
            "monthly" => "Monthly", "weekly" => "Weekly", "fivehour" or "5h" => "5-hour usage", _ => window.Label
        };
    }

    public static bool IsQwenDuplicateMetadata(QuotaWindow window) => Normalize(window.Key) is "creditsremaining" or "remainingcredits" or "resetdate";
    public static QuotaWindow[] QwenPacks(DashboardAccount account) => account.Provider == "qwen"
        ? VisibleWindows(account).Where(window => window.Key.StartsWith("addon-pack-", StringComparison.Ordinal)).ToArray()
        : Array.Empty<QuotaWindow>();

    public static bool HasUsableCredit(QuotaWindow pack, DateTimeOffset? now = null) =>
        pack.Remaining is double left && double.IsFinite(left) && left > 0
        && (!DateTimeOffset.TryParse(pack.ExpiresAt, out var expiry) || expiry > (now ?? Now()));

    public static string PackStatus(QuotaWindow pack, DateTimeOffset? now = null)
    {
        if (pack.Enabled == false) return "Disabled";
        if (DateTimeOffset.TryParse(pack.ExpiresAt, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var expiry)
            && expiry <= (now ?? Now())) return "Expired";
        if (pack.Unlimited) return "Unlimited";
        if (pack.Remaining == 0 || pack.DisplayPercent is >= 100) return "Depleted";
        if (Positive(pack.Remaining)) return "Available";
        return "Status unavailable";
    }
    private static bool Positive(double? value) => value is double number && double.IsFinite(number) && number > 0;
    private static string Normalize(string? text) => new((text ?? "").Where(char.IsLetterOrDigit).Select(char.ToLowerInvariant).ToArray());

    public static string Sampled(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, out var date)) return "No usage sample";
        var local = date.ToLocalTime();
        return "Updated " + local.ToString(local.Date == DateTime.Now.Date ? "h:mm tt" : "MMM d, h:mm tt", CultureInfo.CurrentCulture);
    }

    public static string WindowSample(string? timestamp) => DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var sample)
        ? "Sampled " + sample.ToLocalTime().ToString("MMM d, yyyy h:mm:ss tt zzz", CultureInfo.CurrentCulture)
        : "Sample time unavailable";

    public static bool IsSafeProfile(string? name)
    {
        if (string.IsNullOrEmpty(name) || name.Length > 64 || !char.IsAsciiLetterOrDigit(name[0])) return false;
        foreach (var c in name) if (!char.IsAsciiLetterOrDigit(c) && c != '_' && c != '-') return false;
        return true;
    }

    public static bool IsSafeClaudeProfile(string? id) => IsSafeProfile(id);

    public static bool IsSafeId(string? id) => IsSafeProfile(id);

    public static bool IsMaxPlan(string? plan) => System.Text.RegularExpressions.Regex.IsMatch(
        (plan ?? "").Replace('_', ' ').Replace('-', ' ').Trim(), @"(?:^|\s)max(?:\s*(?:5|20)\s*x)?(?:$|\s)", System.Text.RegularExpressions.RegexOptions.IgnoreCase);

    public static bool IsFable(QuotaWindow window) => window.Key == "seven_day_fable";

    public static bool IsWeeklyScoped(QuotaWindow window) => (window.Key ?? "").StartsWith("seven_day_", StringComparison.Ordinal);

    public static string ScopedModelLabel(QuotaWindow window)
    {
        var label = (window.Label ?? "").Trim();
        var match = System.Text.RegularExpressions.Regex.Match(label, @"^weekly\s+(.+?)\s+usage$", System.Text.RegularExpressions.RegexOptions.IgnoreCase);
        if (match.Success) return string.Join(" ", WordsOf(match.Groups[1].Value).Select(TitleWord));
        var slug = IsWeeklyScoped(window) ? (window.Key ?? "").Substring("seven_day_".Length) : window.Key ?? "";
        var fromSlug = string.Join(" ", WordsOf(slug).Select(TitleWord));
        return fromSlug.Length > 0 ? fromSlug : label.Length > 0 ? label : "Usage";
    }

    private static string[] WordsOf(string? value) => (value ?? "").Replace('_', ' ').Replace('-', ' ').Split(new[] { ' ', '\t', '\n', '\r' }, StringSplitOptions.RemoveEmptyEntries);

    private static string TitleWord(string word) => word.Length == 0 ? "" : char.ToUpperInvariant(word[0]) + word.Substring(1);

    private static string ClearWord(string? target)
    {
        var name = target ?? "";
        if (name == "five_hour") return "session";
        if (name == "seven_day") return "weekly";
        if (name == "seven_day_overage_included") return "Fable included usage";
        if (name == "seven_day_fable") return "";
        if (name.StartsWith("seven_day_", StringComparison.Ordinal))
            return string.Join(" ", WordsOf(name.Substring("seven_day_".Length)).Select(TitleWord)) + " weekly";
        return string.Join(" ", WordsOf(name));
    }

    public static string ClearsText(QuotaWindow window)
    {
        if (window.Clears is null) return "";
        var words = window.Clears.Select(ClearWord).Where(word => word.Length > 0).ToArray();
        return words.Length == 0 ? "" : "refills " + string.Join(" + ", words);
    }

    public static readonly string[] PreferredOrder = { "claude", "codex", "antigravity", "cursor", "muse", "kimi-code", "qwen", "zai", "opencode-go", "mistral", "nexus" };

    public static readonly string[] PerAccountProviders = { "opencode-go", "mistral", "nexus" };

    public static DashboardAccount[][] TrayRows(string provider, DashboardAccount[] accounts) =>
        PerAccountProviders.Contains(provider)
            ? accounts.Select(account => new[] { account }).ToArray()
            : new[] { accounts };

    public static (string Who, string State) AccountRowMeta(DashboardAccount account)
    {
        var who = (account.Email ?? account.Label ?? "").Split('@')[0];
        var title = ProviderName(account.Provider) + " ";
        if (who.Length > title.Length && who.StartsWith(title, StringComparison.Ordinal)) who = who[title.Length..];
        if (who.Length == 12 && who.StartsWith("Key ", StringComparison.Ordinal) && who[4..].All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f')) who = who[4..];
        var word = string.IsNullOrEmpty(account.Badge) ? account.Status switch
        {
            "ok" => "Live", "cached" => "Cached", "needs_sign_in" => "Sign-in needed", "error" => "Refresh failed", _ => "Unavailable"
        } : account.Badge!;
        var read = Relative(account.SampledAt ?? account.FetchedAt);
        var state = account.Status is "ok" or "cached" ? (word + " " + (read.Length > 0 ? read : "time unavailable")) : word;
        return (who, state);
    }

    public static double TextWidth(string text, double size) =>
        new System.Windows.Media.FormattedText(text, CultureInfo.CurrentCulture, System.Windows.FlowDirection.LeftToRight,
            new System.Windows.Media.Typeface(Theme.Sans, System.Windows.FontStyles.Normal, System.Windows.FontWeights.Normal, System.Windows.FontStretches.Normal),
            size, System.Windows.Media.Brushes.Black, 1.0).WidthIncludingTrailingWhitespace;

    public static string FitMiddle(string text, double width, double size = 11.5)
    {
        if (text.Length == 0 || TextWidth(text, size) <= width) return text;
        for (var keep = text.Length - 1; keep > 1; keep--)
        {
            var cut = text[..((keep + 1) / 2)] + "…" + text[^(keep / 2)..];
            if (TextWidth(cut, size) <= width) return cut;
        }
        return "…";
    }

    public static string[] ProviderOrder(IEnumerable<DashboardAccount> accounts)
    {
        var seen = accounts.Select(account => account.Provider).Where(provider => !string.IsNullOrWhiteSpace(provider)).Distinct(StringComparer.Ordinal).ToList();
        return PreferredOrder.Where(seen.Contains).Concat(seen.Where(provider => !PreferredOrder.Contains(provider))).ToArray();
    }

    public static string ProviderName(string provider, string? reported = null) => provider switch
    {
        "claude" => "Claude", "codex" => "Codex", "antigravity" => "Antigravity", "cursor" => "Cursor", "muse" => "Muse Code",
        "kimi-code" => "Kimi Code", "qwen" => "Qwen Token Plan", "zai" => "Z.ai Coding Plan", "opencode-go" => "OpenCode Go", "mistral" => "Mistral Vibe", "nexus" => "Nexus",
        _ => string.IsNullOrWhiteSpace(reported) ? provider : reported!
    };

    public static string PlanLabel(string? plan, string provider)
    {
        if (provider == "antigravity" || string.IsNullOrWhiteSpace(plan)) return "";
        if (provider == "cursor") return plan switch
        {
            "plus" => "X Plus", "premium" => "X Premium", "super" => "X Super", "unified_ultra" => "X Ultra",
            "free" => "Free", "pro" => "Pro", "pro_plus" => "Pro+", "ultra" => "Cursor Ultra",
            "team" => "Team", "enterprise" => "Enterprise", _ => plan
        };
        return plan.Length <= 5 ? char.ToUpperInvariant(plan[0]) + plan[1..] : plan;
    }
    public static string PlatformName(string? platform) => platform switch { "mac" => "Mac", "windows" => "Windows", "ubuntu" => "Ubuntu", "linux" => "Linux", null or "" => "", _ => char.ToUpperInvariant(platform[0]) + platform[1..] };

    public static string AccountHeading(DashboardAccount account) =>
        string.IsNullOrWhiteSpace(account.Label) ? account.Email ?? account.Label : account.Label;

    public static string? AccountEmailLine(DashboardAccount account) =>
        string.IsNullOrWhiteSpace(account.Email) || account.Email == AccountHeading(account) ? null : account.Email;

    public static Func<DateTimeOffset> Now { get; set; } = () => DateTimeOffset.UtcNow;

    public static string Duration(TimeSpan span)
    {
        if (span < TimeSpan.Zero) span = TimeSpan.Zero;
        if (span.TotalDays >= 1) return $"{(int)span.TotalDays}d {span.Hours}h";
        if (span.TotalHours >= 1) return $"{(int)span.TotalHours}h {span.Minutes}m";
        if (span.TotalMinutes >= 1) return $"{(int)span.TotalMinutes}m";
        return $"{Math.Max(1, (int)span.TotalSeconds)}s";
    }

    public static string Relative(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var at)) return "";
        var age = Now() - at;
        return age < TimeSpan.FromSeconds(10) ? "just now" : Duration(age) + " ago";
    }

    public static string Clock(DateTimeOffset at) => at.ToLocalTime().ToString("h:mm tt", CultureInfo.CurrentCulture);

    public static string ResetShort(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var reset)) return "";
        var left = reset - Now();
        if (left <= TimeSpan.Zero) return "due";
        return left < TimeSpan.FromDays(1) ? Clock(reset) : Duration(left);
    }

    public static string[] ResetFallbacks(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var reset)) return Array.Empty<string>();
        var left = reset - Now();
        if (left <= TimeSpan.Zero) return Array.Empty<string>();
        if (left >= TimeSpan.FromDays(1)) return new[] { $"{(int)left.TotalDays}d" };
        return left >= TimeSpan.FromHours(1) ? new[] { Duration(left), $"{(int)left.TotalHours}h" } : new[] { Duration(left) };
    }

    public static string ResetLong(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var reset)) return "No reset reported";
        var left = reset - Now();
        return "Resets " + reset.ToLocalTime().ToString("ddd, MMM d, h:mm tt", CultureInfo.CurrentCulture) + " · " + (left <= TimeSpan.Zero ? "due" : Duration(left));
    }

    public static string NextAvailable(string? timestamp)
    {
        if (!DateTimeOffset.TryParse(timestamp, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var next)) return "";
        return "Next available " + next.ToLocalTime().ToString("MMM d, h:mm tt", CultureInfo.CurrentCulture);
    }

    public static DateTimeOffset? PendingReset(DashboardAccount account, QuotaWindow window)
    {
        if (window.Key == "session_reset_allowance") return null;
        if (window.Unlimited || window.Enabled == false || window.Kind is "balance" or "extra_usage" or "spend") return null;
        if (!DateTimeOffset.TryParse(window.ResetAt, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var reset)) return null;
        if (window.ResetPassed == true) return reset;
        if (reset > Now()) return null;
        var sampled = window.SampledAt ?? account.SampledAt;
        return DateTimeOffset.TryParse(sampled, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var at) && at >= reset ? null : reset;
    }

    public static string ResetAt(DateTimeOffset reset) => "Reset at " + ResetWhen(reset);

    private static string ResetWhen(DateTimeOffset reset)
    {
        var local = reset.ToLocalTime();
        return local.Date == Now().ToLocalTime().Date ? Clock(reset) : local.ToString("MMM d, h:mm tt", CultureInfo.CurrentCulture);
    }

    public static string ResetPendingLong(DateTimeOffset reset) => "Reset at " + reset.ToLocalTime().ToString("ddd, MMM d, h:mm tt", CultureInfo.CurrentCulture) + " · new reading pending";

    public static string[] PendingForms(DateTimeOffset reset)
    {
        var when = ResetWhen(reset);
        return new[] { $"Reset at {when} · new reading pending", $"Reset at {when} · pending", $"Reset {when} · pending", $"Reset at {when}", "New reading pending", "Pending" };
    }

    public static string Percent(double value) => Decimal2(value) + "%";

    public static string Counting(double value, double target)
    {
        var places = Places(Percent(target));
        var words = Percent(RoundedValue(value, places));
        if (places == 0) return words;
        var number = words.TrimEnd('%');
        var have = Places(number);
        if (have >= places) return words;
        return number + (have == 0 ? "." : "") + new string('0', places - have) + "%";
    }

    private static double RoundedValue(double value, int places)
    {
        if (!double.IsFinite(value)) return value;
        var (whole, fraction) = ShortestDigits(Math.Abs(value));
        (whole, fraction) = RoundedDigits(whole, fraction, places);
        var text = fraction.Length == 0 ? whole : whole + "." + fraction;
        var magnitude = double.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out var exact) ? exact : Math.Abs(value);
        return double.IsNegative(value) ? -magnitude : magnitude;
    }

    public static int Places(string words)
    {
        var dot = words.IndexOf('.');
        if (dot < 0) return 0;
        var places = 0;
        for (var index = dot + 1; index < words.Length && char.IsDigit(words[index]); index++) places++;
        return places;
    }

    public static string TrayTooltip(AccountDashboard? dashboard, bool stale = false, bool configured = true, string? signInState = null)
    {
        const string name = "AI Account Center";
        if (!configured) return name + " · " + (string.IsNullOrEmpty(signInState) ? "Not paired" : signInState);
        var codex = dashboard is null || dashboard.Hidden.Contains("codex") ? Array.Empty<DashboardAccount>()
            : dashboard.ShownAccounts.Where(account => account.Provider == "codex").Take(2).ToArray();
        var account = codex.Length == 1 ? codex[0] : null;
        var weekly = account is null ? null : CodexPrimaryWindows(account).FirstOrDefault(window => window.Key == "seven_day");
        string text = name;
        if (account is not null && weekly is not null && PendingReset(account, weekly) is not null)
            text = $"{name} · Codex: {(account.Email ?? account.Label).Split('@')[0]}, weekly reset, new reading pending";
        else if (account is not null && weekly?.DisplayPercent is double used)
        {
            var left = Math.Max(0, 100 - used);
            var who = (account.Email ?? account.Label).Split('@')[0];
            text = $"{name} · Codex: {who}, {Percent(left)} weekly left";
        }
        if (stale) text += " · last sample";
        return text.Length <= 127 ? text : text[..126] + "…";
    }
}
