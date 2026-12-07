using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace CCSBar;

internal enum DashboardRequestKind { General, Usage, ClaudeOpen }

public sealed class DashboardClient : IDisposable
{
    private readonly ConnectionSettings settings;
    private readonly HttpClient http;
    private readonly SemaphoreSlim loginGate = new(1, 1);
    private DateTimeOffset lastLoginAttempt = DateTimeOffset.MinValue;
    private readonly Uri origin;
    private volatile string? deviceToken;
    public Uri BaseURL => origin;
    public bool Paired => deviceToken is not null;

    public DashboardClient(ConnectionSettings settings)
    {
        this.settings = settings;
        origin = settings.Validate();
        deviceToken = settings.IsPaired ? settings.DeviceToken : null;
        var handler = new HttpClientHandler { CookieContainer = new CookieContainer(), AllowAutoRedirect = false, UseCookies = !settings.IsPaired };
        http = new HttpClient(handler) { BaseAddress = origin, Timeout = TimeSpan.FromSeconds(90) };
        http.DefaultRequestHeaders.Add("Origin", origin.GetLeftPart(UriPartial.Authority));
        http.DefaultRequestHeaders.Add("Accept", "application/json");
        http.DefaultRequestHeaders.Add("User-Agent", "CCSBar-Windows/1.0");
    }

    public async Task<AccountDashboard> Dashboard(bool refresh)
    {
        var dashboard = await Request<AccountDashboard>(HttpMethod.Get,
            "api/accounts/dashboard?platform=windows&refresh=" + (refresh ? "true" : "false"), requestKind: DashboardRequestKind.Usage);
        if (!SupportedDashboard(dashboard))
            throw new InvalidOperationException("The dashboard API version is not supported by this AI Account Center.");
        return dashboard;
    }

    internal Task<TrayCards> GetTrayCards(CancellationToken cancel) =>
        Request<TrayCards>(HttpMethod.Get, "api/status/cards", cancel: cancel);

    internal static bool SupportedDashboard(AccountDashboard dashboard) =>
        dashboard.SchemaVersion == 1 && dashboard.Accounts is not null;

    public async Task<ClaudeOpenStart> OpenClaude(string profile, string platform)
    {
        if (!Formatting.IsSafeClaudeProfile(profile) || platform is not ("mac" or "windows"))
            throw new ArgumentException("Choose a configured Claude account.");
        var path = "api/claude/desktop-profiles/" + Uri.EscapeDataString(profile) + "/open";
        object body = new { platform };
        var response = await Send(HttpMethod.Post, path, body, prefer: RespondAsync);
        if (response.StatusCode == HttpStatusCode.Unauthorized)
        {
            if (Paired) { using (response) throw await DeviceSignedOutException.From(response); }
            response.Dispose();
            await Login();
            response = await Send(HttpMethod.Post, path, body, prefer: RespondAsync);
        }
        using (response)
        {
            var reply = await Decode<ClaudeOpenReply>(response, requestKind: DashboardRequestKind.ClaudeOpen);
            return new ClaudeOpenStart(response.StatusCode == HttpStatusCode.Accepted, reply.OperationId ?? "");
        }
    }

    public async Task<IReadOnlyList<ClaudeDesktopProfile>> ClaudeDesktopProfiles()
    {
        var list = await Request<ClaudeDesktopProfileList>(HttpMethod.Get, "api/claude/desktop-profiles");
        return list.Profiles;
    }

    public async Task<DeviceRecord> DeviceMe()
    {
        if (!Paired) throw new InvalidOperationException("This tray is not paired.");
        return await Request<DeviceRecord>(HttpMethod.Get, "api/auth/devices/me");
    }

    public async Task<RotatedKey?> Rotate()
    {
        if (!Paired) throw new InvalidOperationException("This tray is not paired.");
        using var response = await Send(HttpMethod.Post, "api/auth/devices/me/rotate", null);
        if (response.StatusCode == HttpStatusCode.Unauthorized) throw await DeviceSignedOutException.From(response);
        var answer = await AuthApi.Read(response);
        if (response.StatusCode == HttpStatusCode.Forbidden && answer.Code == "secure_transport_required") return null;
        if (!answer.Ok) throw new InvalidOperationException("The device key could not be rotated now. The current key keeps working.");
        var token = answer.Text("token");
        if (!DeviceTokenFormat.IsToken(token)) throw new InvalidOperationException("The dashboard returned an unreadable device key.");
        return new RotatedKey(token!, answer.Text("rotateAfter"));
    }

    public async Task<bool> Disconnect()
    {
        if (!Paired) return true;
        using var response = await Send(HttpMethod.Delete, "api/auth/devices/me", null);
        if (response.StatusCode == HttpStatusCode.NoContent) return true;
        if (response.StatusCode == HttpStatusCode.Unauthorized)
        {
            return await DeviceSignedOutException.From(response) is DeviceSignedOutException { IsDeviceCode: true };
        }
        return false;
    }

    public void UseToken(string token)
    {
        if (!DeviceTokenFormat.IsToken(token)) throw new ArgumentException("The device key is not valid.");
        deviceToken = token;
    }

    private async Task<T> Request<T>(HttpMethod method, string path, object? body = null, DashboardRequestKind requestKind = DashboardRequestKind.General, CancellationToken cancel = default)
    {
        using var first = await Send(method, path, body, cancel);
        if (first.StatusCode == HttpStatusCode.Unauthorized && Paired) throw await DeviceSignedOutException.From(first);
        if (first.StatusCode != HttpStatusCode.Unauthorized) return await Decode<T>(first, requestKind);
        await Login(cancel);
        using var second = await Send(method, path, body, cancel);
        return await Decode<T>(second, requestKind);
    }

    public async Task Verify(TimeSpan timeout, CancellationToken cancel)
    {
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(timeout);
        try
        {
            using (var login = await Send(HttpMethod.Post, "api/auth/login", new { username = settings.Username, password = settings.Password }, limit.Token))
                if (!login.IsSuccessStatusCode) throw new ConnectionCheckException(LoginFailure(login.StatusCode));
            using var read = await Send(HttpMethod.Get, "api/accounts/settings", null, limit.Token);
            if (read.StatusCode == HttpStatusCode.Unauthorized) throw new ConnectionCheckException("The dashboard accepted the sign-in but did not keep the session. Try again.");
            if (!read.IsSuccessStatusCode || !IsRefreshSettings(await read.Content.ReadAsStringAsync(limit.Token)))
                throw new ConnectionCheckException(NotTheDashboard);
            lastLoginAttempt = DateTimeOffset.MinValue;
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { throw new ConnectionCheckException("The dashboard took too long to answer."); }
        catch (HttpRequestException) { throw new ConnectionCheckException("Could not reach a dashboard at that address."); }
    }

    private const string NotTheDashboard = "That address answered, but not as an AI Account Center dashboard.";

    internal static string LoginFailure(HttpStatusCode status) => status switch
    {
        HttpStatusCode.Unauthorized => "The dashboard did not accept that username and password.",
        HttpStatusCode.TooManyRequests => "The dashboard is limiting sign-in attempts. Wait 15 minutes, then try again.",
        HttpStatusCode.BadRequest => "The dashboard rejected this sign-in. Check that its password sign-in is set up.",
        HttpStatusCode.Forbidden => "The dashboard rejected a sign-in from this address. Check the address.",
        HttpStatusCode.NotFound or HttpStatusCode.MethodNotAllowed => NotTheDashboard,
        _ when (int)status is >= 300 and < 400 => NotTheDashboard,
        _ => "The dashboard could not check this sign-in. Try again."
    };

    private static bool IsRefreshSettings(string body)
    {
        try
        {
            using var json = JsonDocument.Parse(body);
            return json.RootElement.ValueKind == JsonValueKind.Object && json.RootElement.TryGetProperty("refreshIntervalSeconds", out var interval) && interval.ValueKind == JsonValueKind.Number;
        }
        catch (JsonException) { return false; }
    }

    private const string RespondAsync = "respond-async";

    private Task<HttpResponseMessage> Send(HttpMethod method, string path, object? body, CancellationToken cancel = default, string? prefer = null)
    {
        var request = new HttpRequestMessage(method, path);
        if (body is not null) request.Content = new StringContent(JsonSerializer.Serialize(body, Formatting.Json), Encoding.UTF8, "application/json");
        if (prefer is not null) request.Headers.TryAddWithoutValidation("Prefer", prefer);
        if (deviceToken is { } token) request.Headers.Authorization = new System.Net.Http.Headers.AuthenticationHeaderValue("Bearer", token);
        return SendAndDispose(request, cancel);
    }

    private async Task<HttpResponseMessage> SendAndDispose(HttpRequestMessage request, CancellationToken cancel)
    {
        using (request)
        {
            await LocalNetwork.RequireLocalHTTP(origin);
            return await http.SendAsync(request, HttpCompletionOption.ResponseContentRead, cancel);
        }
    }

    private async Task Login(CancellationToken cancel = default)
    {
        if (Paired) throw new InvalidOperationException("Dashboard sign-in needs attention. Check Settings.");
        await loginGate.WaitAsync(cancel);
        try
        {
            if (DateTimeOffset.UtcNow - lastLoginAttempt < TimeSpan.FromMinutes(5))
                throw new InvalidOperationException("Dashboard sign-in needs attention. Check Connection, then try again.");
            lastLoginAttempt = DateTimeOffset.UtcNow;
            using var response = await Send(HttpMethod.Post, "api/auth/login", new { username = settings.Username, password = settings.Password }, cancel);
            if (!response.IsSuccessStatusCode)
                throw new InvalidOperationException(response.StatusCode == HttpStatusCode.TooManyRequests
                    ? "Dashboard sign-in is temporarily rate limited. Try again later."
                    : "Dashboard sign-in failed. Check Connection.");
            lastLoginAttempt = DateTimeOffset.MinValue;
        }
        finally { loginGate.Release(); }
    }

    internal static async Task<T> Decode<T>(HttpResponseMessage response, DashboardRequestKind requestKind = DashboardRequestKind.General)
    {
        if (!response.IsSuccessStatusCode)
        {
            string? publicCode = null;
            if (requestKind is DashboardRequestKind.ClaudeOpen)
            {
                try
                {
                    using var body = JsonDocument.Parse(await response.Content.ReadAsStringAsync());
                    if (body.RootElement.ValueKind == JsonValueKind.Object)
                    {
                        if (body.RootElement.TryGetProperty("code", out var code) && code.ValueKind == JsonValueKind.String) publicCode = code.GetString();
                    }
                }
                catch (JsonException) { }
            }
            throw new InvalidOperationException(PublicError(response.StatusCode, requestKind, publicCode));
        }
        try
        {
            await using var stream = await response.Content.ReadAsStreamAsync();
            var parsed = await JsonSerializer.DeserializeAsync<T>(stream, Formatting.Json);
            return parsed is null ? throw new JsonException() : parsed;
        }
        catch (JsonException) { throw new InvalidOperationException("The dashboard returned an unreadable accounts response."); }
    }

    private static string PublicError(HttpStatusCode status, DashboardRequestKind kind, string? code)
    {
        if (kind == DashboardRequestKind.ClaudeOpen)
        {
            if (status == HttpStatusCode.Conflict && code == "history_unconfirmed") return ClaudeOpenFlow.HistoryUnconfirmed;
            if (status is HttpStatusCode.BadGateway or HttpStatusCode.ServiceUnavailable) return "Claude could not be opened on the selected computer. Check its profile setup and connection.";
            if (status == HttpStatusCode.NotFound) return "The selected Claude profile is not available on that computer.";
        }
        return status switch
        {
            HttpStatusCode.Unauthorized => "Dashboard sign-in needs attention. Check Settings.",
            HttpStatusCode.Forbidden => "The dashboard rejected this action. Check the connection origin.",
            HttpStatusCode.NotFound => "The requested account action is not available on this server.",
            HttpStatusCode.Conflict => "Another account action is running. Try again when it finishes.",
            HttpStatusCode.TooManyRequests => "The dashboard is limiting requests. Wait before trying again.",
            HttpStatusCode.RequestTimeout or HttpStatusCode.GatewayTimeout => "The dashboard took too long to respond. Try Refresh.",
            HttpStatusCode.BadGateway or HttpStatusCode.ServiceUnavailable => "The requested account service is unavailable. Try Refresh.",
            HttpStatusCode.BadRequest or HttpStatusCode.UnsupportedMediaType or HttpStatusCode.UnprocessableEntity => "The dashboard rejected this request. Refresh and try again.",
            _ => kind == DashboardRequestKind.Usage ? "Usage could not be refreshed. Try Refresh." : "The dashboard could not complete this request. Try again later."
        };
    }

    public void Dispose() { http.Dispose(); loginGate.Dispose(); }
}

public sealed class DeviceRecord
{
    public string Id { get; set; } = "";
    public string? Name { get; set; }
    public string? Platform { get; set; }
    public string? PairedAt { get; set; }
    public string? RotateAfter { get; set; }
    public string? IdleExpiresAt { get; set; }
}

public sealed record RotatedKey(string Token, string? RotateAfter);

public sealed class DeviceSignedOutException : Exception
{
    public string Code { get; }
    public string? RevokedReason { get; }
    public string? RevokedAt { get; }
    public string? RevokedBy { get; }
    public bool IsDeviceCode => Code is "device_revoked" or "device_expired" or "invalid_token";

    public DeviceSignedOutException(string code, string? reason = null, string? at = null, string? by = null)
        : base(code == "device_expired" ? "This tray's device key expired. Pair it again." : "This tray was signed out. Pair it again.")
    { Code = code; RevokedReason = reason; RevokedAt = at; RevokedBy = by; }

    public static async Task<Exception> From(HttpResponseMessage response)
    {
        var answer = await AuthApi.Read(response);
        if (answer.Code is "device_revoked" or "device_expired" or "invalid_token")
        {
            var by = answer.Text("revokedBy");
            return new DeviceSignedOutException(answer.Code, answer.Text("revokedReason"), answer.Text("revokedAt"), by is { Length: > 0 and <= 64 } ? by : null);
        }
        return new InvalidOperationException("Dashboard sign-in needs attention. Check Settings.");
    }
}

public sealed class ConnectionCheckException : Exception
{
    public ConnectionCheckException(string message) : base(message) { }
}
