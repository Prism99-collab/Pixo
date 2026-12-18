using System.Windows;
using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// Resting the pointer on the battery (or its percentage) in the open notch says how long it has left, or how long
/// until it's full. The reading runs quietly every 20 s in the background (one small call to Windows) so the figure
/// is already settled when you look; plugging in or out starts it over.
/// </summary>
public partial class NotchWindow
{
    readonly Services.BatteryClock _batClock = new();
    readonly DispatcherTimer _batClockTimer = new(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(20) };

    void WireBatteryTip()
    {
        // (wired before the battery is first read: a desktop simply never gets the hint, and the clock skips its work)
        _batClockTimer.Tick += (_, _) => { if (_power.HasBattery) _ = Task.Run(_batClock.Sample); };
        _batClockTimer.Start();
        _ = Task.Run(_batClock.Sample);
        _power.PluggedChanged += plugged => _ = Task.Run(_batClock.Sample);
        foreach (var el in new FrameworkElement[] { Battery, BatteryText, BatteryTile })
        {
            el.MouseEnter += (_, _) =>
            {
                if (!_power.HasBattery) { el.ToolTip = null; return; }
                el.ToolTip = BatteryTipText(); // the words are ready before the hint shows; a fresh reading follows
                _ = Task.Run(_batClock.Sample).ContinueWith(_ => Dispatcher.BeginInvoke(() => { if (el.IsMouseOver) el.ToolTip = BatteryTipText(); }));
            };
        }
    }

    string BatteryTipText()
    {
        var c = _batClock;
        string status = Loc.T(_power.Status);
        if (!c.Present || !_power.HasBattery) return status;
        // Ignore an older estimate while the charge direction is changing.
        bool charging = _power.Charging && c.Charging;
        bool draining = _power.OnBattery && c.Discharging;
        if (!charging && !draining) return status;
        var time = charging ? c.ToFull : c.Left;
        if (time is { TotalMinutes: >= 1, TotalHours: < 100 } t)
            status += $" · {Loc.T("About")} {Duration(t)} {Loc.T(charging ? "to full" : "left")}";
        if (c.Watts is > 0.1 and < 1000) status += $" · {c.Watts:0.#} W";
        return status;
    }

    static string Duration(TimeSpan t) =>
        t.TotalHours >= 1 ? $"{(int)t.TotalHours} h {t.Minutes} min" : $"{Math.Max(1, (int)Math.Round(t.TotalMinutes))} min";
}
