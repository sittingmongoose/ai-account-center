using System;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace CCSBar;

public static class Motion
{
    private static bool? fixtureOverride;
    private static bool systemEnabled = SystemParameters.ClientAreaAnimation;
    public static bool Enabled { get => fixtureOverride ?? systemEnabled; set => fixtureOverride = value; }

    static Motion()
    {
        SystemParameters.StaticPropertyChanged += (_, change) =>
        {
            if (change.PropertyName == nameof(SystemParameters.ClientAreaAnimation))
                UpdateSystemPreference(SystemParameters.ClientAreaAnimation);
        };
    }

    internal static void UpdateSystemPreference(bool enabled) => systemEnabled = enabled;
    internal static void UseSystemPreference() => fixtureOverride = null;

    public static readonly IEasingFunction Out = Freeze(new CubicEase { EasingMode = EasingMode.EaseOut });
    public static readonly IEasingFunction In = Freeze(new CubicEase { EasingMode = EasingMode.EaseIn });
    public static readonly IEasingFunction InOut = Freeze(new CubicEase { EasingMode = EasingMode.EaseInOut });
    public static readonly IEasingFunction Linear = Freeze(new PowerEase { Power = 1, EasingMode = EasingMode.EaseIn });
    public static readonly IEasingFunction Spring = Freeze(new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.45 });

    public const int Fast = 140, Med = 260, Slow = 520, Draw = 900;

    private static IEasingFunction Freeze(EasingFunctionBase easing) { easing.Freeze(); return easing; }

    public static Duration Duration(double milliseconds) => new(TimeSpan.FromMilliseconds(Enabled ? milliseconds : 0));
    public static TimeSpan Delay(double milliseconds) => TimeSpan.FromMilliseconds(Enabled ? milliseconds : 0);

    public static void To(IAnimatable target, DependencyProperty property, double to, double milliseconds, IEasingFunction? easing = null, double delay = 0, double? from = null, EventHandler? completed = null)
    {
        if (!Enabled)
        {
            target.BeginAnimation(property, null);
            if (target is DependencyObject dependency) dependency.SetValue(property, to);
            completed?.Invoke(target, EventArgs.Empty);
            return;
        }
        var origin = from.HasValue && !double.IsNaN(from.Value) ? from : null;
        if (origin is null && target is DependencyObject current && current.GetValue(property) is double nan && double.IsNaN(nan))
        {
            target.BeginAnimation(property, null);
            current.SetValue(property, to);
            completed?.Invoke(target, EventArgs.Empty);
            return;
        }
        var animation = new DoubleAnimation(to, Duration(milliseconds)) { EasingFunction = easing ?? Out, BeginTime = Delay(delay) };
        if (origin.HasValue) animation.From = origin.Value;
        if (completed is not null) animation.Completed += completed;
        target.BeginAnimation(property, animation);
    }

    public static void Color(SolidColorBrush brush, Color to, double milliseconds = Fast)
    {
        if (brush.IsFrozen) return;
        if (!Enabled) { brush.BeginAnimation(SolidColorBrush.ColorProperty, null); brush.Color = to; return; }
        brush.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, Duration(milliseconds)) { EasingFunction = InOut });
    }

    public static bool NeverOvershoots(IEasingFunction easing)
    {
        double previous = 0;
        for (int i = 0; i <= 200; i++)
        {
            var value = easing.Ease(i / 200.0);
            if (value < -1e-9 || value > 1 + 1e-9 || value + 1e-9 < previous) return false;
            previous = value;
        }
        return true;
    }
}
