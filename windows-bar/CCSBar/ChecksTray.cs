using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Threading;

namespace CCSBar;

public static partial class Checks
{
    private const int WmShowWindow = 0x0018, WmWindowPosChanged = 0x0047, SwShowNormal = 1;
    private const uint SwpNoSize = 0x0001, SwpAsyncWindowPos = 0x4000;
    private const int CheckSentinel = 0x8000 + 0x0AAC, CheckReopen = CheckSentinel + 1;
    private static int foreignMoves;

    [DllImport("user32.dll")] private static extern IntPtr SendMessage(IntPtr window, int message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool SendNotifyMessage(IntPtr window, int message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern IntPtr SetActiveWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern bool PostMessage(IntPtr window, int message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] private static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("kernel32.dll")] private static extern uint WaitForSingleObject(SafeHandle handle, uint milliseconds);

    private static Task Delivered(Window window, int message, Action? onDelivered = null)
    {
        var source = HwndSource.FromHwnd(Handle(window)) ?? throw new InvalidOperationException("The window has no window source");
        var delivered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        HwndSourceHook? hook = null;
        hook = (IntPtr _, int seen, IntPtr _, IntPtr _, ref bool handled) =>
        {
            if (seen != message) return IntPtr.Zero;
            source.RemoveHook(hook!);
            onDelivered?.Invoke();
            delivered.TrySetResult();
            return IntPtr.Zero;
        };
        source.AddHook(hook);
        return delivered.Task;
    }

    private static void FromOtherThread(Action action)
    {
        using var done = new ManualResetEvent(false);
        new Thread(() => { action(); done.Set(); }).Start();
        WaitForSingleObject(done.SafeWaitHandle, uint.MaxValue);
    }

    private static Task VisibleFrame(UIElement root)
    {
        var drawn = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        EventHandler? frame = null;
        frame = (_, _) =>
        {
            if (root.Opacity <= 0) return;
            System.Windows.Media.CompositionTarget.Rendering -= frame;
            drawn.TrySetResult();
        };
        System.Windows.Media.CompositionTarget.Rendering += frame;
        return drawn.Task;
    }

    private static Task ForeignActivation(Window target)
    {
        var moved = Delivered(target, WmWindowPosChanged);
        var handle = Handle(target);
        var x = -4000 - (++foreignMoves & 1);
        FromOtherThread(() => SetWindowPos(handle, IntPtr.Zero, x, -4000, 0, 0, SwpNoSize | SwpAsyncWindowPos));
        return moved;
    }

    private static Task ForeignShow(Window target)
    {
        var shown = Delivered(target, WmShowWindow);
        var handle = Handle(target);
        FromOtherThread(() => ShowWindowAsync(handle, SwShowNormal));
        return shown;
    }

    private static void NotifyClick(IntPtr callbackWindow, int callback) => FromOtherThread(() =>
    {
        SendNotifyMessage(callbackWindow, callback, IntPtr.Zero, 0x0201);
        SendNotifyMessage(callbackWindow, callback, IntPtr.Zero, 0x0202);
    });

    private static IntPtr Handle(Window window) => new WindowInteropHelper(window).Handle;

    private static MainWindow FreshPanel(AccountDashboard fixture)
    {
        var panel = new MainWindow(new Preferences { Theme = "light", Hotkey = false }, loadConnection: false) { AllowClose = true };
        panel.SimulateHideForCheck();
        panel.ApplyDashboardSample(fixture);
        return panel;
    }

    private static Task Drained(Window window) => window.Dispatcher.InvokeAsync(() => { }, DispatcherPriority.ContextIdle).Task;

    private static Task AboveBackground(Window window) => window.Dispatcher.InvokeAsync(() => { }, DispatcherPriority.Normal).Task;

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
        await VisibleFrame(window.Root);
        await Drained(window);
        SetActiveWindow(Handle(window));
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
        var extra = new List<Window>();
        try
        {
            var fixture = FixtureRender.LoadFixture(out _);
            var outside = new Window { Width = 320, Height = 320, Left = -4000, Top = -4000, ShowActivated = false, ShowInTaskbar = false };
            extra.Add(outside);
            outside.Show();
            await Drained(outside);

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
            var handle = Handle(window);
            var root = window.Root;
            report.Notes["tray_harness_activation"] = "active=" + window.IsActive + " foreground=" + (GetForegroundWindow() == handle) + " motion=" + Motion.Enabled;
            report.Checks["tray_click_opens_a_hidden_panel"] = window.IsVisible;
            report.Notes["tray_click_opens_a_hidden_panel"] = lines.Next();

            window.HidePopup(); await Drained(window);
            window.ApplyDashboardSample(fixture);
            lines.Next();
            var reopen = Stopwatch.StartNew();
            window.ShowPanel();
            report.Measurements["tray_reopen_show_ms"] = Ms(reopen);
            var reopenVisible = VisibleFrame(root);
            SetActiveWindow(handle);
            await ForeignActivation(outside);
            await reopenVisible;
            await Drained(window);
            report.Measurements["tray_reopen_settled_ms"] = Ms(reopen);
            var openingChange = lines.Next();
            report.Checks["opening_focus_change_does_not_hide_the_panel"] = window.IsVisible && openingChange.Contains(", kept: panel is opening");
            report.Notes["opening_focus_change_does_not_hide_the_panel"] = openingChange;

            if (window.IsVisible) { window.HidePopup(); await Drained(window); }
            lines.Next();
            window.ShowPanel();
            var queuedVisible = VisibleFrame(root);
            SetActiveWindow(handle);
            TrayToggle(window);
            await queuedVisible;
            await Drained(window);
            report.Checks["click_queued_while_opening_does_not_hide_the_panel"] = window.IsVisible;
            report.Notes["click_queued_while_opening_does_not_hide_the_panel"] = lines.Next();

            await OpenSettled(window); lines.Next();
            await ForeignActivation(outside);
            await Drained(window);
            var clickedElsewhere = lines.Next();
            report.Checks["click_elsewhere_hides_the_open_panel"] = !window.IsVisible && InOrder(clickedElsewhere, "panel deactivated, foreground", "panel hidden");
            report.Notes["click_elsewhere_hides_the_open_panel"] = clickedElsewhere;

            await OpenSettled(window); lines.Next();
            TrayToggle(window);
            await Drained(window);
            report.Checks["toggle_closes_the_open_active_panel"] = !window.IsVisible;
            report.Notes["toggle_closes_the_open_active_panel"] = lines.Next();

            await OpenSettled(window); lines.Next();
            await ForeignActivation(outside);
            TrayToggle(window);
            await Drained(window);
            var pressAndRelease = lines.Next();
            report.Checks["tray_press_and_release_close_the_panel_without_reopening"] = !window.IsVisible
                && InOrder(pressAndRelease, "panel deactivated, foreground", "panel hidden", "toggle ignored: this click's press hid the panel");
            report.Notes["tray_press_and_release_close_the_panel_without_reopening"] = pressAndRelease;

            await OpenSettled(window); lines.Next();
            window.EscapeForCheck();
            await Drained(window);
            report.Checks["escape_hides_the_open_panel"] = !window.IsVisible;
            report.Notes["escape_hides_the_open_panel"] = lines.Next();

            window.ShowPanel();
            window.HidePopup();
            window.ShowPanel();
            var reopenedVisible = VisibleFrame(root);
            SetActiveWindow(handle);
            await ForeignActivation(outside);
            await reopenedVisible;
            await Drained(window);
            var reopened = lines.Next();
            report.Checks["reopen_before_the_first_frame_settles_once_and_stays_open"] = window.IsVisible
                && reopened.Contains(", kept: panel is opening")
                && reopened.Split(" | ").Count(line => line.StartsWith("panel opened ")) == 1;
            report.Notes["reopen_before_the_first_frame_settles_once_and_stays_open"] = reopened;

            var motion = Motion.Enabled;
            Motion.Enabled = false;
            try
            {
                var firstPanel = FreshPanel(fixture); extra.Add(firstPanel);
                lines.Next();
                firstPanel.ShowPanel();
                var firstVisible = VisibleFrame(firstPanel.Root);
                SetActiveWindow(Handle(firstPanel));
                await ForeignActivation(outside);
                await firstVisible;
                await Drained(firstPanel);
                var firstOpened = lines.Next();
                report.Checks["first_open_of_a_new_panel_keeps_its_opening_focus_change"] = firstPanel.IsVisible
                    && firstOpened.Contains(", kept: panel is opening") && InOrder(firstOpened, "panel deactivated, foreground", "panel opened inactive");
                report.Notes["first_open_of_a_new_panel_keeps_its_opening_focus_change"] = firstOpened;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                window.ShowPanel();
                var foreignVisible = VisibleFrame(root);
                SetActiveWindow(handle);
                await ForeignActivation(outside);
                await foreignVisible;
                await Drained(window);
                var foreignBefore = lines.Next();
                report.Checks["foreign_focus_change_queued_before_the_first_frame_keeps_the_panel"] = window.IsVisible
                    && foreignBefore.Contains(", kept: panel is opening") && InOrder(foreignBefore, "panel deactivated, foreground", "panel opened inactive");
                report.Notes["foreign_focus_change_queued_before_the_first_frame_keeps_the_panel"] = foreignBefore;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                var afterPanel = FreshPanel(fixture); extra.Add(afterPanel);
                Task? afterChange = null;
                afterPanel.ContentRendered += (_, _) =>
                {
                    SetActiveWindow(Handle(afterPanel));
                    afterChange = ForeignActivation(outside);
                };
                lines.Next();
                afterPanel.ShowPanel();
                await VisibleFrame(afterPanel.Root);
                await Drained(afterPanel);
                if (afterChange is not null) await afterChange;
                await Drained(afterPanel);
                var foreignAfter = lines.Next();
                var afterDeactivation = foreignAfter.Split(" | ").SkipWhile(line => !line.StartsWith("panel deactivated,")).ToArray();
                report.Checks["foreign_focus_change_after_the_first_frame_hides_the_panel"] = afterChange is not null && !afterPanel.IsVisible
                    && InOrder(foreignAfter, "panel opened", "panel deactivated, foreground", "panel hidden")
                    && afterDeactivation.Length > 0 && afterDeactivation[0].EndsWith(", hiding")
                    && !afterDeactivation.Skip(1).Any(line => line.StartsWith("panel opened") || line.StartsWith("panel activate"));
                report.Notes["foreign_focus_change_after_the_first_frame_hides_the_panel"] = foreignAfter;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                window.ShowPanel();
                var localVisible = VisibleFrame(root);
                SetActiveWindow(handle);
                SetActiveWindow(Handle(outside));
                await localVisible;
                await Drained(window);
                var localChange = lines.Next();
                report.Checks["focus_change_made_by_this_thread_while_opening_keeps_the_panel"] = window.IsVisible && localChange.Contains(", kept: panel is opening");
                report.Notes["focus_change_made_by_this_thread_while_opening_keeps_the_panel"] = localChange;

                var shownBefore = new Window { Width = 200, Height = 200, Left = -4000, Top = -3600, ShowActivated = false, ShowInTaskbar = false };
                var shownAfter = new Window { Width = 200, Height = 200, Left = -3600, Top = -3600, ShowActivated = false, ShowInTaskbar = false };
                extra.Add(shownBefore); extra.Add(shownAfter);
                shownBefore.Show(); shownBefore.Hide();
                shownAfter.Show(); shownAfter.Hide();
                await Drained(shownAfter);
                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                window.ShowPanel();
                var showVisible = VisibleFrame(root);
                SetActiveWindow(handle);
                await ForeignShow(shownBefore);
                await showVisible;
                await Drained(window);
                var showBefore = lines.Next();
                report.Checks["foreign_show_and_activate_queued_before_the_first_frame_keeps_the_panel"] = window.IsVisible && showBefore.Contains(", kept: panel is opening");
                report.Notes["foreign_show_and_activate_queued_before_the_first_frame_keeps_the_panel"] = "shown active=" + shownBefore.IsActive + " | " + showBefore;

                await OpenSettled(window); lines.Next();
                await ForeignShow(shownAfter);
                await Drained(window);
                var showAfter = lines.Next();
                report.Checks["foreign_show_and_activate_after_the_first_frame_hides_the_panel"] = !window.IsVisible && showAfter.Contains(", hiding");
                report.Notes["foreign_show_and_activate_after_the_first_frame_hides_the_panel"] = "shown active=" + shownAfter.IsActive + " | " + showAfter;

                var chosenPanel = FreshPanel(fixture); extra.Add(chosenPanel);
                var chosenOutside = new Window { Width = 320, Height = 320, Left = -3800, Top = -4200, ShowInTaskbar = false };
                extra.Add(chosenOutside);
                var outsideChosen = false;
                var chosenReady = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                chosenPanel.ContentRendered += async (_, _) =>
                {
                    try
                    {
                        SetActiveWindow(Handle(chosenPanel));
                        chosenPanel.Activate();
                        await AboveBackground(chosenPanel);
                        var panelWasActive = chosenPanel.IsActive;
                        chosenOutside.Show();
                        chosenOutside.Activate();
                        await Drained(chosenOutside);
                        var grabbedBack = chosenPanel.IsActive;
                        await Drained(chosenPanel);
                        outsideChosen = panelWasActive && chosenOutside.IsActive && !grabbedBack && !chosenPanel.IsActive;
                        chosenReady.TrySetResult();
                    }
                    catch (Exception error) { chosenReady.TrySetException(error); }
                };
                lines.Next();
                chosenPanel.ShowPanel();
                await chosenReady.Task;
                var chosen = lines.Next();
                var afterChoice = chosen.Split(" | ").SkipWhile(line => !line.StartsWith("panel deactivated,")).ToArray();
                report.Checks["focus_change_after_the_first_frame_hides_the_panel"] = outsideChosen && !chosenPanel.IsVisible;
                report.Notes["focus_change_after_the_first_frame_hides_the_panel"] = chosen;
                report.Checks["panel_does_not_take_focus_back_from_a_window_chosen_after_it_was_visible"] = outsideChosen && chosenOutside.IsActive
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
                    PostMessage(handle, CheckSentinel, IntPtr.Zero, IntPtr.Zero);
                }

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                var queuedBeforeHandled = Delivered(window, CheckSentinel);
                EventHandler beforeFrame = null!;
                beforeFrame = (_, _) => { System.Windows.Media.CompositionTarget.Rendering -= beforeFrame; PostClick(); };
                System.Windows.Media.CompositionTarget.Rendering += beforeFrame;
                window.ShowPanel();
                SetActiveWindow(handle);
                await queuedBeforeHandled;
                await Drained(window);
                var queuedBefore = lines.Next();
                report.Checks["tray_click_queued_before_the_first_frame_keeps_the_panel"] = window.IsVisible
                    && InOrder(queuedBefore, "tray press left", "tray release left", "tray click left: toggle", "toggle kept open: queued before the panel was visible")
                    && InOrder(queuedBefore, "panel opened active", "toggle kept open: queued before the panel was visible");
                report.Notes["tray_click_queued_before_the_first_frame_keeps_the_panel"] = queuedBefore;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                var queuedAfterHandled = Delivered(window, CheckSentinel);
                window.ShowPanel();
                SetActiveWindow(handle);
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

                Motion.Enabled = true;
                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                var transparentHandled = Delivered(window, CheckSentinel);
                double? transparentOpacity = null;
                EventHandler transparentFrame = null!;
                transparentFrame = (_, _) =>
                {
                    System.Windows.Media.CompositionTarget.Rendering -= transparentFrame;
                    transparentOpacity = root.Opacity;
                    NotifyClick(callbackWindow, callback);
                    PostMessage(handle, CheckSentinel, IntPtr.Zero, IntPtr.Zero);
                };
                window.ShowPanel();
                System.Windows.Media.CompositionTarget.Rendering += transparentFrame;
                var transparentVisible = VisibleFrame(root);
                SetActiveWindow(handle);
                await transparentHandled;
                await transparentVisible;
                await Drained(window);
                var transparent = lines.Next();
                report.Checks["native_click_sent_during_a_transparent_first_frame_keeps_the_panel"] = transparentOpacity == 0 && window.IsVisible
                    && InOrder(transparent, "tray click left: toggle", "toggle kept open: panel is opening", "panel opened");
                report.Notes["native_click_sent_during_a_transparent_first_frame_keeps_the_panel"] = "opacity of the frame the click was sent in: " + transparentOpacity + " | " + transparent;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                var drawnHandled = Delivered(window, CheckSentinel);
                double? drawnOpacity = null;
                EventHandler drawnFrame = null!;
                drawnFrame = (_, _) =>
                {
                    if (root.Opacity <= 0) return;
                    if (drawnOpacity is null) { drawnOpacity = root.Opacity; return; }
                    System.Windows.Media.CompositionTarget.Rendering -= drawnFrame;
                    NotifyClick(callbackWindow, callback);
                    PostMessage(handle, CheckSentinel, IntPtr.Zero, IntPtr.Zero);
                };
                window.ShowPanel();
                System.Windows.Media.CompositionTarget.Rendering += drawnFrame;
                SetActiveWindow(handle);
                await drawnHandled;
                await Drained(window);
                var drawn = lines.Next();
                report.Checks["native_click_sent_in_the_frame_after_the_first_visible_one_hides_the_panel"] = drawnOpacity > 0 && !window.IsVisible
                    && InOrder(drawn, "panel opened", "tray click left: toggle", "toggle hides: panel open and active", "panel hidden");
                report.Notes["native_click_sent_in_the_frame_after_the_first_visible_one_hides_the_panel"] = "opacity of the first visible frame: " + drawnOpacity + " | " + drawn;
                Motion.Enabled = false;

                if (window.IsVisible) { window.HidePopup(); await Drained(window); }
                lines.Next();
                MainWindow reopening = window;
                Task? reopenChange = null;
                Task? secondVisible = null;
                var reopenedAtFrame = Delivered(window, CheckReopen, () =>
                {
                    reopening.HidePopup();
                    reopening.ShowPanel();
                    secondVisible = VisibleFrame(root);
                    reopening.Dispatcher.BeginInvoke(DispatcherPriority.Send, new Action(() =>
                    {
                        SetActiveWindow(handle);
                        reopenChange = ForeignActivation(outside);
                    }));
                });
                EventHandler visibleFrame = null!;
                visibleFrame = (_, _) =>
                {
                    System.Windows.Media.CompositionTarget.Rendering -= visibleFrame;
                    FromOtherThread(() => SendNotifyMessage(handle, CheckReopen, IntPtr.Zero, IntPtr.Zero));
                };
                window.ShowPanel();
                System.Windows.Media.CompositionTarget.Rendering += visibleFrame;
                SetActiveWindow(handle);
                await reopenedAtFrame;
                await Drained(window);
                if (reopenChange is not null) await reopenChange;
                if (secondVisible is not null) await secondVisible;
                await Drained(window);
                var reopenedAtVisible = lines.Next();
                var secondOpening = reopenedAtVisible.Split(" | ").SkipWhile(line => !line.StartsWith("panel hidden")).ToArray();
                report.Checks["reopen_right_after_the_visible_frame_keeps_its_own_opening"] = reopenChange is not null && window.IsVisible
                    && InOrder(string.Join(" | ", secondOpening), "panel hidden", "panel activate", "panel deactivated, foreground", "panel opened inactive")
                    && secondOpening.Any(line => line.EndsWith(", kept: panel is opening"))
                    && secondOpening.Count(line => line.StartsWith("panel opened")) == 1;
                report.Notes["reopen_right_after_the_visible_frame_keeps_its_own_opening"] = reopenedAtVisible;
            }
            finally
            {
                Motion.Enabled = motion;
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
            foreach (var shown in extra) shown.Close();
            if (window is not null) { window.AllowClose = true; window.Close(); }
            try { File.Delete(trace); } catch { }
        }
    }
}
