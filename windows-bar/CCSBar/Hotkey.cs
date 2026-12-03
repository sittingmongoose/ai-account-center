using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Interop;

namespace CCSBar;

public sealed class Hotkey : IDisposable
{
    public const string Display = "Ctrl+Alt+A";
    private const int Id = 0xAAC1, WmHotkey = 0x0312;
    private const uint ModAlt = 0x1, ModControl = 0x2, ModNoRepeat = 0x4000, KeyA = 0x41;
    private HwndSource? source;
    public bool Registered { get; private set; }
    public int LastError { get; private set; }
    public bool InUseElsewhere => !Registered && LastError == 1409;
    public event Action? Pressed;

    public bool Register()
    {
        if (Registered) return true;
        source ??= new HwndSource(new HwndSourceParameters("AI Account Center hotkey") { WindowStyle = unchecked((int)0x80000000), ExtendedWindowStyle = 0x80, Width = 0, Height = 0, PositionX = -32000, PositionY = -32000 });
        source.AddHook(Hook);
        Registered = RegisterHotKey(source.Handle, Id, ModControl | ModAlt | ModNoRepeat, KeyA);
        LastError = Registered ? 0 : Marshal.GetLastWin32Error();
        if (!Registered) source.RemoveHook(Hook);
        return Registered;
    }

    public void Unregister()
    {
        if (source is null || !Registered) return;
        UnregisterHotKey(source.Handle, Id);
        source.RemoveHook(Hook);
        Registered = false;
    }

    private IntPtr Hook(IntPtr hwnd, int message, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (message == WmHotkey && wParam.ToInt32() == Id) { handled = true; Pressed?.Invoke(); }
        return IntPtr.Zero;
    }

    public void Dispose() { Unregister(); source?.Dispose(); }

    [DllImport("user32.dll", SetLastError = true)] private static extern bool RegisterHotKey(IntPtr hwnd, int id, uint modifiers, uint key);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool UnregisterHotKey(IntPtr hwnd, int id);
}

public static class StartupTask
{
    public const string Name = "AI Account Center";

    public static async Task<bool?> Enabled()
    {
        var output = await Run("/Query", "/TN", Name, "/XML");
        if (output is null) return null;
        var settings = output.IndexOf("<Settings>", StringComparison.Ordinal);
        var end = output.IndexOf("</Settings>", StringComparison.Ordinal);
        if (settings < 0 || end < settings) return true;
        var start = output.IndexOf("<Enabled>", settings, end - settings, StringComparison.Ordinal);
        if (start < 0) return true;
        return !output.AsSpan(start + 9).TrimStart().StartsWith("false", StringComparison.OrdinalIgnoreCase);
    }

    public static async Task<bool> Set(bool enabled) => await Run("/Change", "/TN", Name, enabled ? "/ENABLE" : "/DISABLE") is not null;

    private static Task<string?> Run(params string[] arguments)
    {
        var info = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "schtasks.exe")) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
        foreach (var argument in arguments) info.ArgumentList.Add(argument);
        return ReadProcess(info, TimeSpan.FromSeconds(10));
    }

    internal static Task<string?> ReadProcess(ProcessStartInfo info, TimeSpan timeout) => Task.Run(async () =>
    {
        try
        {
            using var deadline = new CancellationTokenSource(timeout);
            using var process = Process.Start(info)!;
            var output = process.StandardOutput.ReadToEndAsync(deadline.Token);
            var errors = process.StandardError.ReadToEndAsync(deadline.Token);
            try { await Task.WhenAll(output, errors, process.WaitForExitAsync(deadline.Token)).WaitAsync(deadline.Token); }
            catch (OperationCanceledException) { try { process.Kill(entireProcessTree: true); } catch { } return null; }
            return process.ExitCode == 0 ? await output : null;
        }
        catch { return null; }
    });
}
