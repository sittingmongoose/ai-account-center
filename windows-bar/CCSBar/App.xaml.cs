using System;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;

namespace CCSBar;

public partial class App : System.Windows.Application
{
    private TrayIcon? tray;
    private Hotkey? hotkey;
    private Mutex? instance;
    private EventWaitHandle? showRequest;
    private RegisteredWaitHandle? showListener;
    private bool ownsInstance;
    private Preferences preferences = new();

    internal void RegisterTheme()
    {
        foreach (var key in Theme.Tokens.Keys)
        {
            var brush = new SolidColorBrush(Theme.Color(key, Theme.IsDark)); brush.Freeze();
            Resources[key] = brush;
        }
        if (!themeHooked) { Theme.Changed += RegisterTheme; themeHooked = true; }
    }
    private bool themeHooked;

    protected override async void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        if (StartupArguments.Validate(e.Args) is { } argumentError)
        {
            Refuse(argumentError);
            Shutdown(1);
            return;
        }
        try
        {
            var args = e.Args;
            if (args.Length > 0 && args[0] == "--configure-stdin")
            {
                var input = await Console.In.ReadToEndAsync();
                if (input.Length > 16_384) throw new ArgumentException("Connection input is too large.");
                var settings = JsonSerializer.Deserialize<ConnectionSettings>(input, Formatting.Json) ?? throw new ArgumentException("Invalid connection settings.");
                var paired = await Pairing.ConfigureAsync(settings, SecureStore.SettingsPath);
                Console.WriteLine(paired ? "Dashboard connection paired; the device key is stored with current-user DPAPI." : "Dashboard connection stored with current-user DPAPI.");
                Shutdown(0); return;
            }
            preferences = Preferences.Load();
            Theme.Apply(preferences.Mode, animate: false);
            RegisterTheme();
            if (args.Length > 2 && args[0] == "--e2e")
            {
                var report = await E2E.Run(args[1], args[2]);
                WriteReport(Path.Combine(args[2], "e2e-" + args[1] + ".json"), report);
                Shutdown(report.Passed ? 0 : 1); return;
            }
            if (args.Length > 1 && args[0] is "--check" or "--check-live")
            {
                var report = args[0] == "--check-live" ? await Checks.Live() : await Checks.Run();
                WriteReport(args[1], report);
                Shutdown(report.Passed ? 0 : 1); return;
            }
            if (args.Length > 1 && args[0] == "--render-fixture")
            {
                CheckReport report;
                try { report = await FixtureRender.Run(this, args[1], args.Length > 2 ? args[2] : null); }
                catch (Exception error)
                {
                    Directory.CreateDirectory(args[1]);
                    File.WriteAllText(Path.Combine(args[1], "render-error.txt"), error.ToString());
                    report = new CheckReport();
                }
                WriteReport(Path.Combine(args[1], "render-checks" + (args.Length > 2 ? "-" + args[2] : "") + ".json"), report);
                Shutdown(report.Passed ? 0 : 1); return;
            }
            if (args.Length > 1 && args[0] == "--render-proof")
            {
                Motion.Enabled = false;
                var proof = new MainWindow(preferences);
                MainWindow = proof;
                proof.Show();
                await proof.Refresh(false);
                proof.UpdateLayout();
                await Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.Loaded);
                proof.UpdateLayout();
                await Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.ApplicationIdle);
                FixtureRender.SavePng(proof, args[1]);
                proof.AllowClose = true;
                Shutdown(0); return;
            }

            var background = args.Contains("--background");
            instance = new Mutex(true, "Local\\CCSBar-Windows-v1", out ownsInstance);
            showRequest = new EventWaitHandle(false, EventResetMode.AutoReset, "Local\\CCSBar-Windows-show-v1");
            if (!ownsInstance)
            {
                Trace(background ? "background start, tray already running" : "handing over to the running tray");
                if (!background) { AllowSetForegroundWindow(-1); showRequest.Set(); }
                Shutdown(0); return;
            }
            Trace("instance owner");
            var window = new MainWindow(preferences); MainWindow = window;
            window.QuitRequested = Quit;
            Trace("window created");
            CreateTray(window);
            Trace("tray created");
            CreateHotkey(window);
            Trace("hotkey " + (hotkey?.Registered == true ? "registered" : preferences.Hotkey ? "not registered, error " + hotkey?.LastError : "off"));
            SystemEvents.UserPreferenceChanged += OnUserPreferenceChanged;
            showListener = ThreadPool.RegisterWaitForSingleObject(showRequest,
                (_, _) => Dispatcher.BeginInvoke(new Action(async () => { Trace("show request"); await window.OpenPopup(); })), null, Timeout.Infinite, false);
            Trace("listening");
            if (window.IsConfigured)
            {
                if (background) await window.Refresh(false);
                else await window.OpenPopup();
                try { await window.MigrateIfDue(); } catch (Exception error) { Trace("migration skipped: " + error.GetType().Name); }
            }
            else await window.OpenPopup();
        }
        catch (Exception failure)
        {
            Trace("startup failed: " + failure.GetType().Name);
            if (e.Args.Length > 0 && e.Args[0].StartsWith("--", StringComparison.Ordinal) && e.Args[0] != "--background") { Shutdown(1); return; }
            Directory.CreateDirectory(SecureStore.StateDirectory);
            File.WriteAllText(Path.Combine(SecureStore.StateDirectory, "startup-status.txt"), "AI Account Center startup failed. Check the connection or reinstall AI Account Center.");
            Shutdown(1);
        }
    }

    private void CreateTray(MainWindow window)
    {
        tray = new TrayIcon();
        ToggleOnClick(tray, window);
        tray.OpenRequested += () => Dispatcher.BeginInvoke(new Action(async () => await window.OpenPopup()));
        tray.DashboardRequested += () => Dispatcher.BeginInvoke(new Action(window.OpenDashboard));
        tray.RefreshRequested += () => Dispatcher.BeginInvoke(new Action(async () => await window.OpenPopup()));
        tray.SettingsRequested += () => Dispatcher.BeginInvoke(new Action(async () => await window.OpenPopup(settings: true)));
        tray.QuitRequested += () => Dispatcher.BeginInvoke(new Action(Quit));
        window.SampleChanged += () => tray?.SetTooltip(Formatting.TrayTooltip(window.Dashboard, window.IsStale, window.IsConfigured && window.SignInStatus is null, window.SignInStatus));
        tray.SetTooltip(Formatting.TrayTooltip(window.Dashboard, false, window.IsConfigured, window.SignInStatus));
        SetWindowIcon(window);
    }

    internal static void ToggleOnClick(TrayIcon tray, MainWindow window) =>
        tray.ToggleRequested += () => { var queuedAt = tray.ClickQueuedAt; window.Dispatcher.BeginInvoke(new Action(async () => await window.TogglePopup(queuedAt))); };

    private void CreateHotkey(MainWindow window)
    {
        hotkey = new Hotkey();
        hotkey.Pressed += () => Dispatcher.BeginInvoke(new Action(async () => await window.TogglePopup()));
        if (preferences.Hotkey) hotkey.Register();
        string State() => !preferences.Hotkey ? "off" : hotkey.Registered ? "registered" : hotkey.InUseElsewhere ? "in-use" : "unavailable";
        window.HotkeyState = State;
        window.SetHotkey = on =>
        {
            if (on) hotkey.Register(); else hotkey.Unregister();
            return State();
        };
    }

    private static void SetWindowIcon(Window window)
    {
        try
        {
            using var stream = TrayIcon.AppIconStream();
            window.Icon = BitmapFrame.Create(stream, BitmapCreateOptions.None, BitmapCacheOption.OnLoad);
        }
        catch {  }
    }

    private void OnUserPreferenceChanged(object sender, UserPreferenceChangedEventArgs e)
    {
        if (e.Category is not (UserPreferenceCategory.General or UserPreferenceCategory.Color or UserPreferenceCategory.VisualStyle)) return;
        Dispatcher.BeginInvoke(new Action(() =>
        {
            if (Theme.Mode == CCSBar.ThemeMode.Auto) Theme.Apply(CCSBar.ThemeMode.Auto, animate: true);
            tray?.ApplyTheme();
        }));
    }

    private static void WriteReport(string path, CheckReport report)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(path))!);
        File.WriteAllText(path, JsonSerializer.Serialize(report, new JsonSerializerOptions(Formatting.Json) { WriteIndented = true }));
        Console.WriteLine(report.Passed ? "AI Account Center checks passed." : "AI Account Center checks failed.");
    }

    public void Quit()
    {
        if (MainWindow is MainWindow window) window.AllowClose = true;
        Shutdown();
    }

    protected override void OnExit(ExitEventArgs e)
    {
        SystemEvents.UserPreferenceChanged -= OnUserPreferenceChanged;
        tray?.Dispose(); hotkey?.Dispose();
        showListener?.Unregister(null); showRequest?.Dispose();
        if (ownsInstance) instance?.ReleaseMutex(); instance?.Dispose();
        base.OnExit(e);
    }

    private static void Refuse(string message)
    {
        try
        {
            if (!Console.IsErrorRedirected) AttachConsole(-1);
            Console.Error.WriteLine(message);
        }
        catch { }
    }

    [DllImport("kernel32.dll")] private static extern bool AttachConsole(int processId);
    [DllImport("user32.dll")] private static extern bool AllowSetForegroundWindow(int processId);
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int capacity);

    internal static void Trace(string milestone) => Trace(() => milestone);

    internal static void Trace(Func<string> milestone)
    {
        var file = Environment.GetEnvironmentVariable("AAC_TRAY_TRACE");
        if (string.IsNullOrEmpty(file) || !Path.IsPathFullyQualified(file)) return;
        try { File.AppendAllText(file, DateTimeOffset.UtcNow.ToString("HH:mm:ss.fff") + " " + milestone() + Environment.NewLine); } catch { }
    }

    internal static string ForegroundOwner()
    {
        var window = GetForegroundWindow();
        if (window == IntPtr.Zero) return "none";
        GetWindowThreadProcessId(window, out var processId);
        var name = new System.Text.StringBuilder(256);
        GetClassName(window, name, name.Capacity);
        string process;
        try { using var owner = System.Diagnostics.Process.GetProcessById((int)processId); process = owner.ProcessName; }
        catch { process = "process " + processId; }
        return process + "/" + name;
    }
}

internal static class StartupArguments
{
    private static string Extra(string[] args, int allowed)
    {
        var extra = args[allowed];
        return extra.StartsWith("--", StringComparison.Ordinal) ? "Unknown option: " + extra : "Unexpected argument: " + extra;
    }

    internal static string? Validate(string[] args)
    {
        if (args.Length == 0) return null;
        switch (args[0])
        {
            case "--background":
                return args.Length == 1 ? null : Extra(args, 1);
            case "--configure-stdin":
                return args.Length == 1 ? null : Extra(args, 1);
            case "--e2e":
                if (args.Length < 3) return "Usage: AI Account Center --e2e <step> <dir>";
                return args.Length == 3 ? null : Extra(args, 3);
            case "--check":
            case "--check-live":
                if (args.Length < 2) return "Usage: AI Account Center " + args[0] + " <report>";
                return args.Length == 2 ? null : Extra(args, 2);
            case "--render-fixture":
                if (args.Length < 2) return "Usage: AI Account Center --render-fixture <dir> [light|dark]";
                if (args.Length > 3) return Extra(args, 3);
                if (args.Length == 3 && !args[2].Equals("light", StringComparison.OrdinalIgnoreCase)
                    && !args[2].Equals("dark", StringComparison.OrdinalIgnoreCase))
                    return "Unknown option: " + args[2];
                return null;
            case "--render-proof":
                if (args.Length < 2) return "Usage: AI Account Center --render-proof <png>";
                return args.Length == 2 ? null : Extra(args, 2);
            default:
                return "Unknown option: " + args[0];
        }
    }
}
