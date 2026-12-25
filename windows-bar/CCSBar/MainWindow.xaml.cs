using System;
using System.ComponentModel;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace CCSBar;

public partial class MainWindow : Window
{
    internal sealed record Column(string Key, string Caption, Func<DashboardAccount, QuotaWindow?> Pick, bool LegacyEligible = true);

    private sealed class QuotaScroll : ScrollViewer
    {
        protected override void OnMouseWheel(MouseWheelEventArgs args)
        {
            if ((Keyboard.Modifiers & ModifierKeys.Shift) == 0 || ScrollableWidth <= 0) return;
            ScrollToHorizontalOffset(HorizontalOffset - args.Delta);
            args.Handled = true;
        }
    }

    private QuotaScroll? antigravityScroll;
    private double antigravityOffset;

    private const string AntigravityCliLabel = "In T3 (Antigravity CLI)";
    private static readonly (string Key, string Caption)[] AntigravityKeys =
    [
        ("cli-gemini-5h", "T3 Gemini 5hr"), ("cli-gemini-weekly", "T3 Gemini wk"),
        ("cli-3p-5h", "T3 Claude GPT 5hr"), ("cli-3p-weekly", "T3 Claude GPT wk"),
    ];

    private static readonly (string Key, string Caption)[] AgyQuotaKeys = AntigravityKeys
        .Select(item => (item.Key["cli-".Length..], item.Caption["T3 ".Length..])).ToArray();

    private DashboardClient? client;
    private ConnectionSettings? connection;
    private AccountDashboard? dashboard;
    private readonly DispatcherTimer timer;
    private readonly Preferences preferences;
    private bool busy, staleSample, settingsVisible, signInVisible, popupOpen, openedOnce, signInEntered, opening;
    private int visibleAt;
    private DispatcherOperation? ending;
    private readonly HashSet<string> expanded = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Meter> meters = new(StringComparer.Ordinal);
    private readonly Dictionary<string, double?> shownAtHide = new(StringComparer.Ordinal);
    private DateTimeOffset lastFailure = DateTimeOffset.MinValue;
    private DateTime lastHidden = DateTime.MinValue;
    private string? statusFlash;
    private Popup? openPopup;
    private readonly RotateTransform refreshTurn = new(), gearTurn = new();
    private System.Threading.CancellationTokenSource? connectionCheck;
    private int activeConnectionGeneration;
    private int connectionGeneration
    {
        get => activeConnectionGeneration;
        set => activeConnectionGeneration = value;
    }
    private string pendingResets = "";
    private bool renderDirty;
    private bool renderFailed;
    private readonly bool liveConnection;
    private bool hiddenSimulated;
    private (string Title, string Message)? pendingEmpty;
    private int renderPasses;
    internal int RenderPassesForCheck => renderPasses;
    internal void ResetRenderPassesForCheck() => renderPasses = 0;
    private readonly Dictionary<string, ClaudeOpenProgress> openProgress = new(StringComparer.Ordinal);
    private readonly ClaudeOpenCoordinator openCoordinator = new();
    private readonly ClaudeOpenPolling openPolling = new();

    public event Action? SampleChanged;
    internal Func<string>? HotkeyState;
    internal Func<bool, string>? SetHotkey;
    internal Action? QuitRequested;
    internal bool AllowClose { get; set; }
    public bool IsConfigured => client is not null;
    public bool IsStale => staleSample;
    public AccountDashboard? Dashboard => dashboard;

    public MainWindow(Preferences? preferences = null, bool loadConnection = true)
    {
        this.preferences = preferences ?? new Preferences();
        liveConnection = loadConnection;
        if (!loadConnection && this.preferences.StorePath is null) this.preferences.Detached = true;
        InitializeComponent();
        FontFamily = Theme.Sans;
        TextOptions.SetTextFormattingMode(this, TextFormattingMode.Ideal);
        Width = Math.Min(760, SystemParameters.WorkArea.Width - 24);
        Height = Math.Min(850, SystemParameters.WorkArea.Height - 24);
        Root.Background = Theme.Brush("Panel"); Root.BorderBrush = Theme.Brush("Rule");
        Footer.Background = Theme.Brush("Panel"); Footer.BorderBrush = Theme.Brush("Rule");
        SettingsLayer.Background = Theme.Brush("Panel"); SignInLayer.Background = Theme.Brush("Panel");
        HeaderName.Foreground = Theme.Brush("Ink"); StatusText.Foreground = Theme.Brush("Ink3");
        HeaderLogo.Content = Icons.Logo(22, Theme.Brush("Ink"));
        DashboardButton.Content = Ui.LabelWithIcon("Dashboard", Icons.Icon("external", 13, Theme.Brush("Ink3")), trailing: true);
        DashboardButton.ToolTip = Ui.Tip("Open the dashboard in your browser");
        RefreshButton.Content = Spinner("refresh", refreshTurn, 16);
        RefreshButton.ToolTip = Ui.Tip("Refresh usage");
        SettingsButton.Content = Spinner("settings", gearTurn, 16);
        SettingsButton.ToolTip = Ui.Tip("Settings");
        QuitButton.Content = Icons.Icon("power", 16, Theme.Brush("Ink2"));
        QuitButton.ToolTip = Ui.Tip("Quit AI Account Center");
        System.Windows.Automation.AutomationProperties.SetName(QuitButton, "Quit AI Account Center");
        System.Windows.Automation.AutomationProperties.SetName(RefreshButton, "Refresh usage");
        System.Windows.Automation.AutomationProperties.SetName(SettingsButton, "Settings");
        PaintFade(); Theme.Changed += PaintFade;
        ContentScroll.ScrollChanged += (_, _) => UpdateFade();
        Activated += (_, _) => App.Trace(() => "panel activated, foreground " + App.ForegroundOwner());
        Deactivated += (_, _) => OnDeactivated();
        PreviewKeyDown += OnPreviewKeyDown;
        timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(60) };
        timer.Tick += async (_, _) => { ReevaluateResets(); if (!signInVisible) await Refresh(false); };
        if (loadConnection)
        {
            timer.Start();
            try
            {
                connection = SecureStore.Load();
                if (connection is { IsSignedOut: false }) client = new DashboardClient(connection);
            }
            catch (ArgumentException invalid) { statusFlash = "The saved connection can't be used. " + invalid.Message; }
            catch { statusFlash = "The stored connection could not be unlocked. Sign in again."; }
        }
        RenderFooter();
        if (client is null && loadConnection) ShowSignIn(connection is { IsSignedOut: true } stub ? StateFor(stub) : SignInState.FirstRun, entrance: false);
        UpdateStatus();
    }

    internal void UseFixtureConnection()
    {
        connection = new ConnectionSettings { BaseURL = "http://127.0.0.1:3000", Username = "fixture", Password = "fixture-only" };
        client = new DashboardClient(connection);
        timer.Stop(); RenderFooter();
    }
    internal void UsePairedFixtureConnection()
    {
        connection = new ConnectionSettings { Version = 2, BaseURL = "http://127.0.0.1:3000", Username = "fixture", DeviceId = "dev_0000000000000000", DeviceToken = "aacd_" + new string('A', 43), InstallId = "00000000-0000-4000-8000-000000000000" };
        client = new DashboardClient(connection);
        timer.Stop(); RenderFooter();
    }
    internal void UseConnectionStoreForCheck(string path)
    {
        ConnectionStorePath = path;
        connection = File.Exists(path) ? SecureStore.Load(path) : null;
        client?.Dispose();
        client = connection is null || connection.IsSignedOut ? null : new DashboardClient(connection);
        timer.Stop(); RenderFooter();
    }
    internal ConnectionSettings? StoredConnectionForCheck => connection;
    internal Preferences PreferencesForCheck => preferences;
    internal void ToggleDetailsForCheck(string id) => ToggleDetails(id);
    internal void SetRefreshingForCheck(bool spinning) => SetRefreshing(spinning);
    internal bool RefreshSpinning => refreshTurn.HasAnimatedProperties;
    internal bool RenderDirtyForCheck => renderDirty;
    private int retainedFrameClears;
    internal int RetainedFrameClearsForCheck => retainedFrameClears;
    internal void SimulateHideForCheck() { hiddenSimulated = true; renderDirty = false; }
    internal void RenderDeferredForCheck() => FlushDeferredRender();
    internal Task OpenClaudeForCheck(DashboardAccount account, string platform) => OpenClaude(account, platform);
    internal string? StatusFlashForCheck => statusFlash;
    internal bool OpenRunningForCheck(string accountId) => OpenRunning(accountId);

    private static FrameworkElement Spinner(string icon, RotateTransform turn, double size)
    {
        var glyph = Icons.Icon(icon, size, Theme.Brush("Ink2"));
        glyph.RenderTransformOrigin = new Point(0.5, 0.5); glyph.RenderTransform = turn;
        return glyph;
    }


    public async Task OpenPopup(bool settings = false)
    {
        ShowPanel();
        App.Trace("panel shown, visible=" + IsVisible);
        if (settings && !settingsVisible) OpenSettings();
        if (!signInVisible) await Refresh(true);
    }

    internal void ShowPanel()
    {
        var wasVisible = IsVisible;
        PositionPopup();
        if (!wasVisible)
        {
            if (renderDirty) FlushDeferredRender();
            var handle = new WindowInteropHelper(this).Handle;
            if (handle != IntPtr.Zero)
            {
                UpdateLayout();
                ClearRetainedFrame(handle);
            }
            opening = true;
            Show();
            CompositionTarget.Rendering += OnOpeningFrame;
            PlayOpen();
            if (signInVisible && signInView is not null && !signInEntered) { signInEntered = true; signInView.PlayEntrance(true); }
            if (busy) SetRefreshing(true);
            Dispatcher.BeginInvoke(new Action(UpdateFade), DispatcherPriority.Loaded);
        }
        var activated = Activate();
        App.Trace(() => "panel activate " + (activated ? "granted" : "refused") + ", foreground " + App.ForegroundOwner());
    }

    private void OnOpeningFrame(object? sender, EventArgs e)
    {
        if (Root.Opacity <= 0) return;
        CompositionTarget.Rendering -= OnOpeningFrame;
        visibleAt = Environment.TickCount;
        DispatcherOperation? end = null;
        end = ending = Dispatcher.BeginInvoke(DispatcherPriority.Send, new Action(() => EndOpening(end)));
    }

    private void EndOpening(DispatcherOperation? end)
    {
        PeekMessage(out _, IntPtr.Zero, UnsentMessage, UnsentMessage, 0);
        if (ending != end) return;
        StopOpening();
        if (IsActive) { App.Trace("panel opened active"); return; }
        var activated = Activate();
        App.Trace(() => "panel opened inactive, activate " + (activated ? "granted" : "refused") + ", foreground " + App.ForegroundOwner());
    }

    private void StopOpening()
    {
        opening = false;
        ending = null;
        CompositionTarget.Rendering -= OnOpeningFrame;
    }

    private static readonly uint UnsentMessage = RegisterWindowMessage("CCSBar.MainWindow.UnsentMessage");
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll")] private static extern bool PeekMessage(out MSG message, IntPtr window, uint first, uint last, uint remove);

    private void OnDeactivated()
    {
        var (hide, outcome) = (IsVisible, opening, popupOpen, signInVisible) switch
        {
            (false, _, _, _) => (false, "already hidden"),
            (_, true, _, _) => (false, "kept: panel is opening"),
            (_, _, true, _) => (false, "kept: popup open"),
            (_, _, _, true) => (false, "kept: sign-in shown"),
            _ => (true, "hiding"),
        };
        App.Trace(() => "panel deactivated, foreground " + App.ForegroundOwner() + ", " + outcome);
        if (hide) HidePopup();
    }

    private void ClearRetainedFrame(IntPtr handle)
    {
        retainedFrameClears++;
        var blend = new BlendFunction { BlendOp = 0 , SourceConstantAlpha = 0 };
        UpdateLayeredWindow(handle, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, 0, ref blend, 2 );
    }

    [StructLayout(LayoutKind.Sequential)] private struct BlendFunction { public byte BlendOp, BlendFlags, SourceConstantAlpha, AlphaFormat; }
    [DllImport("user32.dll")] private static extern bool UpdateLayeredWindow(IntPtr hwnd, IntPtr hdcDst, IntPtr pptDst, IntPtr psize, IntPtr hdcSrc, IntPtr pptSrc, int crKey, ref BlendFunction pblend, int dwFlags);

    private void FlushDeferredRender()
    {
        renderDirty = false;
        if (dashboard is not null) RenderDashboard();
        else if (pendingEmpty is { } empty) RenderEmpty(empty.Title, empty.Message);
        UpdateStatus();
    }

    public async Task TogglePopup(int? queuedAt = null)
    {
        if (opening) { App.Trace("toggle kept open: panel is opening"); return; }
        if (IsVisible && queuedAt is int queued && unchecked(queued - visibleAt) <= 0) { App.Trace("toggle kept open: queued before the panel was visible"); return; }
        if (IsVisible && IsActive) { App.Trace("toggle hides: panel open and active"); HidePopup(); return; }
        if (!IsVisible && (DateTime.UtcNow - lastHidden).TotalMilliseconds < 350) { App.Trace("toggle ignored: this click's press hid the panel"); return; }
        App.Trace(IsVisible ? "toggle activates: panel open but inactive" : "toggle opens");
        await OpenPopup();
    }

    public void HidePopup()
    {
        if (!IsVisible) return;
        App.Trace("panel hidden");
        StopOpening();
        openPopup?.SetCurrentValue(Popup.IsOpenProperty, false);
        if (settingsVisible) CloseSettings(animate: false);
        foreach (var (key, meter) in meters) shownAtHide[key] = meter.Target;
        Hide();
        if (busy) SetRefreshing(true);
        lastHidden = DateTime.UtcNow;
    }

    private void PositionPopup()
    {
        var monitor = System.Windows.Forms.Screen.FromPoint(System.Windows.Forms.Control.MousePosition);
        var dpi = VisualTreeHelper.GetDpi(this);
        var area = monitor.WorkingArea;
        Width = Math.Min(760, area.Width / dpi.DpiScaleX - 24);
        Height = Math.Min(850, area.Height / dpi.DpiScaleY - 24);
        Left = area.Right / dpi.DpiScaleX - Width - 12;
        Top = area.Bottom / dpi.DpiScaleY - Height - 12;
    }

    private void PlayOpen()
    {
        var first = !openedOnce; openedOnce = true;
        Root.BeginAnimation(OpacityProperty, null); Root.Opacity = 0;
        RootShift.BeginAnimation(TranslateTransform.YProperty, null); RootShift.Y = 12;
        Motion.To(Root, OpacityProperty, 1, 200, from: 0);
        Motion.To(RootShift, TranslateTransform.YProperty, 0, 320, from: 12);
        var items = new List<FrameworkElement> { HeaderBar };
        items.AddRange(ContentPanel.Children.OfType<FrameworkElement>());
        items.Add(Footer);
        for (int i = 0; i < items.Count; i++)
        {
            var delay = first ? i * 26 : Math.Min(150, i * 7);
            var item = items[i];
            if (item.RenderTransform is not TranslateTransform shift) item.RenderTransform = shift = new TranslateTransform();
            item.BeginAnimation(OpacityProperty, null); item.Opacity = 0;
            shift.BeginAnimation(TranslateTransform.YProperty, null); shift.Y = 8;
            Motion.To(item, OpacityProperty, 1, 240, delay: delay, from: 0);
            Motion.To(shift, TranslateTransform.YProperty, 0, 380, delay: delay, from: 8);
        }
        foreach (var (key, meter) in meters)
        {
            if (meter.Target is not double target) continue;
            double from = first ? 0 : shownAtHide.TryGetValue(key, out var previous) && previous is double old ? old : target;
            if (Math.Abs(from - target) < 0.0001) continue;
            meter.BeginAnimation(Meter.ShownProperty, null);
            meter.Shown = from;
            Motion.To(meter, Meter.ShownProperty, target, Motion.Draw, Motion.Out, delay: first ? 120 : 60, from: from);
        }
    }

    private void OnPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Escape) return;
        e.Handled = true;
        Escape();
    }

    private void Escape()
    {
        if (openPopup is { IsOpen: true }) { openPopup.IsOpen = false; return; }
        if (settingsVisible) { CloseSettings(); return; }
        if (connectionCheck is not null) { CancelConnectionCheck(); return; }
        if (signInVisible && signInView?.Model.HasCurrent == true && client is not null) { if (!pairHeld) SiAlt(); return; }
        HidePopup();
    }

    internal void EscapeForCheck() => Escape();


    public async Task Refresh(bool force)
    {
        if (busy || client is null) return;
        if (!force && DateTimeOffset.UtcNow - lastFailure < TimeSpan.FromMinutes(1)) return;
        busy = true; SetRefreshing(true);
        statusFlash = dashboard is null ? "Loading accounts" : "Refreshing usage";
        if (DeferRender) renderDirty = true;
        else { DisableMutations(); UpdateStatus(); }
        var generation = connectionGeneration;
        var sampled = false;
        try
        {
            var sample = await client.Dashboard(force);
            if (generation == connectionGeneration)
            {
                var first = dashboard is null;
                ApplyDashboardSample(sample); sampled = true; lastGoodSample = DateTimeOffset.UtcNow;
            }
        }
        catch (Exception error) when (generation == connectionGeneration)
        {
            if (error is DeviceSignedOutException { IsDeviceCode: true } signedOut) { busy = false; SetRefreshing(false); SignedOutRemotely(signedOut); return; }
            lastFailure = DateTimeOffset.UtcNow;
            statusFlash = DisplayError(error);
            if (dashboard is null)
            {
                pendingEmpty = ("Usage is unavailable", "Check the dashboard connection in Settings, or try Refresh.");
                if (DeferRender) renderDirty = true;
                else { RenderEmpty(pendingEmpty.Value.Title, pendingEmpty.Value.Message); UpdateStatus(); }
            }
            else MarkStale();
        }
        catch (Exception) {  }
        finally { FinishRequest(render: false); }
        if (generation != connectionGeneration) { await Refresh(true); return; }
        if (sampled && client is { Paired: true })
        {
            try { await SettleRollback(); await MaintainDeviceKey(); }
            catch (Exception error) when (generation == connectionGeneration) { HandledSignOut(error); }
            catch (Exception) { }
        }
    }

    public void ApplyDashboardSample(AccountDashboard sample)
    {
        dashboard = sample; pendingEmpty = null;
        timer.Interval = TimeSpan.FromSeconds(sample.Settings?.ValidatedInterval ?? 60);
        staleSample = false; lastFailure = DateTimeOffset.MinValue; statusFlash = null;
        PaintSample();
        SampleChanged?.Invoke();
    }

    private bool DeferRender => !IsVisible && (liveConnection || hiddenSimulated);

    private void PaintSample()
    {
        if (dashboard is not null && DeferRender) { renderDirty = true; pendingResets = PendingResets(dashboard); return; }
        renderDirty = false;
        RenderDashboard();
        UpdateStatus();
    }

    private void FinishRequest(bool render = true)
    {
        busy = false; SetRefreshing(false);
        if (render)
        {
            if (dashboard is not null) PaintSample();
            else UpdateStatus();
        }
        else if (!renderDirty) EnableMutations();
        SampleChanged?.Invoke();
    }

    private void MarkStale()
    {
        staleSample = true;
        PaintSample();
        SampleChanged?.Invoke();
    }

    private void SetRefreshing(bool spinning)
    {
        RefreshButton.IsEnabled = !spinning && client is not null;
        if (spinning && Motion.Enabled && IsVisible)
            refreshTurn.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(0, 360, TimeSpan.FromMilliseconds(900)) { RepeatBehavior = RepeatBehavior.Forever });
        else
        {
            var angle = refreshTurn.Angle % 360;
            refreshTurn.BeginAnimation(RotateTransform.AngleProperty, null);
            refreshTurn.Angle = angle;
            if (angle > 0.5 && Motion.Enabled && IsVisible) Motion.To(refreshTurn, RotateTransform.AngleProperty, 360, 700, Motion.Out, completed: (_, _) => { refreshTurn.BeginAnimation(RotateTransform.AngleProperty, null); refreshTurn.Angle = 0; });
            else refreshTurn.Angle = 0;
        }
    }

    private void UpdateStatus()
    {
        StatusText.Inlines.Clear();
        if (statusFlash is not null) { StatusText.Inlines.Add(new Run(statusFlash)); StatusText.ToolTip = null; return; }
        if (SignInStatus is { } signIn) { StatusText.Inlines.Add(new Run(signIn)); StatusText.ToolTip = null; return; }
        if (renderFailed) { StatusText.Inlines.Add(new Run("Usage could not be displayed. Try Refresh.")); StatusText.ToolTip = null; return; }
        if (client is null) { StatusText.Inlines.Add(new Run("Not paired")); return; }
        if (dashboard is null) { StatusText.Inlines.Add(new Run("Connecting")); return; }
        var hidden = dashboard.Hidden;
        var providers = dashboard.ShownAccounts.GroupBy(account => account.Provider).Where(group => !hidden.Contains(group.Key)).ToArray();
        var reporting = providers.Count(group => group.Any(account => account.Status is "ok" or "cached" && account.HasUsableUsage || account.Status == "ok"));
        var cached = providers.All(group => group.All(account => account.Status != "ok"));
        StatusText.Inlines.Add(new Run($"{reporting} of {providers.Length}") { Foreground = Theme.Brush("Ink2"), FontWeight = FontWeights.Medium });
        StatusText.Inlines.Add(new Run(" reporting · " + (cached ? "cached" : "live") + " · updated " + (DateTimeOffset.TryParse(dashboard.UpdatedAt, out var at) ? Formatting.Clock(at) : "time unavailable")));
        if (staleSample) StatusText.Inlines.Add(new Run(" · refresh failed") { Foreground = Theme.Brush("WarnText"), FontWeight = FontWeights.SemiBold });
        var hiddenNames = hidden.Select(provider => Formatting.ProviderName(provider)).ToList();
        var oneByOne = dashboard.TrayHiddenAccountCount;
        if (oneByOne > 0) hiddenNames.Add(oneByOne + (oneByOne == 1 ? " account" : " accounts"));
        StatusText.ToolTip = Ui.Tip($"Updated {Formatting.Relative(dashboard.UpdatedAt)}. Every reading is the dashboard's sample." + (hiddenNames.Count > 0 ? " Hidden in the trays: " + string.Join(", ", hiddenNames) + "." : ""));
    }


    private void RenderDashboard()
    {
        renderFailed = false;
        try { RenderDashboardContent(); }
        catch (Exception)
        {
            renderFailed = true;
            staleSample = true;
            FooterNotePanel.Content = null;
            ContentPanel.Children.Clear();
            ContentPanel.Children.Add(Ui.Text("Usage could not be displayed. Try Refresh.", 12, "WarnText", wrap: true));
        }
    }

    private void RenderDashboardContent()
    {
        if (dashboard is null) return;
        renderPasses++;
        pendingResets = PendingResets(dashboard);
        var offset = ContentScroll.VerticalOffset;
        antigravityOffset = antigravityScroll?.HorizontalOffset ?? 0;
        antigravityScroll = null;
        var entrance = EntranceInProgress();
        foreach (var meter in meters.Values) Ui.Detach(meter);
        ContentPanel.Children.Clear();
        if (staleSample) ContentPanel.Children.Add(StaleBanner());
        var hidden = dashboard.Hidden;
        var shown = dashboard.ShownAccounts.ToList();
        foreach (var provider in Formatting.ProviderOrder(shown))
        {
            if (hidden.Contains(provider)) continue;
            var accounts = shown.Where(account => account.Provider == provider).ToArray();
            if (provider is "claude" or "codex" or "antigravity") { ContentPanel.Children.Add(AccountSection(provider, accounts)); continue; }
            var rows = Formatting.TrayRows(provider, accounts);
            foreach (var row in rows) ContentPanel.Children.Add(ProviderCard(provider, row, accountRow: Formatting.PerAccountProviders.Contains(provider)));
        }
        if (dashboard.Accounts.Count == 0) RenderEmpty("No accounts found", "Your signed-in accounts appear here when AI Account Center discovers them.");
        else if (ContentPanel.Children.Count == (staleSample ? 1 : 0))
        {
            if (hidden.Count == 0) RenderEmpty("Every account is hidden in the tray", "Turn on Tray for an account in the dashboard's Accounts and Settings.");
            else RenderEmpty("Every provider is hidden in the trays", "Turn on Show in tray for a provider in the dashboard's Accounts and Settings.");
        }
        if (entrance is not null) ContinueEntrance(entrance);
        RenderFooter();
        if (busy || staleSample) DisableMutations();
        var quotaScroll = antigravityScroll;
        var quotaOffset = antigravityOffset;
        Dispatcher.BeginInvoke(new Action(() =>
        {
            ContentScroll.ScrollToVerticalOffset(offset);
            quotaScroll?.ScrollToHorizontalOffset(quotaOffset);
            UpdateFade();
        }), DispatcherPriority.Loaded);
    }

    private List<(string Uid, double Opacity, double Y)>? EntranceInProgress()
    {
        if (!IsVisible || !Motion.Enabled) return null;
        var blocks = ContentPanel.Children.OfType<FrameworkElement>()
            .Select(block => (block.Uid, block.Opacity, Y: block.RenderTransform is TranslateTransform shift ? shift.Y : 0)).ToList();
        return blocks.Any(block => block.Opacity < 0.999 || Math.Abs(block.Y) > 0.01) ? blocks : null;
    }

    private void ContinueEntrance(List<(string Uid, double Opacity, double Y)> before)
    {
        var blocks = ContentPanel.Children.OfType<FrameworkElement>().ToList();
        for (var i = 0; i < blocks.Count; i++)
        {
            var block = blocks[i];
            var match = before.FindIndex(old => old.Uid.Length > 0 && old.Uid == block.Uid);
            if (match < 0) match = i < before.Count ? i : -1;
            if (match < 0) continue;
            var (_, opacity, y) = before[match];
            if (opacity >= 0.999 && Math.Abs(y) <= 0.01) continue;
            var shift = new TranslateTransform(0, y);
            block.RenderTransform = shift;
            block.Opacity = opacity;
            Motion.To(block, OpacityProperty, 1, 240 * Math.Cbrt(Math.Max(0, 1 - opacity)), from: opacity);
            if (Math.Abs(y) > 0.01) Motion.To(shift, TranslateTransform.YProperty, 0, 380 * Math.Cbrt(Math.Min(1, Math.Abs(y) / 8)), from: y);
        }
    }

    private static string PendingResets(AccountDashboard sample) => string.Join("\n", sample.ShownAccounts.SelectMany(account =>
        account.Windows.Where(window => Formatting.PendingReset(account, window) is not null).Select(window => account.Id + "|" + window.Key)));

    internal void ReevaluateResets()
    {
        if (dashboard is null || PendingResets(dashboard) == pendingResets) return;
        PaintSample();
        SampleChanged?.Invoke();
    }

    private void RenderEmpty(string title, string message)
    {
        ContentPanel.Children.Clear();
        var panel = new StackPanel { Margin = new Thickness(14, 12, 14, 12) };
        panel.Children.Add(Ui.Text(title, 13, "Ink", FontWeights.SemiBold));
        var text = Ui.Text(message, 12, "Ink3", wrap: true); text.Margin = new Thickness(0, 3, 0, 0); panel.Children.Add(text);
        ContentPanel.Children.Add(Card(panel));
    }

    private Border StaleBanner()
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        row.Children.Add(Icons.Icon("alertCircle", 15, Theme.Brush("WarnText")));
        var text = Ui.Text("Showing the last confirmed sample. Refresh to verify current usage, accounts and settings.", 12, "WarnText", wrap: true);
        text.Margin = new Thickness(8, 0, 0, 0); row.Children.Add(text);
        return new Border { Background = Theme.Brush("WarnSoft"), BorderBrush = Theme.Brush("WarnLine"), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(8), Padding = new Thickness(10, 8, 10, 8), Margin = new Thickness(0, 0, 0, 6), Child = row, Uid = "stale" };
    }

    private static Border Card(UIElement child) => new()
    {
        Child = child, Background = Theme.Brush("Card"), BorderBrush = Theme.Brush("Rule"), BorderThickness = new Thickness(1),
        CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 0, 0, 6), SnapsToDevicePixels = true,
    };

    private Meter MeterFor(string key, MeterKind kind)
    {
        if (!meters.TryGetValue(key, out var meter) || meter.Kind != kind) { meter = new Meter(key, kind); meters[key] = meter; }
        else Ui.Detach(meter);
        return meter;
    }

    private Meter ShowMeter(string key, MeterKind kind, MeterSpec spec)
    {
        var meter = MeterFor(key, kind);
        meter.Update(spec, animate: IsVisible && meter.HasShownTarget);
        return meter;
    }


    internal static QuotaWindow[] UsageWindows(DashboardAccount account) => Formatting.VisibleWindows(account)
        .Where(window => !Formatting.IsMoney(window) && window.Key != "session_reset_allowance")
        .Where(window => account.Provider != "qwen" || !Formatting.IsQwenDuplicateMetadata(window) && !window.Key.StartsWith("addon-", StringComparison.Ordinal))
        .ToArray();

    internal static QuotaWindow[] Meters(DashboardAccount account) => UsageWindows(account)
        .Where(window => !Formatting.IsMoney(window) && !(window.Unlimited && window.Enabled != false)).ToArray();

    internal static QuotaWindow? ClaudeWindow(DashboardAccount account, string key)
    {
        return Meters(account).FirstOrDefault(window => window.Key == key);
    }

    internal static List<Column> Columns(string provider, DashboardAccount[] accounts)
    {
        if (provider == "claude")
        {
            var columns = new List<Column> { new("5h", "5-hour", a => ClaudeWindow(a, "five_hour")), new("week", "Weekly", a => ClaudeWindow(a, "seven_day")) };
            if (accounts.Any(account => account.IsMaxPlanAccount || account.Windows.Exists(Formatting.IsFable)))
                columns.Add(new("fable", "Fable", a => Formatting.VisibleWindows(a).FirstOrDefault(Formatting.IsFable)));
            return columns;
        }
        if (provider == "codex")
            return new() { new("5h", "5-hour", a => Formatting.CodexPrimaryWindows(a).FirstOrDefault(w => w.Key == "five_hour")), new("week", "Weekly", a => Formatting.CodexPrimaryWindows(a).FirstOrDefault(w => w.Key == "seven_day")) };
        var rated = accounts.Where(account => account.Status is not ("no_quota" or "needs_sign_in")).ToArray();
        if (rated.Length == 0) return new();
        if (!rated.SelectMany(Meters).Any() && rated.Any(account => account.Status is "error" or "unavailable"))
            return AgyQuotaKeys.Select(item => new Column(item.Key, item.Caption, account => AntigravityWindow(account, item.Key))).ToList();
        var legacy = rated.Where(account => !account.UsesAgyQuota).ToArray();
        var legacyColumns = AntigravityColumns(legacy, false, new HashSet<string>(StringComparer.Ordinal));
        return rated.Any(account => account.UsesAgyQuota)
            ? AntigravityColumns(rated, true, legacyColumns.Select(column => column.Key).ToHashSet(StringComparer.Ordinal))
            : legacyColumns;
    }

    private static List<Column> AntigravityColumns(DashboardAccount[] accounts, bool agy, HashSet<string> legacyKeys)
    {
        var marked = accounts.Where(account => account.UsesAgyQuota).SelectMany(Meters).ToArray();
        var legacy = accounts.Where(account => !account.UsesAgyQuota).SelectMany(Meters).ToArray();
        var keys = marked.Concat(legacy).Select(window => window.Key).ToHashSet(StringComparer.Ordinal);
        bool hasLegacy = AntigravityKeys.Any(item => keys.Contains(item.Key));
        var canonical = agy ? AgyQuotaKeys.Where(item => hasLegacy || keys.Contains(item.Key))
            : AntigravityKeys.Where(_ => hasLegacy);
        var columns = canonical
            .Select(item => new Column(item.Key, item.Caption, account => AntigravityWindow(account, item.Key))).ToList();
        var included = columns.Select(column => column.Key).ToHashSet(StringComparer.Ordinal);
        if (agy) included.UnionWith(columns.Select(column => "cli-" + column.Key));
        foreach (var (windows, usesAgy) in new[] { (marked, true), (legacy, false) })
        {
            foreach (var sample in windows)
            {
                if (agy && !usesAgy && !legacyKeys.Contains(sample.Key)) continue;
                if (!included.Add(sample.Key)) continue;
                var caption = string.IsNullOrEmpty(sample.Label) ? "Usage" : sample.Label;
                columns.Add(new Column(sample.Key, caption, account => Meters(account).FirstOrDefault(w => w.Key == sample.Key),
                    LegacyEligible: !agy || legacyKeys.Contains(sample.Key)));
            }
        }
        return columns;
    }

    private static QuotaWindow? AntigravityWindow(DashboardAccount account, string key)
    {
        var windows = Meters(account);
        return windows.FirstOrDefault(window => window.Key == key)
            ?? (Formatting.IsAgyQuotaKey(key) ? windows.FirstOrDefault(window => window.Key == "cli-" + key) : null);
    }

    internal static DashboardAccount[] DetailAccounts(AccountDashboard sample, string provider) =>
        sample.ShownAccounts.Where(account => account.Provider == provider).ToArray();

    private UIElement AccountSection(string provider, DashboardAccount[] accounts)
    {
        var columns = Columns(provider, accounts);
        double acts = provider == "claude" ? 62 : 0;
        var stack = new StackPanel();
        var separate = provider == "antigravity" && columns.Count > 0;
        var overflow = separate && accounts.Any(account => account.UsesAgyQuota)
            && columns.Any(column => !Formatting.IsAgyQuotaKey(column.Key));
        var widths = overflow ? columns.Select(column =>
        {
            var caption = Ui.Text(column.Caption, 11, "Ink3", FontWeights.Medium);
            caption.FontFamily = FontFamily;
            return Math.Max(112, Math.Ceiling(Ui.TextWidth(caption, VisualTreeHelper.GetDpi(this).PixelsPerDip)) + 4);
        }).ToArray() : null;
        stack.Children.Add(SectionHeader(provider, accounts, columns, acts, separateCaptions: separate));
        var rows = new StackPanel();
        var layout = stack;
        QuotaScroll? scroll = null;
        if (overflow)
        {
            layout = new StackPanel();
            scroll = new QuotaScroll
            {
                Uid = "antigravity-quota-scroll", Content = layout,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
                VerticalScrollBarVisibility = ScrollBarVisibility.Disabled,
                PanningMode = PanningMode.HorizontalOnly,
            };
            System.Windows.Automation.AutomationProperties.SetName(scroll, "Antigravity quota columns");
            scroll.Resources[typeof(ScrollBar)] = new Style(typeof(ScrollBar));
            antigravityScroll = scroll;
            stack.Children.Add(scroll);
        }
        if (separate) layout.Children.Add(CaptionRow(columns, acts, widths));
        for (int i = 0; i < accounts.Length; i++)
        {
            var account = accounts[i];
            rows.Children.Add(AccountRow(provider, account, columns, acts, separator: i > 0, widths));
            if (expanded.Contains(account.Id))
                rows.Children.Add(DetailsHost(AccountDetails(provider, account), open: true, scroll));
        }
        layout.Children.Add(rows);
        var card = Card(stack); card.Uid = "section:" + provider; card.Padding = new Thickness(0, 0, 0, 2);
        return card;
    }

    private FrameworkElement SectionHeader(string provider, DashboardAccount[] accounts, List<Column> columns, double acts, bool separateCaptions)
    {
        var grid = Ui.SectionGrid(columns.Count, acts);
        grid.Margin = new Thickness(12, 6, 10, 0); grid.MinHeight = 22;
        var mark = Ui.Mark(provider, 16); grid.Children.Add(mark);
        var identity = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var name = Ui.Text(Formatting.ProviderName(provider, accounts[0].ProviderLabel), 13.5, "Ink", FontWeights.SemiBold);
        name.Uid = "section-name";
        identity.Children.Add(name);
        var count = Ui.Text(accounts.Length.ToString(CultureInfo.CurrentCulture), 12, "Ink3"); count.Margin = new Thickness(7, 0, 0, 0); count.VerticalAlignment = VerticalAlignment.Bottom; count.Padding = new Thickness(0, 0, 0, 1);
        identity.Children.Add(count);
        if (separateCaptions)
        {
            var line = new DockPanel { Margin = new Thickness(12, 6, 10, 0), MinHeight = 22, LastChildFill = false };
            var head = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            var mark2 = Ui.Mark(provider, 16); mark2.Margin = new Thickness(3, 0, 17, 0); head.Children.Add(mark2); head.Children.Add(identity);
            if (!accounts.Any(account => account.UsesAgyQuota)
                && columns.Any(column => AntigravityKeys.Any(item => item.Key == column.Key)))
            {
                var source = Ui.Text(AntigravityCliLabel, 12, "Ink3");
                source.Margin = new Thickness(9, 0, 0, 0);
                source.VerticalAlignment = VerticalAlignment.Center;
                head.Children.Add(source);
            }
            line.Children.Add(head);
            return line;
        }
        Grid.SetColumn(identity, 2); grid.Children.Add(identity);
        for (int i = 0; i < columns.Count; i++)
        {
            var last = i == columns.Count - 1;
            var caption = Ui.Text(columns[i].Caption, 11, "Ink3", FontWeights.Medium, trim: !last);
            caption.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(caption, Ui.MeterColumn(i));
            Grid.SetColumnSpan(caption, last ? 3 : 2);
            grid.Children.Add(caption);
        }
        return grid;
    }

    private static FrameworkElement CaptionRow(List<Column> columns, double acts, double[]? widths)
    {
        var grid = Ui.SectionGrid(columns.Count, acts, meterWidths: widths);
        grid.Margin = new Thickness(12, 6, 10, 0);
        for (int i = 0; i < columns.Count; i++)
        {
            var last = i == columns.Count - 1;
            var caption = Ui.Text(columns[i].Caption, 11, "Ink3", FontWeights.Medium, trim: widths is null && !last);
            caption.Uid = "agy-caption:" + columns[i].Key;
            if (widths is null && !last) caption.ToolTip = Ui.Tip(columns[i].Caption);
            Grid.SetColumn(caption, Ui.MeterColumn(i));
            Grid.SetColumnSpan(caption, widths is null ? (last ? 3 : 2) : 1);
            grid.Children.Add(caption);
        }
        return grid;
    }

    private static string ShortName(DashboardAccount account) => (account.Email ?? account.Label).Split('@')[0];

    private FrameworkElement AccountRow(string provider, DashboardAccount account, List<Column> columns, double acts, bool separator, double[]? widths)
    {
        var grid = Ui.SectionGrid(columns.Count, acts, meterWidths: widths);
        grid.Margin = new Thickness(12, 6, 10, 6); grid.MinHeight = 33;
        var mark = Ui.Mark(provider, 20); grid.Children.Add(mark);
        var identity = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        var email = Ui.Text(Formatting.AccountHeading(account), 13, "Ink", FontWeights.Medium, trim: true);
        email.Uid = "account-heading:" + account.Id;
        identity.Children.Add(email);
        identity.Children.Add(RowMeta(account, OpenText(account.Id)));
        identity.ToolTip = Ui.Tip(string.Join(" · ", new[] { account.Email ?? account.Label, Formatting.PlanLabel(account.Plan, account.Provider), account.ProvenanceLabel, account.SampledAt is null ? "" : "sampled " + Formatting.Relative(account.SampledAt ?? account.FetchedAt) }.Where(part => !string.IsNullOrEmpty(part))));
        Grid.SetColumn(identity, 2); grid.Children.Add(identity);
        if (account.Status == "needs_sign_in" && (columns.Count == 0 || !Meters(account).Any()))
        {
            var quiet = Ui.Text(account.Message is { Length: > 0 } && account.Message.Length < 90 ? account.Message : "Sign-in required", 12, "Ink3", trim: true);
            quiet.Uid = "sign-in:" + account.Id;
            quiet.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(quiet, Ui.MeterColumn(0)); Grid.SetColumnSpan(quiet, Math.Max(1, columns.Count) * 2 - 1); grid.Children.Add(quiet);
        }
        else for (int i = 0; i < columns.Count; i++)
        {
            var cell = Cell(provider, account, columns[i]);
            if (cell is null) continue;
            Grid.SetColumn(cell, Ui.MeterColumn(i));
            Grid.SetColumnSpan(cell, 1);
            grid.Children.Add(cell);
        }
        var slot = ActionSlot(account);
        if (slot is not null) { var surface = SlotSurface(slot); Grid.SetColumn(surface, Ui.ActsColumn(columns.Count)); grid.Children.Add(surface); }
        return RowShell(grid, account.Id, separator, () => ToggleDetails(account.Id), "View usage details for " + (account.Email ?? account.Label), columns.Count);
    }

    private static TextBlock RowMeta(DashboardAccount account, string? openText)
    {
        if (openText is not null)
        {
            var running = Ui.Text(openText, 11.5, "Ink3", trim: true);
            running.Uid = "account-meta:" + account.Id;
            return running;
        }
        var parts = Formatting.AccountEmailLine(account) is { } email
            ? new[] { email }
            : new[] { account.ProvenanceLabel, Formatting.PlanLabel(account.Plan, account.Provider), Formatting.Relative(account.SampledAt ?? account.FetchedAt) }.Where(part => !string.IsNullOrEmpty(part)).ToArray();
        var text = Ui.Text(string.Join(" · ", parts), 11.5, "Ink3", trim: true);
        text.Uid = "account-meta:" + account.Id;
        if (account.SignInNeededText is { } needed)
        {
            text.Text = ""; text.Inlines.Add(new Run(needed) { Foreground = Theme.Brush("WarnText"), FontWeight = FontWeights.SemiBold });
            if (Formatting.AccountEmailLine(account) is { } address) text.Inlines.Add(new Run(" · " + address));
        }
        else if (account.Status == "needs_sign_in")
        {
            text.Text = ""; text.Inlines.Add(new Run(StatusWord(account)) { Foreground = Theme.Brush("WarnText"), FontWeight = FontWeights.SemiBold });
            var detail = string.Join(" · ", new[] { Formatting.AccountEmailLine(account), account.ProvenanceLabel }.Where(part => !string.IsNullOrEmpty(part)));
            if (detail.Length > 0) text.Inlines.Add(new Run(" · " + detail));
        }
        if (account.Status is not ("ok" or "cached" or "needs_sign_in")) text.Inlines.Add(new Run(" · " + StatusWord(account)));
        return text;
    }

    private FrameworkElement? Cell(string provider, DashboardAccount account, Column column)
    {
        var key = account.Id + "|" + column.Key;
        if (provider == "claude" && column.Key == "fable")
        {
            var (cell, fable) = FableCellOf(account);
            return cell switch
            {
                FableCell.Window => ShowMeter(key, MeterKind.Compact, CompactSpec(account, fable!)),
                FableCell.NotOnPlan => MutedMeter(key, "This Claude plan has no Fable usage window.", "Not on plan"),
                FableCell.NotReported => ShowMeter(key, MeterKind.Compact, new MeterSpec(null, "Fable usage is not reported yet. It appears here as its own weekly window once the dashboard sends one.", NaText: "Not reported yet")),
                FableCell.Unavailable => ShowMeter(key, MeterKind.Compact, new MeterSpec(null, "Fable usage is unavailable.")),
                _ => null,
            };
        }
        if (provider == "antigravity" && account.Status == "no_quota") return null;
        var answered = account.Status is "ok" or "cached";
        if (provider == "antigravity" && answered && !account.UsesAgyQuota && !column.LegacyEligible) return null;
        var window = column.Pick(account);
        if (window is null)
        {
            if (provider != "antigravity" || (account.UsesAgyQuota && answered)) return null;
            var label = AntigravityMissingLabel(account, column.Key);
            return MutedMeter(key, column.Key.StartsWith("cli-", StringComparison.Ordinal) ? AntigravityCliLabel : column.Caption, label);
        }
        if (provider == "antigravity" && window.Status == "unavailable")
            return MutedMeter(key, Formatting.WindowLabel(account, window), "Unavailable");
        var meter = ShowMeter(key, MeterKind.Compact, CompactSpec(account, window));
        meter.Margin = new Thickness(0, 0, 8, 0);
        return meter;
    }

    internal enum FableCell { None, Window, Unavailable, NotReported, NotOnPlan }

    internal static (FableCell Cell, QuotaWindow? Window) FableCellOf(DashboardAccount account)
    {
        if (account.Provider != "claude") return (FableCell.None, null);
        if (Formatting.VisibleWindows(account).FirstOrDefault(Formatting.IsFable) is { } fable) return (FableCell.Window, fable);
        if (account.Windows.Exists(Formatting.IsFable)) return (FableCell.Unavailable, null);
        if (account.IsProPlanAccount) return (FableCell.NotOnPlan, null);
        if (!account.IsMaxPlanAccount) return (FableCell.None, null);
        return (account.Status is ("ok" or "cached") ? FableCell.NotReported : FableCell.Unavailable, null);
    }

    internal static string AntigravityMissingLabel(DashboardAccount account, string key)
    {
        if (account.Status == "ok" && !Formatting.IsAgyQuotaKey(key) && !AntigravityKeys.Any(item => item.Key == key)
            && Meters(account).Any(window => window.Cached != true && window.Status is not ("cached" or "unavailable")))
            return "Not reported";
        return "Unavailable";
    }

    private Meter MutedMeter(string key, string tooltip, string text)
    {
        var meter = ShowMeter(key, MeterKind.Compact, new MeterSpec(null, tooltip, NaText: text));
        meter.Margin = new Thickness(0);
        return meter;
    }

    private static MeterSpec CompactSpec(DashboardAccount account, QuotaWindow window)
    {
        if (Formatting.PendingReset(account, window) is DateTimeOffset reset) return PendingSpec(account, window, reset, MeterKind.Compact);
        var used = window.Unlimited || window.Enabled == false ? null : window.DisplayPercent;
        var na = window.Enabled == false ? "Disabled" : window.Unlimited ? "Unlimited" : "Unavailable";
        return new MeterSpec(used, MeterTip(account, window), Reset: Formatting.ResetShort(window.ResetAt), ResetSoon: ResetSoon(window.ResetAt), NaText: na,
            ResetFallbacks: Formatting.ResetFallbacks(window.ResetAt));
    }

    private static MeterSpec PendingSpec(DashboardAccount account, QuotaWindow window, DateTimeOffset reset, MeterKind kind, string? label = null)
    {
        var parts = new List<string> { Formatting.WindowLabel(account, window), Formatting.ResetPendingLong(reset), "The last reading was taken before this reset, so it is not shown" };
        var sampled = window.SampledAt ?? account.SampledAt;
        parts.Add(sampled is null ? "Sample time unavailable" : Formatting.WindowSample(sampled));
        var tip = string.Join(" · ", parts);
        var forms = Formatting.PendingForms(reset);
        return kind switch
        {
            MeterKind.Compact => new MeterSpec(null, tip, NaText: forms[0], NaFallbacks: forms[1..]),
            MeterKind.Labeled => new MeterSpec(null, tip, Label: label, Reset: Formatting.ResetAt(reset), NaText: "Pending"),
            _ => new MeterSpec(null, tip, Label: label, Reset: Formatting.ResetPendingLong(reset), NaText: "Pending"),
        };
    }

    private static bool ResetSoon(string? reset) => DateTimeOffset.TryParse(reset, out var at) && at - Formatting.Now() < TimeSpan.FromHours(2) && at > Formatting.Now();

    private static string MeterTip(DashboardAccount account, QuotaWindow window)
    {
        var parts = new List<string> { Formatting.WindowLabel(account, window) };
        if (window.Enabled == false) parts.Add("Disabled");
        else if (window.Unlimited) parts.Add("Unlimited");
        else if (window.DisplayPercent is double used)
        {
            var text = Formatting.Percent(used) + " used";
            if (AmountText(account, window) is { } line) text += " (" + line + ")";
            if (used > 100) text += " · +" + Formatting.Percent(used - 100) + " over";
            parts.Add(text);
        }
        else parts.Add("Unavailable: no reading, not zero");
        parts.Add(window.ResetAt is null ? "No reset reported" : Formatting.ResetLong(window.ResetAt));
        if (window.Status == "cached") parts.Add("Cached · " + Formatting.WindowSample(window.SampledAt));
        else if (account.SampledAt is not null) parts.Add("Sampled " + Formatting.Relative(account.SampledAt));
        return string.Join(" · ", parts);
    }

    private FrameworkElement? ActionSlot(DashboardAccount account)
    {
        if (account.Provider != "claude") return null;
        var id = account.Capabilities.ClaudeProfileId;
        if (!Formatting.IsSafeClaudeProfile(id)) return null;
        var pair = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
        var openRunning = OpenRunning(account.Id);
        foreach (var platform in new[] { "mac", "windows" }.Where(account.Capabilities.ClaudePlatforms.Contains))
        {
            var name = platform == "mac" ? "Mac" : "Windows";
            var signIn = account.SignInNeededPlatforms.Contains(platform);
            var button = new Button { Style = (Style)FindResource("IconButton"), Content = Icons.PlatformGlyph(platform, 16, Theme.Brush(signIn ? "WarnText" : "Ink2")), ToolTip = Ui.Tip(OpenTip(account, platform)), Margin = new Thickness(pair.Children.Count > 0 ? 6 : 0, 0, 0, 0), Uid = "mutation", IsEnabled = !openRunning, Tag = (Func<bool>)(() => !OpenRunning(account.Id)) };
            System.Windows.Automation.AutomationProperties.SetName(button, signIn ? "Open on " + name + ", sign-in needed" : "Open on " + name);
            button.Click += async (_, _) => await OpenClaude(account, platform);
            pair.Children.Add(button);
        }
        return pair;
    }

    internal static string OpenTip(DashboardAccount account, string platform)
    {
        var name = platform == "mac" ? "Mac" : "Windows";
        return account.SignInNeededPlatforms.Contains(platform)
            ? "Claude Desktop needs a sign-in on " + name + ". Open shows the Claude Desktop sign-in window for " + (account.Email ?? account.Label) + "; sign in once on that computer. Claude Code sign-ins are checked separately."
            : "Open " + (account.Email ?? account.Label) + " in Claude on " + name;
    }

    private static FrameworkElement SlotSurface(FrameworkElement slot)
    {
        var surface = new Grid { Background = Brushes.Transparent, Uid = "slot", VerticalAlignment = VerticalAlignment.Center };
        surface.MouseLeftButtonDown += (_, e) => e.Handled = true;
        surface.MouseLeftButtonUp += (_, e) => e.Handled = true;
        surface.Children.Add(slot);
        return surface;
    }

    private FrameworkElement RowShell(FrameworkElement content, string id, bool separator, Action click, string tooltip, int meterColumns)
    {
        var root = new Grid { Background = Brushes.Transparent, Cursor = Cursors.Hand, Uid = "row:" + id, MinHeight = 45 };
        var hover = new Border { CornerRadius = new CornerRadius(8), Background = Theme.Brush("RowHover"), Opacity = expanded.Contains(id) ? 1 : 0 };
        var press = new Border { CornerRadius = new CornerRadius(8), Background = Theme.Brush("RowPress"), Opacity = 0, Margin = hover.Margin };
        root.Children.Add(hover); root.Children.Add(press);
        if (separator) root.Children.Add(new Border { Height = 1, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(46, 0, 12, 0), Background = Theme.Brush("Rule2"), IsHitTestVisible = false });
        root.Children.Add(content);
        var chevron = Icons.Icon("chevRight", 14, Theme.Brush("Ink4"));
        var isOpen = expanded.Contains(id);
        chevron.Opacity = isOpen ? 1 : 0; chevron.RenderTransformOrigin = new Point(0.5, 0.5);
        var slide = new TranslateTransform(isOpen ? 0 : -3, 0); var turn = new RotateTransform(isOpen ? 90 : 0);
        chevron.RenderTransform = new TransformGroup { Children = { turn, slide } };
        chevron.HorizontalAlignment = HorizontalAlignment.Right; chevron.VerticalAlignment = VerticalAlignment.Center;
        if (content is Grid grid && meterColumns >= 0) { Grid.SetColumn(chevron, Ui.TailColumn(meterColumns)); grid.Children.Add(chevron); }
        else { chevron.HorizontalAlignment = HorizontalAlignment.Right; chevron.Margin = new Thickness(0, 0, 10, 0); root.Children.Add(chevron); }
        root.ToolTip = null;
        bool pressed = false;
        root.MouseEnter += (_, _) =>
        {
            Motion.To(hover, OpacityProperty, 1, Motion.Fast);
            if (!expanded.Contains(id)) { Motion.To(chevron, OpacityProperty, 1, 160); Motion.To(slide, TranslateTransform.XProperty, 0, 220); }
            foreach (var meter in FindMeters(content)) meter.SetHover(true);
        };
        root.MouseLeave += (_, _) =>
        {
            pressed = false; Motion.To(press, OpacityProperty, 0, Motion.Fast);
            if (!expanded.Contains(id)) { Motion.To(hover, OpacityProperty, 0, Motion.Fast); Motion.To(chevron, OpacityProperty, 0, 160); Motion.To(slide, TranslateTransform.XProperty, -3, 220); }
            foreach (var meter in FindMeters(content)) meter.SetHover(false);
        };
        root.MouseLeftButtonDown += (_, e) => { pressed = true; Motion.To(press, OpacityProperty, 1, 80); };
        root.MouseLeftButtonUp += (_, e) =>
        {
            Motion.To(press, OpacityProperty, 0, Motion.Fast);
            if (!pressed) return;
            pressed = false; e.Handled = true;
            Motion.To(turn, RotateTransform.AngleProperty, expanded.Contains(id) ? 0 : 90, 220);
            click();
            if (!expanded.Contains(id) && !root.IsMouseOver) Motion.To(hover, OpacityProperty, 0, Motion.Fast);
        };
        System.Windows.Automation.AutomationProperties.SetName(root, tooltip);
        return root;
    }

    private static IEnumerable<Meter> FindMeters(DependencyObject parent)
    {
        foreach (var child in LogicalTreeHelper.GetChildren(parent).OfType<DependencyObject>())
        {
            if (child is Meter meter) { yield return meter; continue; }
            foreach (var nested in FindMeters(child)) yield return nested;
        }
    }


    private static int StatusRank(string status) => status switch { "ok" => 0, "cached" => 1, "needs_sign_in" => 2, "unavailable" => 3, "error" => 4, _ => 5 };

    private static DashboardAccount Representative(DashboardAccount[] accounts) => accounts
        .Select((account, index) => (account, index))
        .OrderBy(item => StatusRank(item.account.Status))
        .ThenByDescending(item => DateTimeOffset.TryParse(item.account.SampledAt ?? item.account.FetchedAt, out var at) ? at : DateTimeOffset.MinValue)
        .ThenBy(item => item.index).First().account;

    private static string StatusWord(DashboardAccount account) => string.IsNullOrEmpty(account.Badge) ? account.Status switch
    {
        "ok" => "Live", "cached" => "Cached", "needs_sign_in" => "Sign-in needed", "error" => "Refresh failed",
        "no_quota" => "No quota", _ => "Unavailable"
    } : account.Badge!;

    private static string Period(QuotaWindow window)
    {
        var text = window.Key + " " + window.Label;
        if (window.WindowMinutes == 300 || Regex.IsMatch(text, @"five.?hour|5.?hour|\b5h\b|5 hours|rolling", RegexOptions.IgnoreCase)) return "5h";
        if (window.WindowMinutes == 10080 || Regex.IsMatch(text, @"seven.?day|weekly|\bweek\b|7.?day", RegexOptions.IgnoreCase)) return "week";
        if (Regex.IsMatch(text, "month", RegexOptions.IgnoreCase)) return "month";
        return "other";
    }

    public static string ShortLabel(string provider, QuotaWindow window)
    {
        var period = Period(window);
        if (Formatting.IsFable(window)) return "Fable";
        if (Formatting.IsWeeklyScoped(window)) return Formatting.ScopedModelLabel(window);
        if (provider == "cursor") return window.Key switch { "plan-reported" => "Included", "autoPercentUsed" => "Cursor models", "apiPercentUsed" => "Other models", _ => window.Label };
        if (provider == "zai") return window.Key switch { "usage-1" => "5-hour tokens", "usage-2" => "Weekly tokens", "usage-3" => "Monthly requests", _ => window.Label };
        var per = period switch { "5h" => "5-hour", "week" => "Weekly", "month" => "Monthly", _ => null };
        if (provider == "opencode-go" && window.Key.StartsWith("console", StringComparison.OrdinalIgnoreCase)) return "Console " + (per ?? window.Label).ToLowerInvariant();
        if (provider == "mistral") return window.Label;
        return per ?? Formatting.WindowLabel(new DashboardAccount { Provider = provider }, window);
    }

    private static bool GlancesAsMoney(DashboardAccount account, QuotaWindow window)
    {
        if (!Formatting.IsMoney(window) || Formatting.IsApiCredits(window)) return false;
        return window.Enabled == false || Formatting.IsUnlimitedMoney(window) || CountWordsOf(account, window) is not null || MoneyWordsOf(window) is not null;
    }

    internal static string AmountPair(double used, double limit, string? unit)
    {
        var limitText = Math.Abs(limit) >= 1e6 ? Formatting.Compact(limit) : Formatting.Decimal2(limit);
        return Formatting.Compact(used) + " of " + limitText + (string.IsNullOrWhiteSpace(unit) ? "" : " " + unit);
    }

    internal static string? AmountText(DashboardAccount account, QuotaWindow window)
    {
        if (window.Status is not (null or "ok" or "cached")) return null;
        if (Formatting.PendingReset(account, window) is not null) return null;
        if (window.Used is not double used || window.Limit is not double limit) return null;
        if (!double.IsFinite(used) || !double.IsFinite(limit) || limit <= 0) return null;
        if (limit == 100 && string.IsNullOrEmpty(window.Unit)) return null;
        return AmountPair(used, limit, window.Unit);
    }

    private UIElement ProviderCard(string provider, DashboardAccount[] accounts, bool accountRow = false)
    {
        var representative = Representative(accounts);
        var rowId = accountRow ? "prov:" + provider + ":" + representative.Id : "prov:" + provider;
        var windows = UsageWindows(representative).Take(3).ToArray();
        var qwen = provider == "qwen";
        var grid = new Grid { Margin = new Thickness(12, 6, 10, 6), MinHeight = 40 };
        void Add(GridLength length) => grid.ColumnDefinitions.Add(new ColumnDefinition { Width = length });
        Add(new GridLength(24)); Add(new GridLength(12)); Add(new GridLength(170));
        int meterCount = qwen ? 1 : 3;
        for (int i = 0; i < meterCount; i++) { Add(new GridLength(12)); Add(new GridLength(1, GridUnitType.Star)); }
        if (qwen) { Add(new GridLength(12)); Add(GridLength.Auto); }
        Add(new GridLength(12)); Add(new GridLength(14));
        grid.Children.Add(Ui.Mark(provider, 24));
        var identity = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        identity.Children.Add(Ui.Text(Formatting.ProviderName(provider, representative.ProviderLabel), 13, "Ink", FontWeights.SemiBold, trim: true));
        if (accountRow)
        {
            var (who, state) = Formatting.AccountRowMeta(representative);
            var stateText = (who.Length > 0 ? " · " : "") + state;
            var line = new StackPanel { Orientation = Orientation.Horizontal };
            line.Children.Add(Ui.Text(Formatting.FitMiddle(who, 170 - Formatting.TextWidth(stateText, 11.5)), 11.5, "Ink3"));
            line.Children.Add(Ui.Text(stateText, 11.5, "Ink3"));
            var planLabel = Formatting.PlanLabel(representative.Plan, provider);
            var plan = planLabel.Length == 0 ? "" : $" ({planLabel})";
            line.ToolTip = Ui.Tip($"{Formatting.ProviderName(provider)} {representative.Email ?? representative.Label}{plan}: {StatusWord(representative).ToLowerInvariant()} {Formatting.Relative(representative.SampledAt ?? representative.FetchedAt)}.");
            line.Uid = "meta:" + representative.Id;
            identity.Children.Add(line);
        }
        else
        {
            var meta = accounts.Length > 1 ? $"{ShortName(representative)} · 1 of {accounts.Length}" : StatusWord(representative) + " " + Formatting.Relative(representative.SampledAt ?? representative.FetchedAt);
            var metaText = Ui.Text(meta.Trim(), 11.5, "Ink3", trim: true);
            metaText.Uid = "meta:" + representative.Id;
            if (accounts.Length > 1) metaText.ToolTip = Ui.Tip($"These meters are {representative.Email ?? representative.Label} ({StatusWord(representative).ToLowerInvariant()} {Formatting.Relative(representative.SampledAt)}). Details lists all {accounts.Length} accounts.");
            identity.Children.Add(metaText);
        }
        Grid.SetColumn(identity, 2); grid.Children.Add(identity);
        QuotaWindow[] moneyWindows = windows.Length > 0 ? [] : Formatting.VisibleWindows(representative).Where(window => GlancesAsMoney(representative, window)).Take(3).ToArray();
        if (moneyWindows.Length > 0)
        {
            var lines = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            foreach (var window in moneyWindows)
            {
                var tip = Formatting.WindowLabel(representative, window) + " · " + (window.ResetAt is null ? "No reset reported" : Formatting.ResetLong(window.ResetAt));
                if (window.Enabled == false && !Formatting.IsApiCredits(window)) tip += " · Disabled";
                if (window.Status == "cached") tip += " · Cached · " + Formatting.WindowSample(window.SampledAt);
                var line = new StackPanel { Orientation = Orientation.Horizontal, ToolTip = Ui.Tip(tip) };
                var label = Ui.Text(ShortLabel(provider, window), 12, "Ink2", FontWeights.Medium); label.Margin = new Thickness(0, 0, 8, 0);
                var amount = Ui.Text(RowAmount(representative, window), 12, "Ink", FontWeights.SemiBold);
                amount.Uid = "row-money:" + representative.Id + "|" + window.Key;
                line.Children.Add(label); line.Children.Add(amount); lines.Children.Add(line);
            }
            Grid.SetColumn(lines, 4); Grid.SetColumnSpan(lines, meterCount * 2 - 1); grid.Children.Add(lines);
        }
        else if (windows.Length == 0)
        {
            var empty = Ui.Text(representative.Message is { Length: > 0 and < 120 } ? representative.Message : representative.Status == "needs_sign_in" ? "Sign-in required" : "Usage unavailable", 12, "Ink3", trim: true);
            empty.Uid = "row-note:" + representative.Id;
            empty.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(empty, 4); Grid.SetColumnSpan(empty, meterCount * 2 - 1); grid.Children.Add(empty);
        }
        else for (int i = 0; i < Math.Min(meterCount, windows.Length); i++)
        {
            var window = windows[i];
            var used = window.Unlimited || window.Enabled == false ? null : window.DisplayPercent;
            var meter = ShowMeter(representative.Id + "|" + window.Key, MeterKind.Labeled, Formatting.PendingReset(representative, window) is DateTimeOffset pending
                ? PendingSpec(representative, window, pending, MeterKind.Labeled, ShortLabel(provider, window))
                : new MeterSpec(used, MeterTip(representative, window), Label: ShortLabel(provider, window),
                Reset: window.ResetAt is null ? null : Formatting.ResetShort(window.ResetAt), ResetSoon: ResetSoon(window.ResetAt),
                Amount: qwen || windows.Length == 1 ? AmountText(representative, window) : null, NaText: window.Enabled == false ? "Disabled" : window.Unlimited ? "Unlimited" : "Unavailable"));
            Grid.SetColumn(meter, 4 + 2 * i); grid.Children.Add(meter);
        }
        if (qwen)
        {
            var packs = Formatting.QwenPacks(representative);
            if (packs.Length > 0) { var button = QwenPacksButton(packs); Grid.SetColumn(button, 6); grid.Children.Add(button); }
        }
        var row = RowShell(grid, rowId, false, () => ToggleDetails(rowId), accountRow
            ? "View " + Formatting.ProviderName(provider) + " " + (representative.Email ?? representative.Label) + " usage windows, balances and reset times"
            : "View all " + Formatting.ProviderName(provider) + " usage windows, balances and reset times", -1);
        var stack = new StackPanel();
        stack.Children.Add(row);
        if (expanded.Contains(rowId)) stack.Children.Add(DetailsHost(ProviderDetails(provider, accounts), open: true));
        var card = Card(stack); card.Uid = accountRow ? "provider:" + provider + ":" + representative.Id : "provider:" + provider;
        return card;
    }

    internal static string PackButtonWords(int packs, int withCredit) =>
        $"{Formatting.Amount(packs, "packs")} · {withCredit} with credit";

    internal static List<string> PackAmountWords(QuotaWindow item)
    {
        var amounts = new List<string>();
        if (item.Used is double used && double.IsFinite(used) && used >= 0) amounts.Add("Used " + Formatting.Amount(used, item.Unit));
        if (item.Limit is double limit && double.IsFinite(limit) && limit >= 0) amounts.Add("Limit " + Formatting.Amount(limit, item.Unit));
        if (item.Remaining is double remaining && double.IsFinite(remaining) && remaining >= 0) amounts.Add("Remaining " + Formatting.Amount(remaining, item.Unit));
        return amounts;
    }

    private Button QwenPacksButton(QuotaWindow[] packs)
    {
        var withCredit = packs.Where(pack => Formatting.HasUsableCredit(pack)).ToArray();
        var next = withCredit.Select(pack => DateTimeOffset.TryParse(pack.ExpiresAt, out var at) ? at : (DateTimeOffset?)null).Where(at => at > Formatting.Now()).OrderBy(at => at).FirstOrDefault();
        var content = new Grid();
        content.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        content.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        content.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var pack = Icons.Icon("pack", 15, Theme.Brush("Ink3")); pack.Margin = new Thickness(0, 0, 8, 0); content.Children.Add(pack);
        var words = new StackPanel();
        words.Children.Add(Ui.Text(PackButtonWords(packs.Length, withCredit.Length), 12, "Ink", FontWeights.SemiBold));
        words.Children.Add(Ui.Text(withCredit.Any(item => !DateTimeOffset.TryParse(item.ExpiresAt, out _)) ? "Expiry unavailable" : next is DateTimeOffset expires ? "next expires " + expires.ToLocalTime().ToString("MMM d", CultureInfo.CurrentCulture) : withCredit.Length == 0 ? "none with credit" : "Expiry unavailable", 11.5, "Ink3"));
        Grid.SetColumn(words, 1); content.Children.Add(words);
        var chevron = Icons.Icon("chevDown", 13, Theme.Brush("Ink3")); chevron.Margin = new Thickness(10, 0, 0, 0); chevron.RenderTransformOrigin = new Point(0.5, 0.5); chevron.RenderTransform = new RotateTransform();
        Grid.SetColumn(chevron, 2); content.Children.Add(chevron);
        var button = new Button { Style = (Style)FindResource("AtlasButton"), Content = content, Height = 38, Padding = new Thickness(10, 0, 9, 0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Uid = "qwen-packs" };
        button.ToolTip = Ui.Tip("Every Qwen credit pack, with what is left and when it expires");
        button.Click += (_, _) =>
        {
            var list = new StackPanel { MaxWidth = 380 };
            foreach (var item in packs)
            {
                var detail = new StackPanel { Margin = new Thickness(8, 6, 8, 6) };
                detail.Children.Add(Ui.Text(item.Label + " · " + Formatting.PackStatus(item), 12.5, "Ink", FontWeights.SemiBold, wrap: true));
                var amounts = PackAmountWords(item);
                detail.Children.Add(Ui.Text(amounts.Count > 0 ? string.Join(" · ", amounts) : "Pack amount unavailable", 12, "Ink2", wrap: true));
                detail.Children.Add(Ui.Text(Formatting.Expiration(item.ExpiresAt), 11.5, "Ink3", wrap: true));
                if (item.Status == "cached") detail.Children.Add(Ui.Text("Cached · " + Formatting.WindowSample(item.SampledAt), 11.5, "Ink3", wrap: true));
                list.Children.Add(detail);
            }
            var scroll = new ScrollViewer { Content = list, MaxHeight = Math.Min(460, SystemParameters.WorkArea.Height - 80), VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
            scroll.Resources.Add(typeof(ScrollBar), FindResource("ThinScrollBar"));
            ShowPopup(Menus.Create(button, scroll, PlacementMode.Bottom, 300), chevron);
        };
        return button;
    }

    private void ShowPopup(Popup popup, FrameworkElement? chevron = null)
    {
        openPopup?.SetCurrentValue(Popup.IsOpenProperty, false);
        openPopup = popup; popupOpen = true;
        if (chevron?.RenderTransform is RotateTransform turn) Motion.To(turn, RotateTransform.AngleProperty, 180, 220);
        popup.Closed += (_, _) =>
        {
            popupOpen = false;
            if (chevron?.RenderTransform is RotateTransform back) Motion.To(back, RotateTransform.AngleProperty, 0, 220);
            if (ReferenceEquals(openPopup, popup)) openPopup = null;
            Dispatcher.BeginInvoke(new Action(() => { if (!IsActive && IsVisible && !signInVisible) HidePopup(); }), DispatcherPriority.Background);
        };
        popup.IsOpen = true;
    }


    private void ToggleDetails(string id)
    {
        if (!expanded.Add(id)) expanded.Remove(id);
        var row = FindByUid(ContentPanel, "row:" + id);
        if (row?.Parent is not StackPanel stack) { RenderDashboard(); return; }
        var index = stack.Children.IndexOf(row);
        var next = index + 1 < stack.Children.Count ? stack.Children[index + 1] as FrameworkElement : null;
        if (next?.Uid == "details")
        {
            if (expanded.Contains(id)) return;
            CollapseDetails(next);
            return;
        }
        if (!expanded.Contains(id) || dashboard is null) return;
        FrameworkElement body;
        QuotaScroll? scroll = null;
        if (id.StartsWith("prov:", StringComparison.Ordinal))
        {
            var rest = id[5..];
            var colon = rest.IndexOf(':');
            var provider = colon < 0 ? rest : rest[..colon];
            var accounts = DetailAccounts(dashboard, provider);
            if (colon >= 0)
            {
                var accountId = rest[(colon + 1)..];
                accounts = accounts.Where(account => account.Id == accountId).ToArray();
                if (accounts.Length == 0) return;
            }
            body = ProviderDetails(provider, accounts);
        }
        else
        {
            var account = dashboard.ShownAccounts.FirstOrDefault(candidate => candidate.Id == id);
            if (account is null) return;
            body = AccountDetails(account.Provider, account);
            if (account.Provider == "antigravity") scroll = antigravityScroll;
        }
        stack.Children.Insert(index + 1, DetailsHost(body, open: false, scroll));
        if (busy || staleSample) DisableMutations();
    }

    private static FrameworkElement? FindByUid(DependencyObject parent, string uid)
    {
        foreach (var child in LogicalTreeHelper.GetChildren(parent).OfType<FrameworkElement>())
        {
            if (child.Uid == uid) return child;
            var nested = FindByUid(child, uid);
            if (nested is not null) return nested;
        }
        return null;
    }

    private FrameworkElement DetailsHost(FrameworkElement body, bool open, QuotaScroll? scroll = null)
    {
        var inner = new Border { Padding = new Thickness(46, 10, 14, 14), Child = body, RenderTransform = new TranslateTransform() };
        var host = new Border { Child = inner, ClipToBounds = true, Uid = "details" };
        if (scroll is not null)
        {
            host.HorizontalAlignment = HorizontalAlignment.Left;
            host.SetBinding(WidthProperty, new Binding(nameof(ScrollViewer.ViewportWidth)) { Source = scroll });
            var anchored = new TranslateTransform();
            BindingOperations.SetBinding(anchored, TranslateTransform.XProperty,
                new Binding(nameof(ScrollViewer.HorizontalOffset)) { Source = scroll });
            host.RenderTransform = anchored;
        }
        if (open || !Motion.Enabled) return host;
        host.Height = 0; inner.Opacity = 0;
        host.Loaded += (_, _) =>
        {
            inner.Measure(new Size(Math.Max(100, host.ActualWidth), double.PositiveInfinity));
            var height = inner.DesiredSize.Height;
            Motion.To(host, HeightProperty, height, 320, Motion.InOut, from: 0, completed: (_, _) => { host.BeginAnimation(HeightProperty, null); host.Height = double.NaN; UpdateFade(); });
            Motion.To(inner, OpacityProperty, 1, 220, delay: 60, from: 0);
            Motion.To((TranslateTransform)inner.RenderTransform, TranslateTransform.YProperty, 0, 300, delay: 60, from: -4);
        };
        return host;
    }

    private void CollapseDetails(FrameworkElement host)
    {
        if (!Motion.Enabled) { Ui.Detach(host); UpdateFade(); return; }
        Motion.To(host, HeightProperty, 0, 300, Motion.InOut, from: host.ActualHeight, completed: (_, _) => { Ui.Detach(host); UpdateFade(); });
        if (host is Border { Child: UIElement inner }) Motion.To(inner, OpacityProperty, 0, 180);
    }

    private FrameworkElement AccountDetails(string provider, DashboardAccount account)
    {
        var panel = new StackPanel();
        panel.Children.Add(DetailWindows(account));
        AddDetailFooter(panel, account);
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 10, 0, 0) };
        if (provider == "claude" && Formatting.IsSafeClaudeProfile(account.Capabilities.ClaudeProfileId))
            foreach (var platform in new[] { "mac", "windows" }.Where(account.Capabilities.ClaudePlatforms.Contains))
            {
                var name = platform == "mac" ? "Mac" : "Windows";
                var signIn = account.SignInNeededPlatforms.Contains(platform);
                var button = Ui.Button(signIn ? "Open on " + name + " to sign in" : "Open on " + name, icon: Icons.PlatformGlyph(platform, 14, Theme.Brush(signIn ? "WarnText" : "Ink2")));
                button.ToolTip = Ui.Tip(OpenTip(account, platform));
                button.Margin = new Thickness(0, 0, 8, 0); button.Uid = "mutation"; button.IsEnabled = !OpenRunning(account.Id); button.Tag = (Func<bool>)(() => !OpenRunning(account.Id));
                button.Click += async (_, _) => await OpenClaude(account, platform);
                actions.Children.Add(button);
            }
        if (actions.Children.Count > 0) panel.Children.Add(actions);
        return panel;
    }

    private FrameworkElement ProviderDetails(string provider, DashboardAccount[] accounts)
    {
        var panel = new StackPanel();
        for (int i = 0; i < accounts.Length; i++)
        {
            var account = accounts[i];
            var block = new StackPanel { Margin = new Thickness(0, i == 0 ? 0 : 12, 0, 0) };
            if (accounts.Length > 1)
            {
                var head = Ui.Text(string.Join(" · ", new[] { account.Email ?? account.Label, Formatting.PlanLabel(account.Plan, account.Provider), StatusWord(account) }.Where(part => !string.IsNullOrEmpty(part))), 12, "Ink2", FontWeights.SemiBold, trim: true);
                head.Margin = new Thickness(0, 0, 0, 8); block.Children.Add(head);
            }
            block.Children.Add(DetailWindows(account));
            AddDetailFooter(block, account);
            if (i > 0) panel.Children.Add(new Border { Height = 1, Background = Theme.Brush("Rule2"), Margin = new Thickness(0, 12, 0, 0) });
            panel.Children.Add(block);
        }
        return panel;
    }

    private FrameworkElement DetailWindows(DashboardAccount account)
    {
        var all = Formatting.VisibleWindows(account).Where(window => account.Provider != "qwen" || !Formatting.IsQwenDuplicateMetadata(window)).ToArray();
        var meterWindows = Meters(account);
        if (account.Provider == "antigravity") meterWindows = meterWindows.OrderBy(AntigravityWindowOrder).ToArray();
        var amounts = all.Except(meterWindows).ToArray();
        var panel = new StackPanel();
        if (meterWindows.Length > 0)
        {
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            for (int i = 0; i < meterWindows.Length; i++)
            {
                if (i % 2 == 0) grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                var window = meterWindows[i];
                var used = window.Enabled == false ? null : window.DisplayPercent;
                var reset = window.ResetAt is null ? "No reset reported" : Formatting.ResetLong(window.ResetAt);
                if (window.Status == "cached") reset += " · cached " + Formatting.Relative(window.SampledAt);
                var meter = ShowMeter("detail:" + account.Id + "|" + window.Key, MeterKind.Detail,
                    account.Provider == "antigravity" && window.Status == "unavailable"
                    ? new MeterSpec(null, Formatting.WindowLabel(account, window), Label: Formatting.WindowLabel(account, window))
                    : Formatting.PendingReset(account, window) is DateTimeOffset pending
                    ? PendingSpec(account, window, pending, MeterKind.Detail, Formatting.WindowLabel(account, window))
                    : new MeterSpec(used, MeterTip(account, window), Label: Formatting.WindowLabel(account, window), Reset: reset, Amount: AmountText(account, window),
                    NaText: window.Enabled == false ? "Disabled" : "Unavailable"));
                meter.Margin = new Thickness(0, i >= 2 ? 12 : 0, 8, 0);
                Grid.SetRow(meter, i / 2); Grid.SetColumn(meter, i % 2 == 0 ? 0 : 2); grid.Children.Add(meter);
            }
            panel.Children.Add(grid);
        }
        else if (amounts.Length == 0)
            panel.Children.Add(Ui.Text(!string.IsNullOrEmpty(account.Badge) ? account.Badge!
                : account.Status == "needs_sign_in" ? "Sign-in required"
                : account.Provider == "antigravity" ? "Unavailable" : "Usage unavailable", 12, "WarnText"));
        if (amounts.Length > 0)
        {
            var list = new StackPanel { Margin = new Thickness(0, 12, 0, 0) };
            for (int i = 0; i < amounts.Length; i++)
            {
                var window = amounts[i];
                var row = new Grid { Margin = new Thickness(0, 0, 0, 0) };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                var icon = Icons.Icon(window.Kind == "balance" && window.Key.Contains("pack", StringComparison.OrdinalIgnoreCase) ? "pack" : "wallet", 14, Theme.Brush("Ink3"));
                row.Children.Add(icon);
                var label = Ui.Text(Formatting.WindowLabel(account, window), 12.5, "Ink2", trim: true); Grid.SetColumn(label, 2); row.Children.Add(label);
                var rollup = Formatting.IsResetPackRollup(account, window);
                var apiCredits = Formatting.IsApiCredits(window);
                var value = Ui.Text((apiCredits ? Formatting.ApiCreditsValue(window) : null) ?? AmountValue(account, window), 12.5, "Ink", FontWeights.SemiBold); value.Uid = "amount:" + account.Id + "|" + window.Key; Grid.SetColumn(value, 3); row.Children.Add(value);
                var subParts = new List<string>();
                if (!apiCredits) subParts.AddRange(MoneyDetail(account, window));
                var allowance = window.Key == "session_reset_allowance";
                var refill = Formatting.ClearsText(window);
                if (rollup) { var packs = PackExpiry(window); if (packs.Length > 0) subParts.Add(packs); }
                else if (apiCredits) { var credits = Formatting.ApiCreditsDetail(window); if (credits.Length > 0) subParts.Add(credits); }
                else if (window.ExpiresAt is not null || (window.Kind is "balance" && !allowance)) subParts.Add(Formatting.Expiration(window.ExpiresAt));
                if (window.ResetAt is not null && !allowance && !rollup && !apiCredits) subParts.Add(Formatting.ResetLong(window.ResetAt));
                if (refill.Length > 0) subParts.Add(refill);
                if (allowance && Formatting.NextAvailable(window.ResetAt) is { Length: > 0 } next) subParts.Add(next);
                if (window.Status == "cached") subParts.Add("Cached · " + Formatting.WindowSample(window.SampledAt));
                if (subParts.Count > 0) { var sub = Ui.Text(string.Join(" · ", subParts), 11.5, "Ink3", trim: true); sub.Uid = "amount-sub:" + account.Id + "|" + window.Key; Grid.SetRow(sub, 1); Grid.SetColumn(sub, 2); Grid.SetColumnSpan(sub, 2); row.Children.Add(sub); }
                var line = new Border { Child = row, Padding = new Thickness(0, 6, 0, 6), BorderBrush = Theme.Brush("Rule"), BorderThickness = new Thickness(0, i == 0 ? 0 : 1, 0, 0) };
                list.Children.Add(line);
            }
            panel.Children.Add(list);
        }
        return panel;
    }

    private static int AntigravityWindowOrder(QuotaWindow window)
    {
        var agyIndex = Array.FindIndex(AgyQuotaKeys, item => item.Key == window.Key);
        if (agyIndex >= 0) return agyIndex;
        var index = Array.FindIndex(AntigravityKeys, item => item.Key == window.Key);
        return AgyQuotaKeys.Length + (index >= 0 ? index : AntigravityKeys.Length);
    }

    internal sealed record MoneyWords(string Value, string[] Beside);

    private static MoneyWords? MoneyWordsOf(QuotaWindow window)
    {
        static double? Known(double? number) => number is double value && (value == 0 || Math.Abs(value) >= 1e-22 && Math.Abs(value) <= 1e15) ? value : null;
        static string[] Said(params string?[] parts) => parts.OfType<string>().ToArray();
        string Money(double amount) => Formatting.Amount(amount, window.Unit);
        double? used = Known(window.Used), left = Known(window.Remaining), limit = Known(window.Limit);
        var balance = window.Kind == "balance";
        var verb = window.Kind == "spend" ? "spent" : "used";
        var percent = window.Unlimited ? null : window.DisplayPercent is double share ? Formatting.Percent(share) + " used" : null;
        var percentBeside = limit is double above && above > 0 ? null : percent;
        var leftWords = left is double rest ? Money(rest) + " left" : null;
        if (left is double remaining && (balance || (used is null && percent is null)))
            return new(limit is double whole && whole > 0 ? Money(remaining) + " of " + Money(whole) + " left" : Money(remaining) + " left",
                Said(used is double gone && gone > 0 ? Money(gone) + " " + verb : null, percentBeside));
        if (used is double spent)
            return new(limit is double cap
                    ? window.Kind == "extra_usage" ? Money(spent) + " " + verb + " of " + Money(cap) : Money(spent) + " of " + Money(cap) + " " + verb
                    : Money(spent) + " " + verb,
                Said(leftWords, percentBeside));
        if (percent is not null) return new(limit is double most ? percent + " of " + Money(most) : percent, Said(leftWords));
        return limit is double only ? new("Limit " + Money(only), []) : null;
    }

    internal static MoneyWords? CountWordsOf(DashboardAccount account, QuotaWindow window)
    {
        var packs = Formatting.IsResetPackRollup(account, window) || (window.Label.Contains("pack", StringComparison.OrdinalIgnoreCase) && window.Limit is not null);
        if (!packs && window.Unit != "resets") return null;
        static double? Known(double? number) => number is double value && (value == 0 || Math.Abs(value) >= 1e-22 && Math.Abs(value) <= 1e15) ? value : null;
        double? used = Known(window.Used), left = Known(window.Remaining), limit = Known(window.Limit);
        if (packs)
        {
            var value = left is double rest
                ? limit is double total ? Formatting.Amount(rest, null) + " of " + Formatting.Amount(total, window.Unit) + " left" : Formatting.Amount(rest, window.Unit) + " left"
                : null;
            if (value is null) return null;
            var spent = used is double gone && gone > 0 ? new[] { Formatting.Amount(gone, null) + " used" } : Array.Empty<string>();
            return new(value, Formatting.IsResetPackRollup(account, window) ? spent : Array.Empty<string>());
        }
        var counted = left is double remaining ? Formatting.Amount(remaining, window.Unit) + " left"
            : used is double paid ? limit is double cap ? Formatting.Decimal2(paid) + " of " + Formatting.Amount(cap, window.Unit) + " used" : Formatting.Amount(paid, window.Unit) + " used"
            : limit is double only ? "Limit " + Formatting.Amount(only, window.Unit) : null;
        if (counted is null) return null;
        var beside = window.Key != "session_reset_allowance" && left is not null && used is double spentAmount && limit is double whole
            ? new[] { Formatting.Amount(spentAmount, null) + " of " + Formatting.Amount(whole, window.Unit) + " used" }
            : Array.Empty<string>();
        return new(counted, beside);
    }

    private static bool LeadsWithOff(QuotaWindow window) =>
        window.Enabled == false && Formatting.IsMoney(window) && window.Kind != "balance";

    internal static string AmountValue(DashboardAccount account, QuotaWindow window)
    {
        if (window.Unlimited && !Formatting.IsMoney(window)) return "Unlimited";
        if (LeadsWithOff(window)) return "Disabled";
        return (CountWordsOf(account, window) ?? MoneyWordsOf(window))?.Value ?? (window.Enabled == false && Formatting.IsMoney(window) ? "Disabled" : "Unavailable");
    }

    internal static IEnumerable<string> MoneyDetail(DashboardAccount account, QuotaWindow window)
    {
        if (Formatting.IsUnlimitedMoney(window)) yield return "Unlimited";
        var words = CountWordsOf(account, window) ?? (Formatting.IsMoney(window) ? MoneyWordsOf(window) : null);
        if (words is null) yield break;
        if (LeadsWithOff(window)) yield return words.Value;
        foreach (var number in words.Beside) yield return number;
        if (window.Enabled == false && !LeadsWithOff(window)) yield return "Disabled";
    }

    internal static string PackExpiry(QuotaWindow window) =>
        window.ExpiresAt is null ? "" : Formatting.Expiration(window.ExpiresAt, window.Remaining is double left && left > 1 ? "Next expires" : "Expires");

    internal static string RowAmount(DashboardAccount account, QuotaWindow window)
    {
        var state = window.Enabled == false ? "Disabled" : Formatting.IsUnlimitedMoney(window) ? "Unlimited" : null;
        var shown = new[] { (CountWordsOf(account, window) ?? MoneyWordsOf(window))?.Value, state }.OfType<string>().ToArray();
        return shown.Length > 0 ? string.Join(" · ", shown) : "Unavailable";
    }

    private static void AddDetailFooter(StackPanel panel, DashboardAccount account)
    {
        if (!string.IsNullOrWhiteSpace(account.Message) && account.Message.Length < 400 && (account.Provider != "codex" || !Formatting.IsChatPass(account.Message)))
        {
            var message = Ui.Text(account.Message, 12, "Ink3", wrap: true); message.Margin = new Thickness(0, 10, 0, 0); panel.Children.Add(message);
        }
        var parts = new List<string> { Formatting.Sampled(account.SampledAt ?? account.FetchedAt) };
        if (account.Status == "cached") parts.Add("cached");
        var platform = account.ProvenanceLabel; if (platform.Length > 0) parts.Add(platform);
        var meta = Ui.Text(string.Join(" · ", parts), 11.5, "Ink3"); meta.Margin = new Thickness(0, 8, 0, 0); panel.Children.Add(meta);
    }


    private void RenderFooter()
    {
        var unpaired = client is null || signInVisible;
        DashboardButton.Visibility = RefreshButton.Visibility = unpaired ? Visibility.Collapsed : Visibility.Visible;
        QuitButton.Visibility = unpaired ? Visibility.Visible : Visibility.Collapsed;
        DashboardButton.IsEnabled = client is not null;
        RefreshButton.IsEnabled = client is not null && !busy;
        if (unpaired)
        {
            FooterNotePanel.Content = Ui.Text(SignInFootNote, 12, "Ink3", trim: true);
            return;
        }
        if (dashboard is null)
        {
            FooterNotePanel.Content = Ui.Text("Loading accounts", 12, "Ink3");
            return;
        }
        FooterNotePanel.Content = null;
    }


    private async Task OpenClaude(DashboardAccount account, string platform)
    {
        var id = account.Capabilities.ClaudeProfileId;
        if (!Formatting.IsSafeClaudeProfile(id)) { FlashStatus("Choose a configured Claude account."); return; }
        if (OpenRunning(account.Id)) return;
        var target = client;
        if (target is null) { FlashStatus(ClaudeOpenFlow.Unreachable); return; }
        var generation = connectionGeneration;
        SetOpenProgress(account.Id, new ClaudeOpenProgress(platform, ClaudeOpenFlow.Starting, false, false));
        ClaudeOpenProgress? outcome;
        try
        {
            outcome = await ClaudeOpenFlow.Run(target, id!, platform, openCoordinator,
                progress => { if (generation == connectionGeneration) SetOpenProgress(account.Id, progress); return Task.CompletedTask; },
                openPolling, () => DateTimeOffset.UtcNow,
                async delay =>
                {
                    await Task.Delay(delay);
                    if (generation != connectionGeneration) throw new OperationCanceledException();
                });
        }
        catch (Exception error)
        {
            SetOpenProgress(account.Id, null);
            if (generation != connectionGeneration) return;
            if (HandledSignOut(error)) return;
            FlashStatus(Unreachable(error) ? ClaudeOpenFlow.Unreachable : DisplayError(error));
            return;
        }
        if (generation != connectionGeneration) { SetOpenProgress(account.Id, null); return; }
        if (outcome is null) { SetOpenProgress(account.Id, null); return; }
        if (!outcome.Opened) { SetOpenProgress(account.Id, null); FlashStatus(outcome.Text); return; }
        FlashStatus("Opening " + ShortName(account) + " in Claude on " + (platform == "mac" ? "Mac" : "Windows") + ".");
        ClearOpenProgressLater(account.Id);
    }

    private string? OpenText(string accountId) => openProgress.TryGetValue(accountId, out var progress) ? progress.Text : null;
    private bool OpenRunning(string accountId) => openProgress.TryGetValue(accountId, out var progress) && progress.Running;

    internal void SetOpenProgress(string accountId, ClaudeOpenProgress? progress)
    {
        if (progress is null) openProgress.Remove(accountId); else openProgress[accountId] = progress;
        PaintSample();
    }

    private void ClearOpenProgressLater(string accountId)
    {
        var clear = new DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
        clear.Tick += (_, _) =>
        {
            clear.Stop();
            if (openProgress.TryGetValue(accountId, out var progress) && progress.Finished) SetOpenProgress(accountId, null);
        };
        clear.Start();
    }

    private void FlashStatus(string text) { statusFlash = text; UpdateStatus(); ClearFlashLater(); }

    private static bool Unreachable(Exception error) => error is System.Net.Http.HttpRequestException or OperationCanceledException;

    private void ClearFlashLater()
    {
        var flash = statusFlash;
        var clear = new DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
        clear.Tick += (_, _) => { clear.Stop(); if (statusFlash == flash) { statusFlash = null; UpdateStatus(); } };
        clear.Start();
    }

    private void DisableMutations()
    {
        foreach (var element in Descendants(ContentPanel).Concat(Descendants(FooterNotePanel)))
        {
            if (element is Button button && button.Uid.StartsWith("mutation", StringComparison.Ordinal)) button.IsEnabled = false;
        }
    }

    private void EnableMutations()
    {
        if (busy || staleSample) return;
        foreach (var element in Descendants(ContentPanel).Concat(Descendants(FooterNotePanel)))
        {
            if (element is Button { Tag: Func<bool> gate, IsEnabled: false } button
                && button.Uid.StartsWith("mutation", StringComparison.Ordinal) && gate()) button.IsEnabled = true;
        }
    }

    private static IEnumerable<FrameworkElement> Descendants(DependencyObject parent)
    {
        foreach (var child in LogicalTreeHelper.GetChildren(parent).OfType<FrameworkElement>())
        {
            yield return child;
            foreach (var nested in Descendants(child)) yield return nested;
        }
    }

    private static string DisplayError(Exception error) => error is InvalidOperationException or ArgumentException ? error.Message : error is TaskCanceledException ? "The dashboard took too long to respond. Try Refresh." : "Could not reach the dashboard. Check Settings or try Refresh.";


    private void PaintFade()
    {
        var panel = Theme.Color("Panel", Theme.IsDark);
        Fade.Background = new LinearGradientBrush(Color.FromArgb(0, panel.R, panel.G, panel.B), panel, 90);
    }

    private void UpdateFade()
    {
        var more = ContentScroll.ScrollableHeight - ContentScroll.VerticalOffset > 1;
        Motion.To(Fade, OpacityProperty, more ? 1 : 0, 200);
    }


    private async void RefreshClicked(object sender, RoutedEventArgs e) => await Refresh(true);
    private void SettingsClicked(object sender, RoutedEventArgs e)
    {
        if (settingsVisible) CloseSettings(); else OpenSettings();
    }
    private void DashboardClicked(object sender, RoutedEventArgs e) => OpenDashboard();
    private void QuitClicked(object sender, RoutedEventArgs e) => QuitRequested?.Invoke();
    public void OpenDashboard() { if (client is not null) Launch(new ProcessStartInfo(client.BaseURL.ToString()) { UseShellExecute = true }); }

    internal static Func<ProcessStartInfo, Process?> Launch { get; set; } = static info => Process.Start(info);

    protected override void OnClosing(CancelEventArgs e)
    {
        if (!AllowClose) { e.Cancel = true; HidePopup(); }
        base.OnClosing(e);
    }
    protected override void OnClosed(EventArgs e) { StopOpening(); timer.Stop(); client?.Dispose(); Theme.Changed -= PaintFade; base.OnClosed(e); }
}
