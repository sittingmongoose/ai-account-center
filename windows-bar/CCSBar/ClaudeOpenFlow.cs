using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;

namespace CCSBar;

public readonly record struct ClaudeOpenStart(bool Accepted, string OperationId);

public sealed record ClaudeOpenProgress(string Platform, string Text, bool Finished, bool Opened)
{
    public bool Running => !Finished;
}

public sealed record ClaudeOpenPolling
{
    public TimeSpan FastInterval { get; init; } = TimeSpan.FromSeconds(1);
    public TimeSpan SlowInterval { get; init; } = TimeSpan.FromSeconds(5);
    public TimeSpan SlowAfter { get; init; } = TimeSpan.FromSeconds(120);
    public TimeSpan Timeout { get; init; } = TimeSpan.FromSeconds(180);
}

public sealed class ClaudeOpenCoordinator
{
    private readonly HashSet<string> running = new(StringComparer.Ordinal);

    public bool TryStart(string profile) { lock (running) return running.Add(profile); }
    public void Finish(string profile) { lock (running) running.Remove(profile); }
    public bool IsRunning(string profile) { lock (running) return running.Contains(profile); }
}

public static class ClaudeOpenFlow
{
    public const string HistoryUnconfirmed = "History copy could not be confirmed. Claude was not opened.";
    public const string StillWorking = "Still working on the dashboard. Check again shortly.";
    public const string Starting = "Opening";
    public const string Unreachable = "Can't reach the dashboard. Try again.";

    public static string? TextFor(ClaudeOpenOperation operation) => operation.State switch
    {
        "checking" => "Copying history",
        "copying" => operation.ConfirmedCount is int confirmed && operation.TotalCount is int total
            ? $"Copying history {confirmed} of {total}"
            : "Copying history",
        "opening" => "Opening",
        "opened" => operation.ConfirmedCount is int copied && operation.TotalCount is int totalCount && copied >= 0 && copied < totalCount
            ? $"Opened · copied {copied} of {totalCount}" : "Opened",
        "failed" or "blocked_uncertain" => PublicMessage(operation.Message),
        _ => null
    };

    public static string PublicMessage(string? message) =>
        !string.IsNullOrEmpty(message) && message!.Length <= 300 && message.IndexOf('\n') < 0 && message.IndexOf('\r') < 0
            ? message
            : HistoryUnconfirmed;

    public static async Task<ClaudeOpenProgress?> Run(DashboardClient client, string profile, string platform,
        ClaudeOpenCoordinator coordinator, Func<ClaudeOpenProgress, Task> progress,
        ClaudeOpenPolling? polling = null, Func<DateTimeOffset>? now = null, Func<TimeSpan, Task>? sleep = null)
    {
        var plan = polling ?? new ClaudeOpenPolling();
        var clock = now ?? (() => DateTimeOffset.UtcNow);
        var wait = sleep ?? (async delay => await Task.Delay(delay));
        if (!coordinator.TryStart(profile)) return null;
        try
        {
            await progress(new ClaudeOpenProgress(platform, Starting, false, false));
            var start = await client.OpenClaude(profile, platform);
            if (!start.Accepted)
            {
                var done = new ClaudeOpenProgress(platform, "Opened", true, true);
                await progress(done);
                return done;
            }
            var began = clock();
            string? shown = null;
            while (true)
            {
                var elapsed = clock() - began;
                if (elapsed >= plan.Timeout)
                {
                    var gaveUp = new ClaudeOpenProgress(platform, StillWorking, true, false);
                    await progress(gaveUp);
                    return gaveUp;
                }
                await wait(elapsed < plan.SlowAfter ? plan.FastInterval : plan.SlowInterval);
                IReadOnlyList<ClaudeDesktopProfile> profiles;
                try { profiles = await client.ClaudeDesktopProfiles(); }
                catch (DeviceSignedOutException) { throw; }
                catch (NotLocalNetworkException) { throw; }
                catch { continue; }
                var operation = profiles.Where(candidate => candidate.Id == profile).Select(candidate => candidate.OpenOperation)
                    .FirstOrDefault(candidate => candidate is not null && candidate.Platform == platform
                        && (start.OperationId.Length == 0 || candidate.Id == start.OperationId));
                if (operation is null) continue;
                if (operation.IsTerminal)
                {
                    var ended = new ClaudeOpenProgress(platform, TextFor(operation) ?? HistoryUnconfirmed, true, operation.IsOpened);
                    await progress(ended);
                    return ended;
                }
                var text = TextFor(operation);
                if (text is not null && text != shown)
                {
                    shown = text;
                    await progress(new ClaudeOpenProgress(platform, text, false, false));
                }
            }
        }
        finally { coordinator.Finish(profile); }
    }
}
