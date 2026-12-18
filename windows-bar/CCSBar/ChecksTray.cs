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
    [DllImport("user32.dll")] private static extern IntPtr SetActiveWindow(IntPtr window);

    private static IntPtr Handle(Window window) => new WindowInteropHelper(window).Handle;

    private static MainWindow FreshPanel(AccountDashboard fixture)
    {
        var panel = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false) { AllowClose = true };
        panel.SimulateHideForCheck();
        panel.ApplyDashboardSample(fixture);
        return panel;
    }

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
        await Dispatcher.CurrentDispatcher.InvokeAsync(() => { }, DispatcherPriority.ContextIdle);
        var trace = Path.Combine(Path.GetTempPath(), "aac-tray-dismiss-" + Guid.NewGuid().ToString("N") + ".log");
        var previousTrace = Environment.GetEnvironmentVariable("AAC_TRAY_TRACE");
        Environment.SetEnvironmentVariable("AAC_TRAY_TRACE", trace);
        var lines = new TraceReader(trace);
        MainWindow? window = null;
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

            window.ShowPanel();
            window.HidePopup();
            window.ShowPanel();
            Activation(window, true);
            Activation(window, false);
            await Drained(window);
            var reopened = lines.Next();
            report.Checks["reopen_before_the_first_frame_settles_once_and_stays_open"] = window.IsVisible
                && reopened.Split(" | ").Count(line => line.StartsWith("panel opened ")) == 1;
            report.Notes["reopen_before_the_first_frame_settles_once_and_stays_open"] = reopened;

            var motion = Motion.Enabled;
            Motion.Enabled = false;
            var outside = new Window { Width = 320, Height = 320, Left = -4000, Top = -4000, ShowActivated = false, ShowInTaskbar = false };
            var extra = new List<Window> { outside };
            try
            {
                outside.Show();
                await Drained(outside);

                var chosenPanel = FreshPanel(fixture); extra.Add(chosenPanel);
                var outsideChosen = false;
                chosenPanel.ContentRendered += (_, _) =>
                {
                    SetActiveWindow(Handle(chosenPanel));
                    var panelWasActive = chosenPanel.IsActive;
                    SetActiveWindow(Handle(outside));
                    outsideChosen = panelWasActive && outside.IsActive;
                };
                lines.Next();
                chosenPanel.ShowPanel();
                await Drained(chosenPanel);
                var chosen = lines.Next();
                var afterChoice = chosen.Split(" | ").SkipWhile(line => !line.StartsWith("panel deactivated,")).ToArray();
                report.Checks["focus_change_after_the_first_frame_hides_the_panel"] = outsideChosen && !chosenPanel.IsVisible;
                report.Notes["focus_change_after_the_first_frame_hides_the_panel"] = chosen;
                report.Checks["panel_does_not_take_focus_back_from_a_window_chosen_after_it_was_visible"] = outsideChosen && outside.IsActive
                    && afterChoice.Length > 0 && !afterChoice.Skip(1).Any(line => line.StartsWith("panel opened") || line.StartsWith("panel activate"));

                var clickedPanel = FreshPanel(fixture); extra.Add(clickedPanel);
                var clickedActive = false;
                clickedPanel.ContentRendered += (_, _) =>
                {
                    SetActiveWindow(Handle(clickedPanel));
                    clickedActive = clickedPanel.IsVisible && clickedPanel.IsActive;
                    TrayToggle(clickedPanel);
                };
                lines.Next();
                clickedPanel.ShowPanel();
                await Drained(clickedPanel);
                report.Checks["tray_click_after_the_first_frame_hides_the_panel"] = clickedActive && !clickedPanel.IsVisible;
                report.Notes["tray_click_after_the_first_frame_hides_the_panel"] = lines.Next();
            }
            finally
            {
                Motion.Enabled = motion;
                foreach (var shown in extra) shown.Close();
            }

            using (var tray = new TrayIcon())
            {
                var toggles = 0;
                tray.ToggleRequested += () => toggles++;
                lines.Next();
                tray.Clicked(System.Windows.Forms.MouseButtons.Left);
                tray.Clicked(System.Windows.Forms.MouseButtons.Right);
                tray.Clicked(System.Windows.Forms.MouseButtons.Middle);
                var clicks = lines.Next();
                report.Checks["tray_left_click_alone_requests_the_toggle"] = toggles == 1;
                report.Checks["tray_trace_names_each_click_and_its_classification"] = clicks == "tray click left: toggle | tray click right: menu | tray click middle: no action";
                report.Notes["tray_trace_clicks"] = clicks;
                var opened = 0;
                tray.MenuForCheck.Opened += (_, _) => opened++;
                tray.MenuForCheck.Show(new System.Drawing.Point(-2000, -2000));
                await Drained(window);
                report.Checks["tray_menu_opens_on_its_first_show"] = opened == 1 && tray.MenuForCheck.Visible && tray.MenuForCheck.Items.Count > 0;
                tray.MenuForCheck.Close(System.Windows.Forms.ToolStripDropDownCloseReason.Keyboard);
                await Drained(window);
                var menu = lines.Next();
                report.Checks["tray_trace_names_the_menu_stages"] = menu == "tray menu opening | tray menu opened | tray menu closed: Keyboard";
                report.Notes["tray_trace_menu"] = menu;
                var firstItems = tray.MenuForCheck.Items.Count; var openedBefore = opened;
                tray.MenuForCheck.Show(new System.Drawing.Point(-2000, -2000));
                await Drained(window);
                report.Checks["tray_menu_opens_again_on_a_later_show_with_the_same_items"] = opened == openedBefore + 1 && tray.MenuForCheck.Visible && firstItems > 0 && tray.MenuForCheck.Items.Count == firstItems;
                tray.MenuForCheck.Close(System.Windows.Forms.ToolStripDropDownCloseReason.Keyboard);
                await Drained(window);
            }

            var all = lines.All;
            bool Has(string pattern) => all.Any(line => Regex.IsMatch(line, pattern));
            report.Checks["trace_names_each_toggle_decision_and_reason"] = Has("^toggle opens$") && Has("^toggle kept open: panel is opening$")
                && Has("^toggle hides: panel open and active$") && Has("^toggle ignored: this click's press hid the panel$");
            report.Checks["trace_names_each_deactivation_with_its_foreground_and_outcome"] = Has("^panel deactivated, foreground .+, kept: panel is opening$")
                && Has("^panel deactivated, foreground .+, hiding$");
            report.Checks["trace_names_the_activation_result_and_foreground"] = Has("^panel activate (granted|refused), foreground .+$")
                && Has("^panel activated, foreground .+$")
                && Has("^panel opened inactive, activate (granted|refused), foreground .+$");
        }
        catch (Exception error)
        {
            report.Checks["tray_dismiss_checks_completed"] = false;
            report.Notes["tray_dismiss_checks"] = error.GetType().Name + ": " + error.Message;
        }
        finally
        {
            Environment.SetEnvironmentVariable("AAC_TRAY_TRACE", previousTrace);
            if (window is not null) { window.AllowClose = true; window.Close(); }
            try { File.Delete(trace); } catch { }
        }
    }
}
