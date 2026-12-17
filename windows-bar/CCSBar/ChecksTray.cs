using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Threading;

namespace CCSBar;

public static partial class Checks
{
    private const int WmActivate = 0x0006;

    [DllImport("user32.dll")] private static extern IntPtr SendMessage(IntPtr window, int message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();

    private static void Activation(Window window, bool active) =>
        SendMessage(new WindowInteropHelper(window).Handle, WmActivate, active ? 1 : 0, IntPtr.Zero);

    private static Task Drained(Window window) => window.Dispatcher.InvokeAsync(() => { }, DispatcherPriority.ContextIdle).Task;

    private static void TrayToggle(MainWindow window) => window.Dispatcher.BeginInvoke(new Action(async () => await window.TogglePopup()));

    private static double Ms(Stopwatch watch) => Math.Round(watch.Elapsed.TotalMilliseconds, 1);

    private static async Task OpenSettled(MainWindow window)
    {
        if (window.IsVisible) { window.HidePopup(); await Drained(window); }
        window.ShowPanel();
        await Drained(window);
        Activation(window, true);
    }

    private sealed class TraceReader(string path)
    {
        private int seen;
        public List<string> All { get; } = new();

        public string Next()
        {
            var lines = File.Exists(path) ? File.ReadAllLines(path).Select(line => line.Length > 13 ? line[13..] : line).ToArray() : Array.Empty<string>();
            var fresh = lines.Skip(seen).ToArray();
            seen = lines.Length; All.AddRange(fresh);
            return string.Join(" | ", fresh);
        }
    }

    private static async Task TrayDismissChecks(CheckReport report)
    {
        var trace = Path.Combine(Path.GetTempPath(), "aac-tray-dismiss-" + Guid.NewGuid().ToString("N") + ".log");
        var previousTrace = Environment.GetEnvironmentVariable("AAC_TRAY_TRACE");
        Environment.SetEnvironmentVariable("AAC_TRAY_TRACE", trace);
        var lines = new TraceReader(trace);
        MainWindow? window = null; Window? other = null;
        try
        {
            var fixture = FixtureRender.LoadFixture(out _);
            var create = Stopwatch.StartNew();
            using (new TrayIcon()) report.Measurements["tray_icon_create_ms"] = Ms(create);
            create.Restart();
            window = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false);
            report.Measurements["tray_panel_create_ms"] = Ms(create);
            window.SimulateHideForCheck();
            window.ApplyDashboardSample(fixture);
            lines.Next();

            var firstOpen = Stopwatch.StartNew();
            TrayToggle(window);
            await Drained(window);
            report.Measurements["tray_first_open_settled_ms"] = Ms(firstOpen);
            var handle = new WindowInteropHelper(window).Handle;
            report.Notes["tray_harness_activation"] = "active=" + window.IsActive + " foreground=" + (GetForegroundWindow() == handle);
            report.Checks["tray_click_opens_a_hidden_panel"] = window.IsVisible;
            report.Notes["tray_click_opens_a_hidden_panel"] = lines.Next();

            window.HidePopup(); await Drained(window);
            window.ApplyDashboardSample(fixture);
            lines.Next();
            var reopen = Stopwatch.StartNew();
            window.ShowPanel();
            report.Measurements["tray_reopen_show_ms"] = Ms(reopen);
            Activation(window, true);
            Activation(window, false);
            await Drained(window);
            report.Measurements["tray_reopen_settled_ms"] = Ms(reopen);
            report.Checks["opening_focus_change_does_not_hide_the_panel"] = window.IsVisible;
            report.Notes["opening_focus_change_does_not_hide_the_panel"] = lines.Next();

            if (window.IsVisible) { window.HidePopup(); await Drained(window); }
            lines.Next();
            window.ShowPanel();
            Activation(window, true);
            TrayToggle(window);
            await Drained(window);
            report.Checks["click_queued_while_opening_does_not_hide_the_panel"] = window.IsVisible;
            report.Notes["click_queued_while_opening_does_not_hide_the_panel"] = lines.Next();

            await OpenSettled(window); lines.Next();
            Activation(window, false);
            await Drained(window);
            report.Checks["click_elsewhere_hides_the_open_panel"] = !window.IsVisible;
            report.Notes["click_elsewhere_hides_the_open_panel"] = lines.Next();

            await OpenSettled(window); lines.Next();
            TrayToggle(window);
            await Drained(window);
            report.Checks["toggle_closes_the_open_active_panel"] = !window.IsVisible;
            report.Notes["toggle_closes_the_open_active_panel"] = lines.Next();

            await OpenSettled(window); lines.Next();
            Activation(window, false);
            TrayToggle(window);
            await Drained(window);
            report.Checks["tray_press_and_release_close_the_panel_without_reopening"] = !window.IsVisible;
            report.Notes["tray_press_and_release_close_the_panel_without_reopening"] = lines.Next();

            await OpenSettled(window); lines.Next();
            window.EscapeForCheck();
            await Drained(window);
            report.Checks["escape_hides_the_open_panel"] = !window.IsVisible;
            report.Notes["escape_hides_the_open_panel"] = lines.Next();

            other = new Window { Width = 40, Height = 40, Left = -400, Top = -400, ShowInTaskbar = false, WindowStyle = WindowStyle.None, ShowActivated = true };
            other.Show();
            if (window.IsVisible) { window.HidePopup(); await Drained(window); }
            lines.Next();
            window.ShowPanel();
            var activeAfterShow = window.IsActive;
            var otherTook = other.Activate();
            var activeAfterOther = window.IsActive;
            await Drained(window);
            report.Notes["tray_real_activation_probe"] = "panel active after show=" + activeAfterShow + ", other activate=" + otherTook + ", panel active after other=" + activeAfterOther
                + ", panel visible after drain=" + window.IsVisible + ", panel active after drain=" + window.IsActive + " | " + lines.Next();

            var all = lines.All;
            bool Has(string pattern) => all.Any(line => Regex.IsMatch(line, pattern));
            report.Checks["trace_names_each_toggle_decision_and_reason"] = Has("^toggle opens$") && Has("^toggle kept open: panel is opening$")
                && Has("^toggle hides: panel open and active$") && Has("^toggle ignored: this click's press hid the panel$");
            report.Checks["trace_names_each_deactivation_with_its_foreground_and_outcome"] = Has("^panel deactivated, foreground .+, kept: panel is opening$")
                && Has("^panel deactivated, foreground .+, hiding$");
            report.Checks["trace_names_the_activation_result_and_foreground"] = Has("^panel activate (granted|refused), foreground .+$")
                && Has("^panel opened (active|inactive, activate (granted|refused), foreground .+)$");
        }
        catch (Exception error)
        {
            report.Checks["tray_dismiss_checks_completed"] = false;
            report.Notes["tray_dismiss_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally
        {
            Environment.SetEnvironmentVariable("AAC_TRAY_TRACE", previousTrace);
            other?.Close();
            if (window is not null) { window.AllowClose = true; window.Close(); }
            try { File.Delete(trace); } catch { }
        }
    }
}
