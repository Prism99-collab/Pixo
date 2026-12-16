using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using DynamicNotch.Controls;

namespace DynamicNotch;

/// <summary>
/// The Tools page's timer card, its look in motion: Focus / Break / Stopwatch and the minutes are each one track whose highlight
/// slides to the choice (a calm spring, only when the choice changes, never on the clock's tick); the highlight of the
/// minutes fades away once the timer has started (no length is "picked" any more) and comes back on reset; the soft
/// glow behind the ring takes the timer's colour and brightens while it runs.
/// </summary>
public partial class NotchWindow
{
    double _modeThumbW = 40;
    static readonly Brush TabSoft = Frozen(Color.FromArgb(0xCC, 0xFF, 0xFF, 0xFF));
    double _modeThumbTo = double.NaN, _chipThumbTo = double.NaN, _chipThumbShown = -1, _glowTo = -1;
    Color? _glowColor;
    bool _toolsLookWired;
    TextBlock? _lapsText;

    void WireToolsLook()
    {
        if (_toolsLookWired) return;
        _toolsLookWired = true;
        // the minutes' track: its highlight is a quarter of it, wherever it ends up being laid out
        TimerChips.SizeChanged += (_, _) => { _chipThumbTo = double.NaN; PaintTimerTracks(animate: false); };
        // the stopwatch's laps take the minutes' place
        _lapsText = new TextBlock { FontSize = 10.5, Foreground = (Brush)FindResource("Dim"), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(4, 0, 4, 0) };
        System.Windows.Documents.Typography.SetNumeralAlignment(_lapsText, FontNumeralAlignment.Tabular);
        if (TimerChips.Parent is Grid track) track.Children.Add(_lapsText);
    }

    void PaintTimerTracks(bool animate = true)
    {
        WireToolsLook();
        var accent = DialColor;
        bool started = !_stopwatch && (_timerRunning ? _timerEnd - DateTime.UtcNow : _timerLeft) < _timerTotal;

        // focus or break
        // A restrained tint follows the active mode, leaving the strongest colour on the dial.
        bool onFocus = !_stopwatch && !_timerBreak, onBreak = !_stopwatch && _timerBreak;
        if (!_cyber) accent = A(accent, 0x3A);
        var picked0 = _cyber ? Brushes.Black : Brushes.White;
        FocusTab.FontWeight = onFocus ? FontWeights.SemiBold : FontWeights.Normal;
        BreakTab.FontWeight = onBreak ? FontWeights.SemiBold : FontWeights.Normal;
        FocusTab.Foreground = onFocus ? picked0 : TabSoft;
        BreakTab.Foreground = onBreak ? picked0 : TabSoft;
        StopTab.Foreground = _stopwatch ? picked0 : TabSoft;
        StopTab.FontWeight = _stopwatch ? FontWeights.SemiBold : FontWeights.Normal;
        // the highlight takes the width of the tab it's under (the stopwatch's is a narrow icon)
        double tabW = _stopwatch ? StopTab.Width : onBreak ? BreakTab.Width : FocusTab.Width;
        if (Math.Abs(_modeThumbW - tabW) > 0.5)
        {
            _modeThumbW = tabW;
            ModeThumbScale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(tabW / ModeThumb.Width, TimeSpan.FromMilliseconds(animate && !Eco ? 260 : 1)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }
        if (ModeThumb.Background is not SolidColorBrush { IsFrozen: false })
            ModeThumb.Background = new SolidColorBrush(accent); // its own brush, so the colour can fade below

        Slide(ModeThumbShift, _stopwatch ? FocusTab.Width + BreakTab.Width : onBreak ? FocusTab.Width : 0, ref _modeThumbTo, animate);

        // the stopwatch: its laps where the minutes were (the last two, newest first)
        var chipsShown = _stopwatch ? Visibility.Hidden : Visibility.Visible;
        if (TimerChips.Visibility != chipsShown) { TimerChips.Visibility = chipsShown; ChipThumb.Visibility = chipsShown; }
        if (_lapsText != null)
        {
            _lapsText.Visibility = _stopwatch ? Visibility.Visible : Visibility.Collapsed;
            if (_stopwatch)
            {
                _lapsText.Text = _laps.Count == 0
                    ? (_timerRunning ? "Flag: a lap" : "No laps")
                    : $"Lap {_laps.Count}  {FormatLap(_laps[^1])}";
                _lapsText.ToolTip = _lapsText.Text;
                _lapsText.FontSize = _lapsText.Text.Length > 13 ? 9.5 : 10.5;
            }
        }

        // the minutes
        var chips = TimerChips.Children;
        int picked = -1;
        for (int i = 0; i < chips.Count; i++)
        {
            if (chips[i] is not Button chip) continue;
            bool on = !started && !_stopwatch && chip.Tag is int minutes && Math.Abs(minutes - _timerTotal.TotalMinutes) < 0.01;
            if (on) picked = i;
            chip.FontWeight = on ? FontWeights.SemiBold : FontWeights.Normal;
            chip.Foreground = on ? picked0 : TabSoft;
        }
        double w = TimerChips.ActualWidth / Math.Max(1, chips.Count);
        if (w > 0) ChipThumb.Width = Math.Max(0, w);
        if (ChipThumb.Background is not SolidColorBrush cb || cb.Color != accent) ChipThumb.Background = Frozen(accent);
        if (ModeThumb.Background is SolidColorBrush mt && !mt.IsFrozen && mt.Color != accent)
            mt.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(accent, TimeSpan.FromMilliseconds(animate && !Eco ? 260 : 1)));
        if (picked >= 0 && w > 0) Slide(ChipThumbShift, picked * w, ref _chipThumbTo, animate && _chipThumbShown > 0.5);
        double show = picked >= 0 ? 1 : 0;
        if (show != _chipThumbShown)
        {
            _chipThumbShown = show;
            ChipThumb.BeginAnimation(OpacityProperty, new DoubleAnimation(show, TimeSpan.FromMilliseconds(animate && !Eco ? 220 : 1)));
        }

        // the glow behind the ring: the timer's colour, brighter while it runs
        accent = DialColor;
        if (_glowColor != accent)
        {
            _glowColor = accent;
            var fill = new RadialGradientBrush();
            fill.GradientStops.Add(new GradientStop(Color.FromArgb(0x55, accent.R, accent.G, accent.B), 0));
            fill.GradientStops.Add(new GradientStop(Color.FromArgb(0x00, accent.R, accent.G, accent.B), 1));
            fill.Freeze();
            TimerGlow.Fill = fill;
        }
        double glow = _cyber ? (_timerRunning ? 0.8 : 0.3) : 0;
        if (glow != _glowTo)
        {
            _glowTo = glow;
            TimerGlow.BeginAnimation(OpacityProperty, new DoubleAnimation(glow, TimeSpan.FromMilliseconds(animate && !Eco ? 600 : 1)) { EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } });
        }
    }

    /// <summary>A highlight glides to its place (a calm spring), only when its place changes.</summary>
    void Slide(TranslateTransform t, double x, ref double lastTo, bool animate)
    {
        if (Math.Abs(lastTo - x) < 0.5) return;
        lastTo = x;
        if (!animate || Eco) { t.BeginAnimation(TranslateTransform.XProperty, null); t.X = x; return; }
        t.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(x, TimeSpan.FromMilliseconds(360)) { EasingFunction = new SpringEase { Damping = 0.82 } });
    }
}
