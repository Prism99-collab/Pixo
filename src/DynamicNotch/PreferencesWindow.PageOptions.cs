using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>Preferences → Pages, after the order: each page's own options under its name (the timer, the copy history, units, Flow, Music).</summary>
public partial class PreferencesWindow
{
    void PageOptions()
    {
        // choices save at once and the notch reads them when it needs them (no restart)
        static (string, string)[] Of(string unit, params int[] values) => values.Select(n => (n.ToString(), $"{n} {unit}")).ToArray();

        Label(Loc.T("Tools"));
        Choice(Loc.T("Focus"), Of("min", 15, 20, 25, 30, 45, 50, 60), () => _s.TimerFocusMin.ToString(), v => _s.TimerFocusMin = int.Parse(v));
        Choice(Loc.T("Break"), Of("min", 3, 5, 10, 15), () => _s.TimerBreakMin.ToString(), v => _s.TimerBreakMin = int.Parse(v));
        Choice(Loc.T("Long break"), Of("min", 10, 15, 20, 30), () => _s.TimerLongBreakMin.ToString(), v => _s.TimerLongBreakMin = int.Parse(v));
        Choice(Loc.T("Rounds before a long break"), new[] { 2, 3, 4, 5, 6 }.Select(n => (n.ToString(), n.ToString())).ToArray(),
            () => _s.TimerRounds.ToString(), v => _s.TimerRounds = int.Parse(v));
        Choice(Loc.T("Start the next one"), new[] { ("off", Loc.T("Off")), ("breaks", Loc.T("Breaks")), ("both", Loc.T("Breaks and focus")) },
            () => _s.TimerAutoNext, v => _s.TimerAutoNext = v, desc: Loc.T("Off: the next one waits for a click"));

        Label(Loc.T("Clipboard & Files"));
        Card(Rows().Where(r => r.Sec == Sec.Pages && r.Group == "clip"));
        Choice(Loc.T("Texts kept"), new[] { 20, 40, 100, 200 }.Select(n => (n.ToString(), n.ToString())).ToArray(),
            () => _s.ClipKeepTexts.ToString(), v => _s.ClipKeepTexts = int.Parse(v), desc: Loc.T("Pinned ones always stay. Pictures: the last 12"));

        Label(Loc.T("Hardware"));
        Choice(Loc.T("Temperatures in"), new[] { ("c", "°C"), ("f", "°F") }, () => _s.TempUnit, v => _s.TempUnit = v);

        Label(Loc.T("Flow"));
        Choice(Loc.T("Keep notifications for"), new[] { ("7", Loc.T("1 week")), ("14", Loc.T("2 weeks")), ("30", Loc.T("1 month")), ("90", Loc.T("3 months")) },
            () => _s.NotifKeepDays.ToString(), v => _s.NotifKeepDays = int.Parse(v), desc: Loc.T("Older ones are deleted from this PC"));
        Choice(Loc.T("Later hides it for"), new[] { ("1", Loc.T("1 hour")), ("3", Loc.T("3 hours")), ("8", Loc.T("8 hours")) },
            () => _s.SnoozeHours.ToString(), v => _s.SnoozeHours = int.Parse(v));

        Label(Loc.T("Weather"));
        Choice(Loc.T("Wind in"), new[] { ("auto", Loc.T("Auto")), ("kmh", "km/h"), ("mph", "mph"), ("ms", "m/s"), ("kn", Loc.T("knots")) },
            () => _s.WindUnit, v => _s.WindUnit = v, desc: Loc.T("Auto: km/h, or mph with °F"));

        Label(Loc.T("Music"));
        Choice(Loc.T("Wheel step"), Of("s", 5, 10, 15), () => _s.MusicSeekStep.ToString(), v => _s.MusicSeekStep = int.Parse(v),
            desc: Loc.T("How far one turn of the wheel on the song's bar moves"));
    }
}
