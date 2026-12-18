using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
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
    [DllImport("user32.dll")] private static extern bool PostMessage(IntPtr window, int message, IntPtr wParam, IntPtr lParam);

    private const int CheckSentinel = 0x8000 + 0x0AAC;

    private static Task SentinelHandled(Window window)
    {
        var source = HwndSource.FromHwnd(Handle(window)) ?? throw new InvalidOperationException("The panel has no window source");
        var handled = new TaskCompletionSource();
        HwndSourceHook? hook = null;
        hook = (IntPtr _, int message, IntPtr _, IntPtr _, ref bool done) =>
        {
            if (message != CheckSentinel) return IntPtr.Zero;
            source.RemoveHook(hook!);
            done = true;
            handled.TrySetResult();
            return IntPtr.Zero;
        };
        source.AddHook(hook);
        return handled.Task;
    }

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

    private static bool InOrder(string trace, params string[] steps)
    {
        var next = 0;
        foreach (var line in trace.Split(" | ")) if (next < steps.Length && line.StartsWith(steps[next], StringComparison.Ordinal)) next++;
        return next == steps.Length;
    }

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

                var firstPanel = FreshPanel(fixture); extra.Add(firstPanel);
                lines.Next();
                firstPanel.ShowPanel();
                Activation(firstPanel, true);
                Activation(firstPanel, false);
                await Drained(firstPanel);
                var firstOpened = lines.Next();
                report.Checks["first_open_of_a_new_panel_keeps_its_opening_focus_change"] = firstPanel.IsVisible
                    && firstOpened.Contains(", kept: panel is opening") && InOrder(firstOpened, "panel deactivated, foreground", "panel opened inactive");
                report.Notes["first_open_of_a_new_panel_keeps_its_opening_focus_change"] = firstOpened;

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

                using var clicks = new TrayIcon();
                App.ToggleOnClick(clicks, window);
                var callbackWindow = clicks.CallbackWindowForCheck;
                report.Checks["tray_callback_window_is_found"] = callbackWindow != IntPtr.Zero;
                var forms = typeof(System.Windows.Forms.NotifyIcon).Assembly;
                report.Notes["tray_callback_window_is_found"] = "System.Windows.Forms " + FileVersionInfo.GetVersionInfo(forms.Location).ProductVersion
                    + ", loaded from the app folder: " + string.Equals(Path.GetDirectoryName(forms.Location), Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory), StringComparison.OrdinalIgnoreCase);
                var callback = Convert.ToInt32(typeof(System.Windows.Forms.NotifyIcon).GetField("WM_TRAYMOUSEMESSAGE", BindingFlags.NonPublic | BindingFlags.Static)!.GetRawConstantValue());
                void PostClick()
                {
                    PostMessage(callbackWindow, callback, IntPtr.Zero, 0x0201);
                    PostMessage(callbackWindow, callback, IntPtr.Zero, 0x0202);
                    PostMessage(Handle(window), CheckSentinel, IntPtr.Zero, IntPtr.Zero);
                }

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                var queuedBeforeHandled = SentinelHandled(window);
                EventHandler beforeFrame = null!;
                beforeFrame = (_, _) => { System.Windows.Media.CompositionTarget.Rendering -= beforeFrame; PostClick(); };
                System.Windows.Media.CompositionTarget.Rendering += beforeFrame;
                window.ShowPanel();
                Activation(window, true);
                await queuedBeforeHandled;
                await Drained(window);
                var queuedBefore = lines.Next();
                report.Checks["tray_click_queued_before_the_first_frame_keeps_the_panel"] = window.IsVisible
                    && InOrder(queuedBefore, "panel opened active", "tray press left", "tray release left", "tray click left: toggle", "toggle kept open: queued before the panel was visible");
                report.Notes["tray_click_queued_before_the_first_frame_keeps_the_panel"] = queuedBefore;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                var queuedAfterHandled = SentinelHandled(window);
                window.ShowPanel();
                Activation(window, true);
                int? firstFrameTick = null;
                EventHandler laterFrame = null!;
                laterFrame = (_, _) =>
                {
                    var now = Environment.TickCount;
                    firstFrameTick ??= now;
                    if (unchecked(now - firstFrameTick.Value) <= 0) return;
                    System.Windows.Media.CompositionTarget.Rendering -= laterFrame;
                    PostClick();
                };
                System.Windows.Media.CompositionTarget.Rendering += laterFrame;
                await queuedAfterHandled;
                await Drained(window);
                var queuedAfter = lines.Next();
                report.Checks["tray_click_queued_after_the_first_frame_hides_the_panel"] = !window.IsVisible
                    && InOrder(queuedAfter, "panel opened active", "tray press left", "tray release left", "tray click left: toggle", "toggle hides: panel open and active", "panel hidden");
                report.Notes["tray_click_queued_after_the_first_frame_hides_the_panel"] = queuedAfter;

                using var sentClicks = new TrayIcon();
                var sentPanel = FreshPanel(fixture); extra.Add(sentPanel);
                App.ToggleOnClick(sentClicks, sentPanel);
                var sentActive = false;
                sentPanel.ContentRendered += (_, _) =>
                {
                    SetActiveWindow(Handle(sentPanel));
                    sentActive = sentPanel.IsVisible && sentPanel.IsActive;
                    SendMessage(sentClicks.CallbackWindowForCheck, callback, IntPtr.Zero, 0x0201);
                    SendMessage(sentClicks.CallbackWindowForCheck, callback, IntPtr.Zero, 0x0202);
                };
                lines.Next();
                sentPanel.ShowPanel();
                await Drained(sentPanel);
                var sent = lines.Next();
                report.Checks["tray_click_sent_after_the_first_frame_hides_the_panel"] = sentActive && !sentPanel.IsVisible
                    && InOrder(sent, "panel opened", "tray click left: toggle", "toggle hides: panel open and active", "panel hidden");
                report.Notes["tray_click_sent_after_the_first_frame_hides_the_panel"] = sent;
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
                && Has("^toggle kept open: queued before the panel was visible$")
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
