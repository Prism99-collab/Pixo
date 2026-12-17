using System.Windows;
using DynamicNotch.Services;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace DynamicNotch;

public partial class NotchWindow
{
    Border? _transportPlate;
    readonly List<Border> _levelPlates = new();
    bool _homeStyled;

    // Decorative layers stay inside their original rows, so the device picker, song
    // identification, radio panels and call card keep their own hit testing and fades.
    void HomeDetails()
    {
        if (TransportDisc == null) return;
        if (_transportPlate == null)
        {
            var controls = (StackPanel)PlayBtn.Parent;
            var group = (StackPanel)controls.Parent;
            group.Children.Remove(controls);
            _transportPlate = new Border { Child = controls, CornerRadius = new CornerRadius(20) };
            group.Children.Insert(0, _transportPlate);
            foreach (var row in new[] { VolRow, BriRow, ExtBriRow })
            {
                var plate = new Border { IsHitTestVisible = false, CornerRadius = new CornerRadius(10), Margin = new Thickness(1,1,1,1) };
                Grid.SetColumnSpan(plate, 3);
                row.Children.Insert(0, plate);
                _levelPlates.Add(plate);
            }
        }
        if (_cyber)
        {
            CompactPlayback();
            CompactTask();
            if (_homeStyled) ResetHomeDetails();
            return;
        }
        _homeStyled = true;
        TitleText.FontSize = 15;
        ArtistText.FontSize = 11.5;
        ProgressRow.Margin = new Thickness(0,2,0,0);
        PlayIcon.Width = 12;
        PauseIcon.Width = 12;
        TransportDisc.Width = TransportDisc.Height = 34;
        PlayBtn.Margin = new Thickness(0);
        PrevBtn.Width = NextBtn.Width = 32;
        SongIdBtn.Margin = new Thickness(3,0,1,0);
        _transportPlate.Background = _opal != null ? Controls.PrismArt.Tile : Frozen(A(Colors.White,0x10));
        foreach (var plate in _levelPlates) plate.Background = _opal != null ? Frozen(A(C(16,15,31),150)) : Frozen(A(Colors.White,0x0C));
        VolSlider.Margin = BriSlider.Margin = ExtBriSlider.Margin = new Thickness(6,0,6,0);
        VolSlider.TrackHeight = 7;
        BriSlider.TrackHeight = ExtBriSlider.TrackHeight = 5;
        StylePlayback();
        if (_mode == Mode.Media) CompactPlayback();
        if (_mode == Mode.Activity) CompactTask();
    }

    void StylePlayback()
    {
        if (!_homeStyled || _cyber) return;
        var ink = PlayBtn.IsEnabled ? Frozen(Color.FromRgb(15,16,20)) : Brushes.White;
        TransportDisc.Fill = _opal != null && PlayBtn.IsEnabled && CustomAccent == null ? Controls.PrismArt.Pearl : PlayBtn.IsEnabled ? Frozen(Lighten(_accent, .78)) : Frozen(A(Colors.White,0x24));
        PlayIcon.Fill = PlayIcon.Stroke = PauseIcon.Fill = PauseIcon.Stroke = ink;
        PlayBtn.ToolTip = Loc.T(_media.IsPlaying ? "Pause" : "Play");
        PrevBtn.ToolTip = Loc.T("Previous track");
        NextBtn.ToolTip = Loc.T("Next track");
        TitleText.Opacity = PlayBtn.IsEnabled ? 1 : .83;
        if (!PlayBtn.IsEnabled)
        {
            ArtistText.TextWrapping = TextWrapping.Wrap;
            ArtistText.MaxHeight = 32;
        }
        else
        {
            ArtistText.TextWrapping = TextWrapping.NoWrap;
            ArtistText.MaxHeight = double.PositiveInfinity;
        }
    }

    // Restore the XAML values before another theme captures its base colors.
    void ResetHomeDetails()
    {
        if (!_homeStyled) return;
        _homeStyled = false;
        TitleText.FontSize = 16;
        ArtistText.FontSize = 12;
        TitleText.Opacity = 1;
        ArtistText.TextWrapping = TextWrapping.NoWrap;
        ArtistText.MaxHeight = double.PositiveInfinity;
        ProgressRow.Margin = new Thickness(0,4,0,0);
        PlayIcon.Width = 15;
        PauseIcon.Width = 14;
        TransportDisc.Width = TransportDisc.Height = double.NaN;
        TransportDisc.Fill = Frozen(A(Colors.White, 0x24));
        PlayIcon.Fill = PlayIcon.Stroke = PauseIcon.Fill = PauseIcon.Stroke = Brushes.White;
        PlayBtn.Margin = new Thickness(2,0,2,0);
        PrevBtn.Width = NextBtn.Width = 34;
        SongIdBtn.Margin = new Thickness(0,0,4,0);
        PlayBtn.ToolTip = NextBtn.ToolTip = PrevBtn.ToolTip = null;
        _transportPlate!.Background = null;
        foreach (var plate in _levelPlates) plate.Background = null;
        VolSlider.Margin = BriSlider.Margin = ExtBriSlider.Margin = new Thickness(8,0,8,0);
        VolSlider.TrackHeight = BriSlider.TrackHeight = ExtBriSlider.TrackHeight = 6;
    }

    // One compositor transform per active strip. It rides the width of the existing
    // compact panel, without changing the pill size or introducing a polling loop.
    sealed class CompactLine
    {
        readonly Border _line;
        readonly Border _ink;
        readonly ScaleTransform _length = new(0,1);
        Color? _color;
        public CompactLine(Grid panel)
        {
            _ink = new Border { CornerRadius = new CornerRadius(1), RenderTransform = _length };
            _line = new Border { IsHitTestVisible = false, Child = _ink, Height = 1.5, VerticalAlignment = VerticalAlignment.Bottom,
                CornerRadius = new CornerRadius(1), Margin = new Thickness(40,0,40,2), Visibility = Visibility.Collapsed,
                Background = Frozen(A(Colors.White,0x26)) };
            panel.Children.Add(_line);
        }

        public void Set(double? fraction, Color color, bool animate, bool spectrum = false)
        {
            if (fraction == null || !double.IsFinite(fraction.Value))
            {
                if (_line.Visibility != Visibility.Collapsed)
                {
                    _line.Visibility = Visibility.Collapsed;
                    _length.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                }
                return;
            }
            if (spectrum) { _ink.Background = Controls.PrismArt.Spectrum; _color = null; }
            else if (_color != color) { _ink.Background = Frozen(color); _color = color; }
            var value = Math.Clamp(fraction.Value,0,1);
            bool smooth = animate && _line.Visibility == Visibility.Visible && Math.Abs(_length.ScaleX-value)<0.10;
            _line.Visibility = Visibility.Visible;
            if (smooth)
                _length.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(value, TimeSpan.FromMilliseconds(850)));
            else
            {
                _length.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                _length.ScaleX = value;
            }
        }
    }

    CompactLine? _mediaLine, _activityLine;
    LiveActivity _lastCompactActivity;
    bool EaseCompact => !ReduceMotion && !Unseen;

    void CompactPlayback()
    {
        if (_cyber || _mode != Mode.Media) { _mediaLine?.Set(null,default,false); return; }
        _mediaLine ??= new CompactLine(CompactMedia);
        double duration = _media.Duration.TotalSeconds;
        _mediaLine.Set(_media.HasSession && duration > 0 ? _media.Position.TotalSeconds/duration : null,
            Lighten(_accent,.25), EaseCompact && _media.IsPlaying, _opal != null && CustomAccent == null);
    }

    void CompactTask()
    {
        if (_cyber || _mode != Mode.Activity)
        {
            _lastCompactActivity = LiveActivity.None;
            _activityLine?.Set(null,default,false);
            return;
        }
        var activity = CurrentActivity;
        bool changed = activity != _lastCompactActivity;
        _lastCompactActivity = activity;
        _activityLine ??= new CompactLine(CompactActivity);
        double? share = activity switch
        {
            LiveActivity.Timer when !_stopwatch && _timerTotal.TotalSeconds > 0 => TimerShown.TotalSeconds/_timerTotal.TotalSeconds,
            LiveActivity.Download => DownloadShareNow,
            _ => null
        };
        _activityLine.Set(share, ActText.Foreground is SolidColorBrush color ? color.Color : _accent, !changed && EaseCompact, _opal != null && CustomAccent == null);
        if (changed && EaseCompact) EnterCompact(CompactActivity);
    }

    static void EnterCompact(Grid panel)
    {
        // Ease the left and right anchors in from the center. Keep the panel's own spring intact.
        foreach (FrameworkElement child in panel.Children)
        {
            if (child.HorizontalAlignment is not (HorizontalAlignment.Left or HorizontalAlignment.Right)) continue;
            if (child.RenderTransform != Transform.Identity && child.RenderTransform is not TranslateTransform) continue;
            var slide = new TranslateTransform();
            child.RenderTransform = slide;
            slide.BeginAnimation(TranslateTransform.XProperty,
                new DoubleAnimation(child.HorizontalAlignment == HorizontalAlignment.Left ? 7 : -7, 0, TimeSpan.FromMilliseconds(280))
                { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut }, FillBehavior = FillBehavior.Stop });
        }
    }
}
