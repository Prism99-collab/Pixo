using System.Windows.Threading;
using Microsoft.Win32;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch.Services;

public enum PowerMode { Efficiency, Balanced, Performance }

/// <summary>Battery state, plug/unplug events and the Windows 11 power mode.</summary>
public sealed class PowerService
{
    static readonly Guid EfficiencyGuid = new("961cc777-2547-4f9d-8174-7d86181b8a7a");
    static readonly Guid PerformanceGuid = new("ded574b5-45a0-4f42-8737-46345c09c238");

    readonly Dispatcher _ui;
    DispatcherTimer? _timer;

    // Unknown is distinct from both a desktop and a battery reporting zero.
    internal readonly record struct Reading(int? Level, bool? Ac, bool Charging, bool Saver, bool Absent, bool FlagsKnown)
    {
        internal static Reading From(SYSTEM_POWER_STATUS s)
        {
            bool flagsKnown = s.BatteryFlag != 255;
            bool absent = flagsKnown && (s.BatteryFlag & 128) != 0;
            int? level = !absent && s.BatteryLifePercent <= 100 ? s.BatteryLifePercent : null;
            bool? ac = s.ACLineStatus switch { 0 => false, 1 => true, _ => null };
            bool charging = flagsKnown && !absent && ac != false && (s.BatteryFlag & 8) != 0;
            return new(level, ac, charging, s.SystemStatusFlag == 1, absent, flagsKnown);
        }

        public string Status => Absent ? "No battery" : Level == null ? "Battery level unavailable"
            : Charging ? "Charging" : Ac == true ? Level == 100 ? "Fully charged" : FlagsKnown ? "Plugged in, not charging" : "Plugged in"
            : Ac == false ? "On battery" : "Power source unknown";
    }

    Reading _current;
    public bool HasBattery => _current.Level.HasValue;
    public bool Absent => _current.Absent;
    public int Percent => _current.Level ?? 0;
    public bool PluggedIn => _current.Ac == true;
    public bool OnBattery => _current.Ac == false;
    public bool Charging => _current.Charging;
    public bool Saver => _current.Saver;
    public string Status => _current.Status;

    public event Action? Changed;
    public event Action<bool>? PluggedChanged;

    public PowerService(Dispatcher ui) => _ui = ui;

    public void Init()
    {
        Refresh();
        SystemEvents.PowerModeChanged += (_, e) =>
        {
            if (e.Mode is PowerModes.StatusChange or PowerModes.Resume)
                _ui.InvokeAsync(() => Refresh(notify: true));
        };
        _timer = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(20) };
        _timer.Tick += (_, _) => Refresh(notify: true);
        _timer.Start();
    }

    public void Refresh(bool notify = false)
    {
        var before = _current;
        _current = GetSystemPowerStatus(out var s) ? Reading.From(s) : default;
        if (!notify || before == _current) return;
        Changed?.Invoke();
        if (HasBattery && before.Level != null && before.Ac != null && _current.Ac != null && before.Ac != _current.Ac)
            PluggedChanged?.Invoke(PluggedIn);
    }

    public PowerMode Mode
    {
        get
        {
            try
            {
                if (PowerGetEffectiveOverlayScheme(out var g) == 0)
                {
                    if (g == EfficiencyGuid) return PowerMode.Efficiency;
                    if (g == PerformanceGuid) return PowerMode.Performance;
                }
            }
            catch { }
            return PowerMode.Balanced;
        }
    }

    public PowerMode CycleMode()
    {
        var next = (PowerMode)(((int)Mode + 1) % 3);
        return SetMode(next);
    }

    public PowerMode SetMode(PowerMode mode)
    {
        var g = mode switch { PowerMode.Efficiency => EfficiencyGuid, PowerMode.Performance => PerformanceGuid, _ => Guid.Empty };
        try { PowerSetActiveOverlayScheme(g); } catch { }
        return Mode;
    }
}
