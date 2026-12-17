using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using DynamicNotch.Controls;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Music page (second, after Home): the song with its lyrics in time.
///  • Three views (the view button, or ⋯): Lyrics (the cover and the song on the left, the words on the right), Stage
///    (the words alone, big and centred, to sing along) and Cover (the art large, the song's names, the line now).
///  • The lyrics glide to the line being sung (only moved and scaled: nothing is laid out again while they move); a
///    click on a line jumps the song there; the wheel looks back and forth, and the words come back to now by
///    themselves (or with "Now"). Untimed lyrics scroll freely; an instrumental says so.
///  • Under them: the progress (click or drag to seek, the wheel steps 5 s, a click on the time shows what's left)
///    and the controls (shuffle and repeat when the app has them). The player's name: a click moves to the next player.
///  • ⋯ holds the rest: the view, the text size, the sync nudge for this song (earlier, later), the cover as the page's
///    background, copying the line or all the words, looking them up on the web, and lyrics online on or off.
///  • The cover: a double click plays or pauses, a right click copies the song's name.
/// Lyrics come from LRCLIB (Services/LyricsService), kept on this PC once found. A tenth-of-a-second tick runs only
/// while the page is in view.
/// </summary>
public partial class NotchWindow
{
    const int MusicPage = 13;

    Grid? _muPage;
    string? _muBuiltFor;
    Grid _muContent = null!, _muLeft = null!, _muLyricsHost = null!, _muCoverInfo = null!;
    Border _muCoverHost = null!, _muSheet = null!, _muNow = null!, _muPlay = null!;
    Image _muCover = null!, _muBgImg = null!;
    Grid _muBg = null!;
    TextBlock _muTitle = null!, _muArtist = null!, _muSource = null!, _muAt = null!, _muLeftTime = null!, _muNote = null!;
    TextBlock _muBigTitle = null!, _muBigArtist = null!, _muBigAlbum = null!, _muBigLine = null!, _muPlayGlyph = null!;
    TextBlock _muShuffleG = null!, _muRepeatG = null!, _muRepeatOne = null!, _muViewG = null!, _muStageTitle = null!;
    Border _muShuffle = null!, _muRepeat = null!, _muPrev = null!, _muNext = null!;
    StackPanel _muLines = null!, _muVolRow = null!;
    PillSlider _muVol = null!;
    TextBlock _muVolG = null!, _muMicG = null!;
    double _muVolBefore = 0.6;
    int _muVolVersion;
    DispatcherTimer? _muSleep;
    DateTime _muSleepAt;
    string _muSleepMode = "off"; // off, 15, 30, 60 (minutes) or song (the end of this one)
    string _muSleepSong = "";
    readonly TranslateTransform _muShift = new();
    PillSlider _muProgress = null!;
    readonly List<TextBlock> _muLineEls = new();
    DispatcherTimer? _muTick;
    LyricsService.Lyrics? _muLyrics;
    string _muKey = "", _muArtKey = "";
    CancellationTokenSource? _muAsk;
    int _muLine = -2, _muOffset, _muLastSec = -1;
    bool _muBrowsing, _muWired;
    DateTime _muBrowseAt;

    Color MuInk => Skin.Lit;
    Color MuSoft => Skin.Label;
    Color MuLine => Skin.Line;
    Color MuAccent => MinimalMapIf(_media.Art != null && _media.Accent != Colors.White ? _media.Accent : Skin.Accent);
    string MuView => !_settings.LyricsOnline ? "cover" : _settings.MusicView is "stage" or "cover" ? _settings.MusicView : "lyrics";
    (double Dim, double Now) MuSizes => (_settings.MusicSize, MuView == "stage") switch
    {
        ("s", false) => (12, 14), ("l", false) => (14.5, 18), (_, false) => (13, 16),
        ("s", true) => (14, 17), ("l", true) => (17, 22), _ => (15.5, 19.5),
    };

    Grid BuildMusicPage()
    {
        _muPage = new Grid { Width = PageWidth, Height = 216, ClipToBounds = true };
        _muPage.PreviewMouseLeftButtonDown += (_, e) =>
        {
            if (_muSheet?.Visibility != Visibility.Visible || e.OriginalSource is not DependencyObject d) return;
            if (!IsInside(d, _muSheet) && !IsInside(d, _muMore)) MuSheet(false);
        };
        return _muPage; // (drawn the first time it's shown)
    }

    void OnMusicShown()
    {
        if (_muPage == null) return;
        if (!_muWired)
        {
            _muWired = true;
            _media.Changed += () => { if (MusicVisible) MusicSync(); else MuPrefetch(); };
            _media.PlayersChanged += () => { if (MusicVisible) MuSourceText(); };
        }
        if (_muBuiltFor != Skin.Key + "|" + _accent) BuildMusic();
        MusicSync();
        _muTick ??= MakeMusicTick();
        _muTick.Interval = TimeSpan.FromMilliseconds(ReduceMotion ? 220 : 100);
        _muTick.Start();
        MusicTick();
    }

    void MusicHidden()
    {
        _muTick?.Stop();
        if (_muProgress != null) _muProgress.Live = false;
        if (_muSheet != null && _muSheet.Visibility == Visibility.Visible) MuSheet(false);
    }

    bool MusicVisible => _muPage != null && _mode == Mode.Expanded && _page == MusicPage;

    DispatcherTimer MakeMusicTick()
    {
        var t = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(100) };
        t.Tick += (_, _) => { if (!MusicVisible) { t.Stop(); return; } MusicTick(); };
        return t;
    }

    // ───────────── building ─────────────

    void BuildMusic()
    {
        var page = _muPage!;
        _muBuiltFor = Skin.Key + "|" + _accent;
        page.Children.Clear();
        _muLineEls.Clear();
        _muLine = -2;
        _muLastSec = -1;
        _muArtKey = "\0"; // (so the first sync draws the cover, or its music note when nothing plays)

        // the cover as the page's background (an option): the art, a few pixels wide, stretched soft, darkened
        _muBgImg = new Image { Stretch = Stretch.UniformToFill, Opacity = Math.Clamp(_settings.MusicBgClear, 10, 100) / 100.0 };
        RenderOptions.SetBitmapScalingMode(_muBgImg, BitmapScalingMode.HighQuality);
        _muBg = new Grid
        {
            IsHitTestVisible = false, Visibility = Visibility.Collapsed,
            OpacityMask = new LinearGradientBrush
            {
                StartPoint = new Point(0, 0), EndPoint = new Point(0, 1),
                // (eased, not straight: a straight ramp leaves a faint line where it starts, under the status line)
                GradientStops =
                {
                    new GradientStop(Colors.Transparent, 0), new GradientStop(Color.FromArgb(0x14, 0, 0, 0), 0.08), new GradientStop(Color.FromArgb(0x50, 0, 0, 0), 0.17),
                    new GradientStop(Color.FromArgb(0xB0, 0, 0, 0), 0.27), new GradientStop(Colors.Black, 0.36), new GradientStop(Colors.Black, 0.78), new GradientStop(Colors.Transparent, 1),
                },
            },
        };
        _muBg.Children.Add(_muBgImg);
        _muBg.Children.Add(new Border { Background = new LinearGradientBrush(Color.FromArgb(0x70, 0, 0, 0), Color.FromArgb(0xD8, 0, 0, 0), 90) });
        page.Children.Add(_muBg);

        var root = new Grid { Margin = _cyber ? new Thickness(21, 3, 21, 6) : PageInset(4, 6) };
        root.RowDefinitions.Add(new RowDefinition());
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        page.Children.Add(root);

        // ── the content: the song on the left, the words on the right (each view shows its part)
        _muContent = new Grid();
        _muContent.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        _muContent.ColumnDefinitions.Add(new ColumnDefinition());
        root.Children.Add(_muContent);

        _muCover = new Image { Stretch = Stretch.UniformToFill };
        RenderOptions.SetBitmapScalingMode(_muCover, BitmapScalingMode.HighQuality);
        _muCoverHost = new Border
        {
            Width = 92, Height = 92, CornerRadius = new CornerRadius(12), Background = Frozen(Color.FromArgb(0x18, 0xFF, 0xFF, 0xFF)),
            Child = _muCover, Cursor = Cursors.Hand, ToolTip = Loc.T("Double-click: play or pause · right-click: copy the song's name"),
            HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top,
        };
        _muCoverHost.Clip = new RectangleGeometry(new Rect(0, 0, 92, 92), 12, 12);
        _muCoverHost.SizeChanged += (_, e) => _muCoverHost.Clip = new RectangleGeometry(new Rect(e.NewSize), 12, 12);
        _muCoverHost.MouseLeftButtonDown += (_, e) => { if (e.ClickCount == 2) { e.Handled = true; _ = _media.TogglePlayPauseAsync(); MuPress(_muCoverHost); } };
        _muCoverHost.MouseRightButtonUp += (_, e) => { e.Handled = true; MuCopy($"{_media.Title} — {_media.Artist}".Trim(' ', '—'), Loc.T("Song name copied")); };

        _muTitle = MuText("", 13.5, MuInk, FontWeights.SemiBold);
        _muTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        _muArtist = MuText("", 12, MuSoft);
        _muArtist.TextTrimming = TextTrimming.CharacterEllipsis;
        _muLeft = new Grid { Width = 112, Margin = new Thickness(0, 2, 0, 0) };
        for (int r = 0; r < 4; r++) _muLeft.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        _muLeft.Children.Add(_muCoverHost);
        _muTitle.Margin = new Thickness(0, 7, 0, 0);
        Grid.SetRow(_muTitle, 1);
        _muLeft.Children.Add(_muTitle);
        Grid.SetRow(_muArtist, 2);
        _muLeft.Children.Add(_muArtist);
        _muSource = MuText("", 11, Color.FromArgb((byte)(MuSoft.A * 0.8), MuSoft.R, MuSoft.G, MuSoft.B));
        _muSource.TextTrimming = TextTrimming.CharacterEllipsis;
        _muSource.Margin = new Thickness(0, 2, 0, 0);
        _muSource.MouseLeftButtonUp += (_, e) => { e.Handled = true; MuNextPlayer(); };
        Grid.SetRow(_muSource, 3);
        _muLeft.Children.Add(_muSource);
        _muContent.Children.Add(_muLeft);

        // the words: a column that glides, faded at its top and bottom edges
        _muLines = new StackPanel { RenderTransform = _muShift, VerticalAlignment = VerticalAlignment.Top };
        _muLyricsHost = new Grid { ClipToBounds = true, Margin = new Thickness(16, 0, 0, 0), Background = Brushes.Transparent };
        _muLyricsHost.OpacityMask = new LinearGradientBrush
        {
            StartPoint = new Point(0, 0), EndPoint = new Point(0, 1),
            GradientStops = { new GradientStop(Colors.Transparent, 0), new GradientStop(Colors.Black, 0.26), new GradientStop(Colors.Black, 0.78), new GradientStop(Colors.Transparent, 1) },
        };
        // (on a canvas: in a plain grid the column was laid out only as tall as the view, and clipped there, so lines past
        // the first screenful were cut away when it glided up)
        var canvas = new Canvas();
        canvas.Children.Add(_muLines);
        _muLyricsHost.Children.Add(canvas);
        _muNote = MuText("", 12.5, MuSoft);
        _muNote.TextWrapping = TextWrapping.Wrap;
        _muNote.TextAlignment = TextAlignment.Center;
        _muNote.HorizontalAlignment = HorizontalAlignment.Center;
        _muNote.VerticalAlignment = VerticalAlignment.Center;
        _muNote.Margin = new Thickness(12, 0, 12, 0);
        _muLyricsHost.Children.Add(_muNote);
        _muLyricsHost.PreviewMouseWheel += MuWheel;
        _muLyricsHost.SizeChanged += (_, e) =>
        {
            _muLines.Width = e.NewSize.Width; // (the lines wrap at the view's width)
            Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { if (!_muBrowsing) MuFollow(_muLine, animate: false); });
        };
        Grid.SetColumn(_muLyricsHost, 1);
        _muContent.Children.Add(_muLyricsHost);

        _muStageTitle = MuText("", 11, MuSoft);
        _muStageTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        _muStageTitle.HorizontalAlignment = HorizontalAlignment.Center;
        _muStageTitle.VerticalAlignment = VerticalAlignment.Top;
        _muStageTitle.IsHitTestVisible = false;
        _muStageTitle.Visibility = Visibility.Collapsed;
        Grid.SetColumnSpan(_muStageTitle, 2);
        _muContent.Children.Add(_muStageTitle);

        // "Now": back to the line being sung after looking around
        _muNow = new Border
        {
            CornerRadius = new CornerRadius(10), Padding = new Thickness(9, 3, 10, 3), Background = Frozen(Color.FromArgb(0xE6, 0x1E, 0x1E, 0x22)),
            BorderBrush = Frozen(MuLine), BorderThickness = new Thickness(1), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom,
            Margin = new Thickness(0, 0, 2, 4), Cursor = Cursors.Hand, Visibility = Visibility.Collapsed, Opacity = 0,
            Child = new StackPanel { Orientation = Orientation.Horizontal, Children = { Glyph("", 9, Frozen(MuInk)).Also(g => g.Margin = new Thickness(0, 1, 5, 0)), MuText(Loc.T("Now"), 11.5, MuInk) } },
        };
        _muNow.MouseLeftButtonUp += (_, e) => { e.Handled = true; MuBrowseEnd(); };
        Grid.SetColumn(_muNow, 1);
        _muContent.Children.Add(_muNow);

        // the Cover view's side: the song's names large, the album, the line being sung
        _muBigTitle = MuText("", 17, MuInk, FontWeights.SemiBold);
        _muBigTitle.TextWrapping = TextWrapping.Wrap;
        _muBigTitle.LineHeight = 22;
        _muBigTitle.LineStackingStrategy = LineStackingStrategy.BlockLineHeight;
        _muBigTitle.MaxHeight = 44;
        _muBigTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        _muBigArtist = MuText("", 13, MuSoft);
        _muBigArtist.TextTrimming = TextTrimming.CharacterEllipsis;
        _muBigAlbum = MuText("", 12, Color.FromArgb((byte)(MuSoft.A * 0.75), MuSoft.R, MuSoft.G, MuSoft.B));
        _muBigAlbum.TextTrimming = TextTrimming.CharacterEllipsis;
        _muBigLine = MuText("", 12.5, MuInk);
        _muBigLine.TextWrapping = TextWrapping.Wrap;
        _muBigLine.MaxHeight = 36;
        _muBigLine.TextTrimming = TextTrimming.CharacterEllipsis;
        _muBigLine.Margin = new Thickness(0, 10, 0, 0);
        _muCoverInfo = new Grid { Margin = new Thickness(16, 6, 0, 0), Visibility = Visibility.Collapsed };
        var info = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        info.Children.Add(_muBigTitle);
        info.Children.Add(_muBigArtist.Also(t => t.Margin = new Thickness(0, 3, 0, 0)));
        info.Children.Add(_muBigAlbum.Also(t => t.Margin = new Thickness(0, 2, 0, 0)));
        info.Children.Add(_muBigLine);
        _muCoverInfo.Children.Add(info);
        Grid.SetColumn(_muCoverInfo, 1);
        _muContent.Children.Add(_muCoverInfo);

        // ── the progress: the time, the bar (click, drag, wheel), what's left (or the length)
        var progress = new Grid { Margin = new Thickness(0, 6, 0, 0), Height = 16 };
        progress.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(48) });
        progress.ColumnDefinitions.Add(new ColumnDefinition());
        progress.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(48) });
        _muAt = MuText("0:00", 11, MuSoft);
        _muAt.VerticalAlignment = VerticalAlignment.Center;
        System.Windows.Documents.Typography.SetNumeralAlignment(_muAt, FontNumeralAlignment.Tabular);
        progress.Children.Add(_muAt);
        _muLeftTime = MuText("", 11, MuSoft);
        _muLeftTime.VerticalAlignment = VerticalAlignment.Center;
        _muLeftTime.HorizontalAlignment = HorizontalAlignment.Right;
        _muLeftTime.Cursor = Cursors.Hand;
        _muLeftTime.ToolTip = Loc.T("Click: time left or the song's length");
        _muLeftTime.MouseLeftButtonUp += (_, e) => { e.Handled = true; _settings.MusicRemaining = !_settings.MusicRemaining; _settings.Save(); _muLastSec = -1; MusicTick(); };
        System.Windows.Documents.Typography.SetNumeralAlignment(_muLeftTime, FontNumeralAlignment.Tabular);
        Grid.SetColumn(_muLeftTime, 2);
        progress.Children.Add(_muLeftTime);
        _muProgress = new PillSlider
        {
            Height = 16, TrackHeight = 4, Look = SliderLook.Wave, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 4, 0),
            FlowDirection = FlowDirection.LeftToRight, FillBrush = Frozen(MuAccent),
        };
        _muProgress.ValueChanged += v => { if (_muProgress.IsDragging) _muAt.Text = Clock(TimeSpan.FromSeconds(v * _media.Duration.TotalSeconds)); };
        _muProgress.ValueCommitted += v => { if (_media.CanSeek && _media.Duration > TimeSpan.Zero) MuSeek(TimeSpan.FromTicks((long)(_media.Duration.Ticks * v))); };
        var bar = new Grid { Background = Brushes.Transparent, Children = { _muProgress } };
        bar.PreviewMouseWheel += (_, e) =>
        {
            if (!_media.CanSeek || _media.Duration <= TimeSpan.Zero) return;
            e.Handled = true;
            int step = MuSeekStep;
            var to = _media.Position + TimeSpan.FromSeconds(e.Delta > 0 ? step : -step);
            MuSeek(to < TimeSpan.Zero ? TimeSpan.Zero : to > _media.Duration ? _media.Duration : to);
        };
        string SeekTip() => string.Format(Loc.T("Click or drag to move in the song · the wheel steps {0} s"), MuSeekStep);
        bar.ToolTip = SeekTip();
        bar.ToolTipOpening += (_, _) => bar.ToolTip = SeekTip(); // (the step can change in Settings while the page is built)
        Grid.SetColumn(bar, 1);
        progress.Children.Add(bar);
        Grid.SetRow(progress, 1);
        root.Children.Add(progress);

        // ── the controls: the player on the left, the song's buttons in the middle, the view and ⋯ on the right
        var controls = new Grid { Height = 36, Margin = new Thickness(0, 2, 0, 0) };
        controls.ColumnDefinitions.Add(new ColumnDefinition());
        controls.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        controls.ColumnDefinitions.Add(new ColumnDefinition());
        // the playing app's own volume (not Windows' whole sound): the speaker mutes it, the wheel over it steps it
        _muVolG = Glyph(GlyphForLevel(0.7), 13, Frozen(MuSoft));
        _muVolG.HorizontalAlignment = HorizontalAlignment.Center;
        var volBtn = MuButton(_muVolG, 28, Loc.T("Mute this app · the wheel changes its volume"), MuMuteToggle);
        volBtn.PreviewMouseWheel += (_, e) => { e.Handled = true; MuSetVolume(Math.Clamp(_muVol.Value + (e.Delta > 0 ? 0.05 : -0.05), 0, 1), commit: true); };
        _muVol = new PillSlider { Width = 66, Height = 20, TrackHeight = 4, VerticalAlignment = VerticalAlignment.Center, FlowDirection = FlowDirection.LeftToRight, FillBrush = Frozen(MuInk), Margin = new Thickness(2, 0, 0, 0) };
        _muVol.ValueChanged += v => MuSetVolume(v, commit: false);
        _muVol.ToolTip = Loc.T("The volume of the app that's playing");
        _muVolRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed, Children = { volBtn, _muVol }, Margin = new Thickness(-7, 0, 0, 0) }; // (the speaker lines up with the time above it)
        controls.Children.Add(_muVolRow);

        var mid = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _muShuffleG = Glyph("", 13, Frozen(MuSoft));
        _muShuffle = MuButton(_muShuffleG, 30, Loc.T("Shuffle"), () => _ = _media.ToggleShuffleAsync());
        _muPrev = MuButton(Glyph("", 14, Frozen(MuInk)), 32, Loc.T("Previous"), () => _ = _media.PreviousAsync());
        _muPlayGlyph = Glyph("", 15, Frozen(Luma(MuInk) > 0.5 ? Colors.Black : Colors.White));
        _muPlayGlyph.HorizontalAlignment = HorizontalAlignment.Center;
        _muPlay = MuButton(_muPlayGlyph, 34, Loc.T("Play or pause"), () => _ = _media.TogglePlayPauseAsync());
        _muPlay.Background = Frozen(MuInk);
        _muNext = MuButton(Glyph("", 14, Frozen(MuInk)), 32, Loc.T("Next"), () => _ = _media.NextAsync());
        _muRepeatG = Glyph("", 13, Frozen(MuSoft));
        _muRepeatOne = new TextBlock { Text = "1", FontSize = 7.5, FontWeight = FontWeights.Bold, Foreground = Frozen(MuAccent), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 4, 5, 0), Visibility = Visibility.Collapsed };
        _muRepeat = MuButton(new Grid { Children = { _muRepeatG.Also(g => g.HorizontalAlignment = HorizontalAlignment.Center), _muRepeatOne } }, 30, Loc.T("Repeat"), () => _ = _media.CycleRepeatAsync());
        // a little air between the circles, so one's hover never touches the next
        _muShuffle.Margin = new Thickness(0, 0, 6, 0);
        _muRepeat.Margin = new Thickness(6, 0, 0, 0);
        _muPlay.Margin = new Thickness(8, 0, 8, 0);
        foreach (var b in new[] { _muShuffle, _muPrev, _muPlay, _muNext, _muRepeat }) mid.Children.Add(b);
        Grid.SetColumn(mid, 1);
        controls.Children.Add(mid);

        var right = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, -8, 0) }; // (⋯ ends where the time above ends)
        _muViewG = Glyph(MuViewGlyph(MuView), 13, Frozen(MuSoft));
        _muMicG = Glyph(_settings.LyricsOnline ? "\uE720" : "\uEC54", 13, Frozen(_settings.LyricsOnline ? MuInk : MuSoft));
        _muMicG.HorizontalAlignment = HorizontalAlignment.Center;
        right.Children.Add(MuButton(_muMicG, 28, Loc.T("Lyrics on or off"), MuLyricsToggle));
        right.Children.Add(MuButton(_muViewG, 28, Loc.T("Lyrics, Stage or Cover"), () => MuSetView(MuView switch { "lyrics" => "stage", "stage" => "cover", _ => "lyrics" })));
        right.Children.Add(_muMore = MuButton(Glyph("", 13, Frozen(MuSoft)), 28, Loc.T("More"), () => MuSheet(_muSheet.Visibility != Visibility.Visible)));
        foreach (FrameworkElement b in right.Children) b.Margin = new Thickness(2, 0, 2, 0);
        Grid.SetColumn(right, 2);
        controls.Children.Add(right);
        Grid.SetRow(controls, 2);
        root.Children.Add(controls);

        // ── ⋯: everything else, in a sheet over the right side
        _muSheet = BuildMusicSheet();
        page.Children.Add(_muSheet);
        MuApplyView(animate: false);
        if (_muLyrics != null) MuShowLyrics(_muLyrics);
        else if (!_media.HasSession || _media.Title.Length == 0) MuNoteOnly(Loc.T("When music plays, its words show here, in time."));
    }

    static bool IsInside(DependencyObject d, DependencyObject root)
    {
        for (var n = d; n != null; n = n is Visual or System.Windows.Media.Media3D.Visual3D ? VisualTreeHelper.GetParent(n) : LogicalTreeHelper.GetParent(n))
            if (ReferenceEquals(n, root)) return true;
        return false;
    }

    TextBlock MuText(string text, double size, Color color, FontWeight? weight = null) => new()
    {
        Text = text, FontSize = size, Foreground = Frozen(color), FontWeight = weight ?? FontWeights.Normal, FontFamily = ThemeText,
    };

    static double Luma(Color c) => (0.2126 * c.R + 0.7152 * c.G + 0.0722 * c.B) / 255;

    static string MuViewGlyph(string view) => view switch { "stage" => "", "cover" => "", _ => "" };

    /// <summary>A round button: the pointer lights it, a press squeezes it a little.</summary>
    Border MuButton(UIElement content, double size, string tip, Action act)
    {
        var scale = new ScaleTransform(1, 1);
        var b = new Border
        {
            Width = size, Height = size, CornerRadius = new CornerRadius(size / 2), Background = Brushes.Transparent, Child = content, Cursor = Cursors.Hand,
            ToolTip = tip, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = scale,
        };
        System.Windows.Automation.AutomationProperties.SetName(b, tip);
        // the icon sits in the middle of its circle (a plain glyph would hug the left edge, and the hover circle looks off)
        if (content is FrameworkElement fe) { fe.HorizontalAlignment = HorizontalAlignment.Center; fe.VerticalAlignment = VerticalAlignment.Center; }
        if (content is TextBlock tb) tb.TextAlignment = TextAlignment.Center;
        Brush? rest = null;
        b.MouseEnter += (_, _) => { if (!b.IsEnabled) return; rest = b.Background; if (ReferenceEquals(b.Background, Brushes.Transparent)) b.Background = Frozen(Color.FromArgb(0x1A, MuInk.R, MuInk.G, MuInk.B)); else b.Opacity = 0.88; };
        b.MouseLeave += (_, _) => { if (rest != null) b.Background = rest; b.Opacity = b.IsEnabled ? 1 : 0.3; };
        b.MouseLeftButtonDown += (_, e) => { e.Handled = true; MuPress(b); };
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (b.IsEnabled) act(); };
        b.IsEnabledChanged += (_, _) => b.Opacity = b.IsEnabled ? 1 : 0.3;
        return b;
    }

    void MuPress(FrameworkElement el)
    {
        if (ReduceMotion || el.RenderTransform is not ScaleTransform s) return;
        var a = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(260) };
        a.KeyFrames.Add(new EasingDoubleKeyFrame(0.88, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(70)), new CubicEase { EasingMode = EasingMode.EaseOut }));
        a.KeyFrames.Add(new EasingDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(260)), new BackEase { Amplitude = 0.4, EasingMode = EasingMode.EaseOut }));
        s.BeginAnimation(ScaleTransform.ScaleXProperty, a);
        s.BeginAnimation(ScaleTransform.ScaleYProperty, a);
    }

    // ───────────── the song ─────────────

    /// <summary>The song, its names, cover, colours and buttons; a new song asks for its lyrics.</summary>
    void MusicSync()
    {
        if (_muPage == null || _muTitle == null) return;
        bool has = _media.HasSession && _media.Title.Length > 0;
        _muTitle.Text = has ? _media.Title : Loc.T("Nothing playing");
        _muTitle.ToolTip = has ? _media.Title : null; // (a long name is cut at the column's edge: all of it on hover)
        _muBigTitle.ToolTip = _muTitle.ToolTip;
        _muArtist.ToolTip = _muBigArtist.ToolTip = has ? _media.Artist : null;
        _muArtist.Text = has ? _media.Artist : ""; // (nothing playing: the lyrics side already says what shows here)
        _muBigTitle.Text = _muTitle.Text;
        _muBigArtist.Text = _muArtist.Text;
        _muBigAlbum.Text = has ? _media.Album : "";
        _muBigAlbum.ToolTip = has ? _media.Album : null;
        _muBigAlbum.Visibility = _muBigAlbum.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        _muStageTitle.Text = has ? $"{_media.Title} · {_media.Artist}".TrimEnd(' ', '·') : "";
        _muPlayGlyph.Text = _media.IsPlaying ? "" : "";
        _muPrev.IsEnabled = has && _media.CanPrevious;
        _muNext.IsEnabled = has && _media.CanNext;
        _muPlay.IsEnabled = has;
        _muShuffle.Visibility = _media.CanShuffle ? Visibility.Visible : Visibility.Collapsed;
        _muRepeat.Visibility = _media.CanRepeat ? Visibility.Visible : Visibility.Collapsed;
        var accent = MuAccent;
        _muShuffleG.Foreground = Frozen(_media.Shuffle == true ? accent : MuSoft);
        _muRepeatG.Foreground = Frozen(_media.Repeat is "all" or "one" ? accent : MuSoft);
        _muRepeatOne.Visibility = _media.Repeat == "one" ? Visibility.Visible : Visibility.Collapsed;
        _muRepeatOne.Foreground = Frozen(accent);
        if (_muProgress.FillBrush is not SolidColorBrush fb || fb.Color != accent) _muProgress.FillBrush = Frozen(accent);
        MuTintLyrics();
        _muProgress.IsInteractive = _media.CanSeek;
        _muProgress.Cursor = _media.CanSeek ? Cursors.Hand : Cursors.Arrow;
        _muProgress.Live = _media.IsPlaying && MusicVisible && !ReduceMotion; // (the wave flows only while the song plays, on screen)
        MuSourceText();
        MuVolumeRefresh();

        // the cover (and the soft background made from it), only when it changes
        string artKey = has ? _media.Title + "|" + _media.Artist + "|" + (_media.Art?.GetHashCode() ?? 0) : "";
        if (artKey != _muArtKey)
        {
            _muArtKey = artKey;
            _muCover.Source = _media.Art;
            _muCoverHost.Child = _media.Art != null ? _muCover : Glyph("", 26, Frozen(Color.FromArgb(0x66, MuInk.R, MuInk.G, MuInk.B))).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center);
            UpdateMusicBackdrop();
            if (!ReduceMotion && _media.Art != null) _muCover.BeginAnimation(OpacityProperty, new DoubleAnimation(0.2, 1, TimeSpan.FromMilliseconds(260)));
        }
        _muBg.Visibility = _settings.MusicCoverBg && _muBgImg.Source != null ? Visibility.Visible : Visibility.Collapsed;

        // the lyrics: asked when the song changes (its length too: a live take and the studio one differ)
        string key = has ? LyricsService.Key(_media.Title, _media.Artist, _media.Duration) : "";
        if (key != _muKey)
        {
            _muAsk?.Cancel();
            _muLastSec = -1;
            _muKey = key;
            _muLyrics = null;
            _muLine = -2;
            _muBrowsing = false;
            MuNowChip(false);
            if (key.Length == 0) MuNoteOnly(Loc.T("When music plays, its words show here, in time."));
            else if (_settings.LyricsOnline) MuLoadLyrics();
            else MuNoteOnly(""); // the toggle starts a fresh lookup when lyrics come back on
        }
    }

    /// <summary>
    /// Once you've opened the page, the next songs' words are looked up as they start (the page then opens on them at
    /// once). Never before you've opened it, and never with lyrics online off.
    /// </summary>
    string _muPrefetched = "";
    void MuPrefetch()
    {
        if (!_settings.LyricsOnline || PageHidden(MusicPage) || !_media.HasSession || _media.Title.Length == 0 || _media.Duration <= TimeSpan.Zero) return;
        string key = LyricsService.Key(_media.Title, _media.Artist, _media.Duration);
        if (key == _muPrefetched) return;
        _muPrefetched = key;
        var (t, a, al, d) = (_media.Title, _media.Artist, _media.Album, _media.Duration);
        _ = Task.Run(async () => { try { await LyricsService.GetAsync(t, a, al, d, true, CancellationToken.None); } catch { } });
    }

    void MuSourceText()
    {
        if (_muSource == null) return;
        var players = _media.Players;
        string name = MuAppName(_media.Current?.AppId ?? _media.SourceApp ?? "");
        _muSource.Text = players.Count > 1 ? $"{name}  ·  {players.Count}" : name;
        _muSource.ToolTip = players.Count > 1 ? Loc.T("Several players: click for the next one") : null;
        _muSource.Cursor = players.Count > 1 ? Cursors.Hand : Cursors.Arrow;
    }

    /// <summary>"SpotifyAB.SpotifyMusic_…!Spotify" → "Spotify", "chrome.exe" → "Chrome".</summary>
    static string MuAppName(string id)
    {
        if (id.Length == 0) return "";
        string s = id.Contains('!') ? id[(id.LastIndexOf('!') + 1)..] : id;
        s = System.IO.Path.GetFileNameWithoutExtension(s.Replace('/', '\\').Split('\\')[^1]);
        if (s.Contains('.')) s = s[(s.LastIndexOf('.') + 1)..];
        if (s.Equals("msedge", StringComparison.OrdinalIgnoreCase)) return "Edge";
        return s.Length == 0 ? "" : char.ToUpperInvariant(s[0]) + s[1..];
    }

    void MuNextPlayer()
    {
        var players = _media.Players;
        if (players.Count < 2) return;
        int at = players.ToList().FindIndex(p => ReferenceEquals(p, _media.Current));
        _media.Select(players[(at + 1) % players.Count]);
        FeelSound(Sfx.Cue.Tap);
    }

    /// <summary>The cover a few pixels wide: stretched over the page it's a soft, blurred light that costs nothing to draw.</summary>
    /// <summary>Settings changed the cover background (on or off, its blur, how clearly it shows): drawn again now.</summary>
    internal void PrefMusicBgChanged()
    {
        if (_muBgImg == null || _muBg == null) return;
        UpdateMusicBackdrop(debounce: true);
        _muBgImg.Opacity = Math.Clamp(_settings.MusicBgClear, 10, 100) / 100.0;
        _muBg.BeginAnimation(OpacityProperty, null);
        _muBg.Opacity = 1;
        _muBg.Visibility = _settings.MusicCoverBg && _muBgImg.Source != null ? Visibility.Visible : Visibility.Collapsed;
    }

    int _muBgVersion;
    BitmapSource? _muBlurSource;
    int _muBlurRadius;
    async void UpdateMusicBackdrop(bool debounce = false)
    {
        int version = ++_muBgVersion;
        if (!_settings.MusicCoverBg || _media.Art is not BitmapSource art)
        {
            _muBlurSource = null;
            _muBgImg.Source = null;
            _muBg.Visibility = Visibility.Collapsed;
            return;
        }

        int blur = _settings.MusicBgBlur;
        if (_muBgImg.Source != null && art == _muBlurSource && blur == _muBlurRadius) return;
        if (art != _muBlurSource) _muBgImg.Source = null;
        if (debounce) await Task.Delay(60);
        if (version != _muBgVersion) return;
        // MediaService freezes album art. A dispatcher-bound bitmap must stay on its owning thread.
        var result = art.IsFrozen ? await Task.Run(() => SoftArt(art, blur)) : SoftArt(art, blur);
        if (version != _muBgVersion || art != _media.Art || !_settings.MusicCoverBg) return;
        _muBlurSource = art;
        _muBlurRadius = blur;
        _muBgImg.Source = result;
        _muBg.Visibility = result == null ? Visibility.Collapsed : Visibility.Visible;
    }

    /// <summary>
    /// The cover as a soft background: brought down to 96 px across (smoothly, from twice that), then blurred like a
    /// lens out of focus (three box passes make a gaussian) as much as Settings asks (0 %: only softened by the
    /// stretch; 100 %: a wash of its colours), so over the page it's smooth, with no blocks or bands. Made once per
    /// song (or per change in Settings), in about a millisecond.
    /// </summary>
    static ImageSource? SoftArt(ImageSource? art, int blurPercent)
    {
        if (art is not BitmapSource b || b.PixelWidth < 4 || b.PixelHeight < 4) return null;
        try
        {
            const int W = 96;
            int R = (int)Math.Round(Math.Clamp(blurPercent, 0, 100) / 100.0 * 7); // (each pass's reach, in pixels of the small picture)
            int h = Math.Clamp((int)Math.Round(W * (double)b.PixelHeight / b.PixelWidth), 4, 384);
            // twice the size first, then each 2×2 averaged: a clean shrink however big the cover is
            var twice = new TransformedBitmap(b, new ScaleTransform(2.0 * W / b.PixelWidth, 2.0 * h / b.PixelHeight));
            var bgra = new FormatConvertedBitmap(twice, PixelFormats.Bgra32, null, 0);
            int tw = bgra.PixelWidth, th = bgra.PixelHeight;
            var big = new byte[tw * th * 4];
            bgra.CopyPixels(big, tw * 4, 0);
            int w = Math.Min(W, tw / 2); h = Math.Min(h, th / 2);
            if (w < 2 || h < 2) return null;
            var px = new float[w * h * 3];
            for (int y = 0; y < h; y++)
                for (int x = 0; x < w; x++)
                    for (int c = 0; c < 3; c++)
                    {
                        int a = ((2 * y) * tw + 2 * x) * 4 + c, d = ((2 * y + 1) * tw + 2 * x) * 4 + c;
                        px[(y * w + x) * 3 + c] = (big[a] + big[a + 4] + big[d] + big[d + 4]) / 4f;
                    }
            var tmp = new float[px.Length];
            if (R > 0) for (int pass = 0; pass < 3; pass++) { BoxBlur(px, tmp, w, h, R, horizontal: true); BoxBlur(tmp, px, w, h, R, horizontal: false); }
            var outPx = new byte[w * h * 4];
            for (int i = 0; i < w * h; i++)
            {
                outPx[i * 4] = (byte)Math.Clamp(px[i * 3] + 0.5f, 0, 255);
                outPx[i * 4 + 1] = (byte)Math.Clamp(px[i * 3 + 1] + 0.5f, 0, 255);
                outPx[i * 4 + 2] = (byte)Math.Clamp(px[i * 3 + 2] + 0.5f, 0, 255);
                outPx[i * 4 + 3] = 255;
            }
            var soft = BitmapSource.Create(w, h, 96, 96, PixelFormats.Bgra32, null, outPx, w * 4);
            soft.Freeze();
            return soft;
        }
        catch { return null; }
    }

    /// <summary>One pass of a box blur along rows or columns (the edges repeat their last pixel).</summary>
    static void BoxBlur(float[] src, float[] dst, int w, int h, int r, bool horizontal)
    {
        int n = horizontal ? w : h, lines = horizontal ? h : w;
        float k = 1f / (2 * r + 1);
        for (int l = 0; l < lines; l++)
            for (int c = 0; c < 3; c++)
            {
                int At(int i) => (horizontal ? l * w + Math.Clamp(i, 0, n - 1) : Math.Clamp(i, 0, n - 1) * w + l) * 3 + c;
                float sum = 0;
                for (int i = -r; i <= r; i++) sum += src[At(i)];
                for (int i = 0; i < n; i++)
                {
                    dst[At(i)] = sum * k;
                    sum += src[At(i + r + 1)] - src[At(i - r)];
                }
            }
    }

    /// <summary>One notch of the wheel on the song's bar, in seconds (Settings → Pages: 5 unless changed).</summary>
    int MuSeekStep => Math.Clamp(_settings.MusicSeekStep, 1, 60);

    void MuSeek(TimeSpan to)
    {
        _ = _media.SeekAsync(to);
        _muLastSec = -1;
        if (!_muBrowsing) _muLine = -2; // (follow from the new place at once)
        MusicTick();
    }

    static string Clock(TimeSpan t) => t.TotalHours >= 1 ? $"{(int)t.TotalHours}:{t.Minutes:00}:{t.Seconds:00}" : $"{(int)t.TotalMinutes}:{t.Seconds:00}";

    // ───────────── the tick: the time, the bar, the line being sung ─────────────

    void MusicTick()
    {
        if (_muPage == null || _muTitle == null) return;
        var dur = _media.Duration;
        var pos = _media.Position;
        if (!_muProgress.IsDragging)
        {
            int sec = (int)pos.TotalSeconds;
            if (sec != _muLastSec)
            {
                bool jump = _muLastSec < 0;
                _muLastSec = sec;
                double total = dur.TotalSeconds;
                if (total <= 0) _muProgress.Glide(0, 0);
                else if (_media.IsPlaying && !jump) _muProgress.Glide((pos.TotalSeconds + _media.Rate) / total, 1.0);
                else _muProgress.Glide(pos.TotalSeconds / total, 0);
                _muAt.Text = dur > TimeSpan.Zero ? Clock(pos) : "";
                _muLeftTime.Text = dur <= TimeSpan.Zero ? "" : _settings.MusicRemaining ? "-" + Clock(dur - pos < TimeSpan.Zero ? TimeSpan.Zero : dur - pos) : Clock(dur);
            }
        }
        // looking around: the words come back to now after a few quiet seconds
        if (_muBrowsing && (DateTime.UtcNow - _muBrowseAt).TotalSeconds > 4) MuBrowseEnd();
        if (!_settings.LyricsOnline || _muLyrics?.Synced is not { Count: > 0 } lines) return;
        int line = LyricsService.LineAt(lines, pos + TimeSpan.FromMilliseconds(_muOffset + 150)); // (a hair early: the eye reads ahead)
        if (line != _muLine)
        {
            int was = _muLine;
            _muLine = line;
            MuEmphasis(was, line);
            if (!_muBrowsing) MuFollow(line, animate: was != -2);
            _muBigLine.Text = line >= 0 ? lines[line].Text : "";
            _muBigLine.ToolTip = _muBigLine.Text.Length > 0 ? _muBigLine.Text : null;
        }
    }

    // ───────────── the lyrics ─────────────

    async void MuLoadLyrics()
    {
        _muAsk?.Cancel();
        _muAsk?.Dispose();
        var ask = _muAsk = new CancellationTokenSource();
        string key = _muKey;
        _muOffset = 0;
        MuNoteOnly(Loc.T("Looking for the words…"));
        LyricsService.Lyrics? found = null;
        try
        {
            var (title, artist, album, dur, online) = (_media.Title, _media.Artist, _media.Album, _media.Duration, _settings.LyricsOnline);
            found = await LyricsService.GetAsync(title, artist, album, dur, online, ask.Token);
            if (ask.IsCancellationRequested || key != _muKey) return;
            int offset = await Task.Run(() => LyricsService.OffsetMs(key));
            if (ask.IsCancellationRequested || key != _muKey) return;
            _muOffset = offset;
        }
        catch (OperationCanceledException) { return; }
        catch { }
        if (ask.IsCancellationRequested || key != _muKey) return;
        _muLyrics = found;
        if (found == null)
        {
            MuNoteOnly(_settings.LyricsOnline ? Loc.T("No words found for this song.\n⋯ → Find them on the web") : Loc.T("Looking up words online is off (⋯)."));
            return;
        }
        MuShowLyrics(found);
    }

    void MuNoteOnly(string text)
    {
        if (_muLines == null) return;
        _muLines.Children.Clear();
        _muLineEls.Clear();
        _muBigLine.ToolTip = null;
        _muNote.Text = text;
        _muNote.Visibility = Visibility.Visible;
        _muBigLine.Text = "";
        if (!ReduceMotion) _muNote.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(220)));
    }

    void MuShowLyrics(LyricsService.Lyrics l)
    {
        if (_muLines == null) return;
        _muLines.Children.Clear();
        _muLineEls.Clear();
        _muLine = -2;
        if (MuView == "cover")
        {
            _muBigLine.Text = "";
            MusicTick();
            return;
        }
        _muShift.BeginAnimation(TranslateTransform.YProperty, null);
        _muShift.Y = 0;
        if (l.Instrumental && l.Synced is not { Count: > 0 } && string.IsNullOrWhiteSpace(l.Plain)) { MuNoteOnly("♪  " + Loc.T("Instrumental")); return; }
        _muNote.Visibility = Visibility.Collapsed;
        bool stage = MuView == "stage";
        var (dim, now) = MuSizes;
        if (l.Synced is { Count: > 0 } synced)
        {
            for (int i = 0; i < synced.Count; i++)
            {
                var t = MuLyricLine(synced[i].Text.Length > 0 ? synced[i].Text : "♪", now, stage);
                var s = (ScaleTransform)t.RenderTransform;
                s.ScaleX = s.ScaleY = dim / now;
                t.Opacity = 0.34;
                int at = i;
                t.MouseLeftButtonUp += (_, e) =>
                {
                    if (!_media.CanSeek) return;
                    e.Handled = true;
                    _muBrowsing = false;
                    MuNowChip(false);
                    MuSeek(synced[at].At - TimeSpan.FromMilliseconds(_muOffset) + TimeSpan.FromMilliseconds(60));
                    FeelSound(Sfx.Cue.Tap);
                };
                t.MouseEnter += (_, _) => { if (at != _muLine) { t.BeginAnimation(OpacityProperty, null); t.Opacity = 0.72; } };
                t.MouseLeave += (_, _) => { if (at != _muLine) t.Opacity = MuRestOpacity(at); };
                t.ToolTip = _media.CanSeek ? Loc.T("Click: the song goes here") : null;
                _muLines.Children.Add(t);
                _muLineEls.Add(t);
            }
            _muLines.Children.Add(new Border { Height = 60 }); // (room after the last line, so it can come to the middle)
            _muLyricInk = null;
            MuTintLyrics();
            if (!ReduceMotion) _muLines.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(260)));
            Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { _muLine = -2; MusicTick(); if (_muLine == -2 || _muLine == -1) MuFollow(-1, animate: false); });
            return;
        }
        // untimed: all the words, scrolled with the wheel
        var note = MuText(Loc.T("Not timed: scroll to read along"), 11, MuSoft);
        note.Margin = new Thickness(0, 6, 0, 8);
        note.HorizontalAlignment = stage ? HorizontalAlignment.Center : HorizontalAlignment.Left;
        _muLines.Children.Add(note);
        foreach (var row in (l.Plain ?? "").Replace("\r", "").Split('\n'))
        {
            var t = MuLyricLine(row.Length > 0 ? row : " ", dim, stage);
            t.Opacity = 0.8;
            _muLines.Children.Add(t);
        }
        _muLines.Children.Add(new Border { Height = 40 });
        _muLyricInk = null;
        MuTintLyrics();
    }

    string? _muLyricInk;

    /// <summary>
    /// The words in the song's own light: white leaning a third of the way toward the cover's colour, drifting along the
    /// line toward its second colour; a cover without colour (or Neon, with its own) keeps the plain ink. One brush for
    /// every line, made when the song or its cover changes: nothing more to do while it plays.
    /// </summary>
    void MuTintLyrics()
    {
        bool tint = !_cyber && _media.Art != null && _media.Accent != Colors.White;
        string key = tint ? $"{_media.Accent}|{_media.Accent2}|{MuInk}" : "ink|" + MuInk;
        if (key == _muLyricInk || _muLines == null) return;
        _muLyricInk = key;
        Brush ink;
        if (!tint) ink = Frozen(MuInk);
        else
        {
            static Color Toward(Color from, Color to, double k) => Color.FromRgb((byte)(from.R + (to.R - from.R) * k), (byte)(from.G + (to.G - from.G) * k), (byte)(from.B + (to.B - from.B) * k));
            var a = Toward(MuInk, _media.Accent, 0.34);
            var b = Toward(MuInk, _media.Accent2, 0.22);
            var g = new LinearGradientBrush(a, b, 0) { MappingMode = BrushMappingMode.RelativeToBoundingBox };
            g.Freeze();
            ink = g;
        }
        foreach (var t in _muLines.Children.OfType<TextBlock>()) if (t.Foreground is not SolidColorBrush { Color: var c } || c != MuSoft) t.Foreground = ink; // (the "not timed" note keeps its grey)
        if (_muBigLine != null) _muBigLine.Foreground = ink;
    }

    TextBlock MuLyricLine(string text, double size, bool stage) => new()
    {
        Text = text, FontSize = size, FontWeight = FontWeights.SemiBold, FontFamily = ThemeText, Foreground = Frozen(MuInk),
        TextWrapping = TextWrapping.Wrap, TextAlignment = stage ? TextAlignment.Center : TextAlignment.Left, Margin = new Thickness(0, 0, 0, stage ? 7 : 5),
        RenderTransformOrigin = stage ? new Point(0.5, 0.5) : new Point(0, 0.5), RenderTransform = new ScaleTransform(1, 1), Cursor = Cursors.Hand,
        LineHeight = size * 1.22,
    };

    double MuRestOpacity(int i) => _muLine >= 0 && i == _muLine + 1 ? 0.55 : 0.34;

    /// <summary>The line being sung grows to full size and full light; the one before shrinks back; the next one half lit.</summary>
    void MuEmphasis(int was, int now)
    {
        var (dim, big) = MuSizes;
        double small = dim / big;
        void Set(int i, double scale, double opacity)
        {
            if (i < 0 || i >= _muLineEls.Count) return;
            var t = _muLineEls[i];
            var s = (ScaleTransform)t.RenderTransform;
            if (ReduceMotion)
            {
                s.ScaleX = s.ScaleY = scale;
                t.Opacity = opacity;
                return;
            }
            var d = TimeSpan.FromMilliseconds(scale > small ? 340 : 260);
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var a = new DoubleAnimation(scale, d) { EasingFunction = ease };
            s.BeginAnimation(ScaleTransform.ScaleXProperty, a);
            s.BeginAnimation(ScaleTransform.ScaleYProperty, a);
            t.BeginAnimation(OpacityProperty, new DoubleAnimation(opacity, d) { EasingFunction = ease });
        }
        if (was >= 0) Set(was, small, 0.34);
        if (was + 1 != now) Set(was + 1, small, 0.34);
        Set(now, 1, 1);
        Set(now + 1, small, 0.55);
    }

    /// <summary>The column glides so the line being sung sits a little above the middle (in the middle on Stage).</summary>
    void MuFollow(int line, bool animate)
    {
        if (_muLyricsHost == null || _muLineEls.Count == 0) return;
        double hostH = _muLyricsHost.ActualHeight;
        if (hostH <= 0) return;
        int i = Math.Clamp(line, 0, _muLineEls.Count - 1);
        var el = _muLineEls[i];
        double top = VisualTreeHelper.GetOffset(el).Y; // (its place in the column, not where its growing scale puts it)
        double anchor = MuView == "stage" ? 0.46 : 0.38;
        double y = -(top + el.ActualHeight / 2) + hostH * anchor;
        if (line < 0) y = hostH * anchor - el.ActualHeight / 2; // (before the first line: it waits at the anchor)
        y = Math.Round(y); // (resting between two pixels, the words would look soft)
        if (!animate || ReduceMotion)
        {
            _muShift.BeginAnimation(TranslateTransform.YProperty, null);
            _muShift.Y = y;
            return;
        }
        _muShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(y, TimeSpan.FromMilliseconds(390)) { EasingFunction = new QuinticEase { EasingMode = EasingMode.EaseOut } });
    }

    void MuWheel(object sender, MouseWheelEventArgs e)
    {
        if (_muLines.Children.Count == 0 || _muNote.Visibility == Visibility.Visible) return;
        e.Handled = true;
        double hostH = _muLyricsHost.ActualHeight, total = _muLines.ActualHeight;
        double cur = _muShift.Y;
        _muShift.BeginAnimation(TranslateTransform.YProperty, null);
        double y = Math.Clamp(cur + e.Delta * 0.45, Math.Min(0, hostH * 0.4 - total), hostH * 0.4);
        if (ReduceMotion) _muShift.Y = y;
        else { _muShift.Y = cur; _muShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(y, TimeSpan.FromMilliseconds(200)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } }); }
        if (_muLyrics?.Synced is { Count: > 0 })
        {
            _muBrowsing = true;
            _muBrowseAt = DateTime.UtcNow;
            MuNowChip(true);
        }
    }

    void MuBrowseEnd()
    {
        _muBrowsing = false;
        MuNowChip(false);
        MuFollow(_muLine, animate: true);
    }

    void MuNowChip(bool on)
    {
        if (_muNow == null) return;
        if (on && _muNow.Visibility == Visibility.Visible) return;
        if (on) _muNow.Visibility = Visibility.Visible;
        var a = new DoubleAnimation(on ? 1 : 0, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 160));
        if (!on) a.Completed += (_, _) => { if (!_muBrowsing) _muNow.Visibility = Visibility.Collapsed; };
        _muNow.BeginAnimation(OpacityProperty, a);
    }

    // ───────────── views ─────────────

    void MuSetView(string view)
    {
        if (view != "cover" && !_settings.LyricsOnline) { _settings.MusicView = view; MuLyricsToggle(); if (_muSheet.IsVisible) MuSheetRefresh(); return; } // (you asked for the words: they come back on)
        _settings.MusicView = view;
        _settings.Save();
        _muViewG.Text = MuViewGlyph(view);
        MuApplyView(animate: true);
        if (_muLyrics != null) MuShowLyrics(_muLyrics); // (Stage sets the words larger and centred)
        FeelSound(Sfx.Cue.Tap);
        if (_muSheet.Visibility == Visibility.Visible) MuSheetRefresh();
    }

    void MuApplyView(bool animate)
    {
        string v = MuView;
        bool lyrics = v == "lyrics", stage = v == "stage", cover = v == "cover";
        _muLeft.Visibility = stage ? Visibility.Collapsed : Visibility.Visible;
        _muLyricsHost.Visibility = cover ? Visibility.Collapsed : Visibility.Visible;
        _muCoverInfo.Visibility = cover ? Visibility.Visible : Visibility.Collapsed;
        _muBigLine.Visibility = _settings.LyricsOnline ? Visibility.Visible : Visibility.Collapsed; // (lyrics off: no words anywhere)
        double side = cover ? 126 : 85;
        _muCoverHost.Width = _muCoverHost.Height = side;
        _muLeft.Width = cover ? 126 : 112;
        _muTitle.Visibility = _muArtist.Visibility = cover ? Visibility.Collapsed : Visibility.Visible;
        _muStageTitle.Visibility = stage ? Visibility.Visible : Visibility.Collapsed;
        _muLyricsHost.Margin = new Thickness(stage ? 0 : 16, stage ? 16 : 0, 0, 0);
        if (_muViewG != null) _muViewG.Text = MuViewGlyph(v);
        if (animate && !ReduceMotion) _muContent.BeginAnimation(OpacityProperty, new DoubleAnimation(0.25, 1, TimeSpan.FromMilliseconds(240)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
    }

    // ───────────── ⋯ the sheet ─────────────

    StackPanel _muSheetRows = null!;

    Border _muMore = null!;

    Border BuildMusicSheet()
    {
        _muSheetRows = new StackPanel();
        var sheet = new Border
        {
            Width = 312, Margin = new Thickness(0, 3, 18, 43), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Stretch,
            CornerRadius = new CornerRadius(_cyber ? 0 : 14), Padding = new Thickness(12, 6, 7, 6),
            Background = Frozen(Color.FromRgb(0x15, 0x15, 0x18)),
            BorderBrush = Frozen(Color.FromArgb(0x24, 0xFF, 0xFF, 0xFF)), BorderThickness = new Thickness(1),
            Child = new ScrollViewer { Content = _muSheetRows, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false },
            Visibility = Visibility.Collapsed, Opacity = 0, RenderTransform = new TranslateTransform(),
            Effect = ReduceMotion ? null : new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 18, ShadowDepth = 4, Direction = 270, Opacity = 0.45, Color = Colors.Black },
        };
        return Own(sheet); // Keep the backplate opaque over lyrics in translucent themes.
    }

    void MuSheet(bool open)
    {
        if (_muSheet == null) return;
        if (open) { MuSheetRefresh(); _muSheet.Visibility = Visibility.Visible; FeelSound(Sfx.Cue.Tap); }
        var shift = (TranslateTransform)_muSheet.RenderTransform;
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        var d = TimeSpan.FromMilliseconds(ReduceMotion ? 1 : open ? 220 : 150);
        var fade = new DoubleAnimation(open ? 1 : 0, d) { EasingFunction = ease };
        if (!open) fade.Completed += (_, _) => { if (_muSheet.Opacity < 0.05) _muSheet.Visibility = Visibility.Collapsed; };
        _muSheet.BeginAnimation(OpacityProperty, fade);
        shift.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(open ? 14 : 0, open ? 0 : 10, d) { EasingFunction = ease });
    }

    void MuSheetRefresh()
    {
        var rows = _muSheetRows;
        rows.Children.Clear();
        var soft = Frozen(MuSoft);
        var ink = Frozen(MuInk);

        Grid Row(string label, UIElement control)
        {
            var g = new Grid { Height = 25, Margin = new Thickness(0, 0, 4, 0) };
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var t = MuText(label, 11.5, MuSoft);
            t.TextTrimming = TextTrimming.CharacterEllipsis;
            t.ToolTip = label;
            t.VerticalAlignment = VerticalAlignment.Center;
            g.Children.Add(t);
            Grid.SetColumn(control, 1);
            g.Children.Add(control);
            return g;
        }
        Border Seg((string Key, string Name)[] options, string now, Action<string> pick)
        {
            var strip = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (var (key, name) in options)
            {
                bool on = key == now;
                var b = new Border
                {
                    CornerRadius = new CornerRadius(_cyber ? 0 : 6), Padding = new Thickness(8, 2, 8, 3), Cursor = Cursors.Hand,
                    Background = on ? Frozen(Color.FromArgb(0x2E, MuInk.R, MuInk.G, MuInk.B)) : Brushes.Transparent,
                    Child = MuText(name, 11.5, on ? MuInk : MuSoft).Also(t => { t.MaxWidth = 48; t.ToolTip = name; t.TextTrimming = TextTrimming.CharacterEllipsis; }),
                };
                string k = key;
                b.MouseLeftButtonUp += (_, e) => { e.Handled = true; pick(k); };
                strip.Children.Add(b);
            }
            return new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(2), Background = Frozen(Color.FromArgb(0x10, MuInk.R, MuInk.G, MuInk.B)), Child = strip, VerticalAlignment = VerticalAlignment.Center };
        }
        Border Toggle(bool on, Action flip)
        {
            var knob = new Border { Width = 12, Height = 12, CornerRadius = new CornerRadius(6), Background = on ? Frozen(Luma(MuAccent) > 0.55 ? Colors.Black : Colors.White) : ink, HorizontalAlignment = on ? HorizontalAlignment.Right : HorizontalAlignment.Left, Margin = new Thickness(2) };
            var b = new Border { Width = 30, Height = 16, CornerRadius = new CornerRadius(8), Background = on ? Frozen(MuAccent) : Frozen(Color.FromArgb(0x38, MuInk.R, MuInk.G, MuInk.B)), Child = knob, Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center };
            b.MouseLeftButtonUp += (_, e) => { e.Handled = true; flip(); MuSheetRefresh(); };
            return b;
        }
        Border Chip(string glyph, string text, Action act)
        {
            var b = new Border
            {
                CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 3, 9, 4), Margin = new Thickness(0, 0, 6, 0), Cursor = Cursors.Hand,
                Background = Frozen(Color.FromArgb(0x16, MuInk.R, MuInk.G, MuInk.B)),
                Child = new StackPanel { Orientation = Orientation.Horizontal, Children = { Glyph(glyph, 10.5, soft).Also(g => g.Margin = new Thickness(0, 1, 5, 0)), MuText(text, 11.5, MuInk) } },
            };
            b.MouseEnter += (_, _) => b.Background = Frozen(Color.FromArgb(0x26, MuInk.R, MuInk.G, MuInk.B));
            b.MouseLeave += (_, _) => b.Background = Frozen(Color.FromArgb(0x16, MuInk.R, MuInk.G, MuInk.B));
            b.MouseLeftButtonUp += (_, e) => { e.Handled = true; act(); };
            return b;
        }

        rows.Children.Add(Row(Loc.T("View"), Seg(new[] { ("lyrics", Loc.T("Lyrics")), ("stage", Loc.T("Stage")), ("cover", Loc.T("Cover")) }, MuView, MuSetView)));
        rows.Children.Add(Row(Loc.T("Text"), Seg(new[] { ("s", "S"), ("m", "M"), ("l", "L") }, _settings.MusicSize is "s" or "l" ? _settings.MusicSize : "m", v =>
        {
            _settings.MusicSize = v;
            _settings.Save();
            if (_muLyrics != null) MuShowLyrics(_muLyrics);
            MuSheetRefresh();
        })));

        // the sync nudge, this song only (kept with its words)
        var sync = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var value = MuText(_muOffset == 0 ? Loc.T("In time") : $"{(_muOffset > 0 ? "+" : "−")}{Math.Abs(_muOffset) / 1000.0:0.0} s", 11.5, MuInk);
        value.MinWidth = 50;
        value.TextAlignment = TextAlignment.Center;
        value.VerticalAlignment = VerticalAlignment.Center;
        value.Cursor = Cursors.Hand;
        value.ToolTip = Loc.T("Click: back in time");
        value.MouseLeftButtonUp += (_, e) => { e.Handled = true; MuNudge(-_muOffset); };
        sync.Children.Add(MuButton(Glyph("", 9, soft), 22, Loc.T("Words earlier"), () => MuNudge(250)));
        sync.Children.Add(value);
        sync.Children.Add(MuButton(Glyph("", 9, soft), 22, Loc.T("Words later"), () => MuNudge(-250)));
        var syncRow = Row(Loc.T("Sync"), sync);
        syncRow.ToolTip = Loc.T("The words ahead of or behind the song? Nudge them (this song only)");
        syncRow.IsEnabled = _muLyrics?.Synced is { Count: > 0 };
        syncRow.Opacity = syncRow.IsEnabled ? 1 : 0.4;
        rows.Children.Add(syncRow);

        rows.Children.Add(Row(Loc.T("Cover as background"), Toggle(_settings.MusicCoverBg, () =>
        {
            _settings.MusicCoverBg = !_settings.MusicCoverBg;
            UpdateMusicBackdrop();
            _settings.Save();
            _muBg.Visibility = _settings.MusicCoverBg && _muBgImg.Source != null ? Visibility.Visible : Visibility.Collapsed;
            if (!ReduceMotion && _muBg.Visibility == Visibility.Visible) _muBg.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(300)));
        })));
        string sleepText = _muSleepMode switch { "off" => Loc.T("Off"), "song" => Loc.T("End of song"), _ => string.Format(Loc.T("{0} min"), _muSleepMode) };
        var sleepChip = Chip("\uE708", sleepText, () => MuSleepSet(_muSleepMode switch { "off" => "15", "15" => "30", "30" => "60", "60" => "song", _ => "off" }));
        sleepChip.Margin = new Thickness(0);
        sleepChip.VerticalAlignment = VerticalAlignment.Center;
        if (_muSleepMode != "off") sleepChip.Background = Frozen(Color.FromArgb(0x30, MuAccent.R, MuAccent.G, MuAccent.B));
        rows.Children.Add(Row(Loc.T("Pause after"), sleepChip)
            .Also(r => r.ToolTip = _muSleepMode == "off" ? Loc.T("The music pauses by itself: after some minutes, or at the end of this song")
                : _muSleepMode == "song" ? Loc.T("Pauses at the end of this song") : string.Format(Loc.T("Pauses in {0} min"), Math.Max(1, (int)Math.Ceiling((_muSleepAt - DateTime.UtcNow).TotalMinutes)))));

        var acts = new WrapPanel { Margin = new Thickness(0, 3, 0, 0) };
        string? lineNow = _muLyrics?.Synced is { Count: > 0 } s && _muLine >= 0 && _muLine < s.Count ? s[_muLine].Text : null;
        if (lineNow is { Length: > 0 }) acts.Children.Add(Chip("", Loc.T("Copy the line"), () => { MuCopy(lineNow, Loc.T("Line copied")); MuSheet(false); }));
        string all = _muLyrics?.Synced is { Count: > 0 } sy ? string.Join(Environment.NewLine, sy.Select(x => x.Text)) : _muLyrics?.Plain ?? "";
        if (all.Trim().Length > 0) acts.Children.Add(Chip("", Loc.T("Copy all"), () => { MuCopy(all.Trim(), Loc.T("Words copied")); MuSheet(false); }));
        if (_media.Title.Length > 0)
            acts.Children.Add(Chip("", Loc.T("On the web"), () =>
            {
                // with the web search chosen in Settings → Search
                Launch(Engine(_settings.SearchEngine).Url + Uri.EscapeDataString($"{LyricsService.Clean(_media.Artist, artist: true)} {LyricsService.Clean(_media.Title)} lyrics"));
                MuSheet(false);
            }));
        rows.Children.Add(acts);
    }

    // ───────────── lyrics on or off, the app's volume, the sleep timer ─────────────

    void MuLyricsToggle()
    {
        _settings.LyricsOnline = !_settings.LyricsOnline;
        _settings.Save();
        _muMicG.Text = _settings.LyricsOnline ? "\uE720" : "\uEC54";
        _muMicG.Foreground = Frozen(_settings.LyricsOnline ? MuInk : MuSoft);
        if (!_settings.LyricsOnline) { _muAsk?.Cancel(); _muLineEls.Clear(); _muLines.Children.Clear(); }
        else if (_muLyrics == null) { _muKey = ""; MusicSync(); } // (the words looked up now)
        MuApplyView(animate: true);
        if (_settings.LyricsOnline && _muLyrics != null) MuShowLyrics(_muLyrics);
        MuSourceFlash(_settings.LyricsOnline ? Loc.T("Lyrics on") : Loc.T("Lyrics off"));
    }

    string? _musicPlayer;
    async void MuVolumeRefresh()
    {
        if (_muVol == null) return;
        string? player = _media.HasSession ? _media.SourceApp : null;
        if (_musicPlayer != player) _muVolRow.Visibility = Visibility.Collapsed;
        else if (_muVol.IsDragging) return;
        int version = ++_muVolVersion;
        float? v = await _audio.FindAppVolumeAsync(player);
        if (version != _muVolVersion || player != (_media.HasSession ? _media.SourceApp : null)) return;
        _musicPlayer = player;
        _muVolRow.Visibility = v != null ? Visibility.Visible : Visibility.Collapsed;
        if (v is not { } level) return;
        _muVol.Value = level;
        _muVolG.Text = GlyphForLevel(level);
        if (level > 0.02) _muVolBefore = level;
    }

    void MuSetVolume(double v, bool commit)
    {
        if (!_media.HasSession || _musicPlayer != _media.SourceApp) return;
        _muVolVersion++; // ignore a level read that started before the user moved the slider
        _audio.SetAppVolume(_musicPlayer, (float)v);
        if (commit) _muVol.Value = v;
        _muVolG.Text = GlyphForLevel(v);
        if (v > 0.02) _muVolBefore = v;
    }

    void MuMuteToggle()
    {
        double to = _muVol.Value > 0.01 ? 0 : Math.Max(0.1, _muVolBefore);
        MuSetVolume(to, commit: true);
    }

    void MuSleepSet(string mode)
    {
        _muSleepMode = mode;
        _muSleepSong = LyricsService.Key(_media.Title, _media.Artist, _media.Duration);
        _muSleepAt = mode is "15" or "30" or "60" ? DateTime.UtcNow.AddMinutes(int.Parse(mode)) : DateTime.MaxValue;
        if (mode == "off") _muSleep?.Stop();
        else
        {
            if (_muSleep == null)
            {
                _muSleep = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(1) };
                _muSleep.Tick += (_, _) => MuSleepTick();
            }
            _muSleep.Start();
        }
        MuSheetRefresh();
        MuSourceFlash(mode == "off" ? Loc.T("Won't pause") : mode == "song" ? Loc.T("Pauses after this song") : string.Format(Loc.T("Pauses in {0} min"), mode));
    }

    /// <summary>The time's up (or this song is ending): the music pauses, the timer goes off.</summary>
    void MuSleepTick()
    {
        bool due = _muSleepMode switch
        {
            "song" => _media.IsPlaying && (_media.Duration > TimeSpan.Zero && _media.Duration - _media.Position < TimeSpan.FromSeconds(1.3)
                || LyricsService.Key(_media.Title, _media.Artist, _media.Duration) != _muSleepSong && _muSleepSong.Length > 0),
            "off" => false,
            _ => DateTime.UtcNow >= _muSleepAt,
        };
        if (!due) return;
        _muSleep?.Stop();
        _muSleepMode = "off";
        if (_muSheet?.IsVisible == true) MuSheetRefresh();
        if (_media.IsPlaying) _ = _media.TogglePlayPauseAsync();
        AppLog.Write("music: paused by the sleep timer");
    }

    void MuSourceFlash(string said)
    {
        if (_muSource == null) return;
        _muSource.Text = "✓ " + said;
        After(1600, () => { if (_muSource.Text == "✓ " + said) MuSourceText(); });
    }

    /// <summary>A made-up song on the page, for pictures (the README): its names, a drawn cover, its words; the tick rests.</summary>
    void MuDemo()
    {
        if (_muPage == null) return;
        _muTick?.Stop();
        _muTitle.Text = _muBigTitle.Text = "Night Drive";
        _muArtist.Text = _muBigArtist.Text = "Lumen Coast";
        _muBigAlbum.Text = "Afterglow";
        _muBigAlbum.Visibility = Visibility.Visible;
        _muStageTitle.Text = "Night Drive · Lumen Coast";
        _muSource.Text = "Spotify";
        _muPlayGlyph.Text = "\uE769";
        _muPlay.IsEnabled = _muPrev.IsEnabled = _muNext.IsEnabled = true;
        _muShuffle.Visibility = _muRepeat.Visibility = Visibility.Visible;
        _muVolRow.Visibility = Visibility.Visible;
        _muVol.Value = 0.62;
        _muAt.Text = "1:24";
        _muLeftTime.Text = "-2:07";
        var accent = Color.FromRgb(0xFF, 0x8A, 0x5B);
        _muProgress.FillBrush = Frozen(accent);
        _muProgress.Glide(0.4, 0);
        _muProgress.Live = true;
        // the cover: a dusk sky, a low sun, a road to it
        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.DrawRectangle(new LinearGradientBrush(Color.FromRgb(0x2B, 0x14, 0x4F), Color.FromRgb(0xFF, 0x7A, 0x59), 90), null, new Rect(0, 0, 240, 240));
            dc.DrawEllipse(new RadialGradientBrush(Color.FromRgb(0xFF, 0xE0, 0x8A), Color.FromArgb(0, 0xFF, 0xB0, 0x60)), null, new Point(120, 150), 70, 70);
            dc.DrawEllipse(new SolidColorBrush(Color.FromRgb(0xFF, 0xD8, 0x7A)), null, new Point(120, 150), 34, 34);
            dc.DrawRectangle(new SolidColorBrush(Color.FromRgb(0x1A, 0x0C, 0x2E)), null, new Rect(0, 160, 240, 80));
            var road = new StreamGeometry();
            using (var g = road.Open()) { g.BeginFigure(new Point(108, 160), true, true); g.LineTo(new Point(132, 160), false, false); g.LineTo(new Point(220, 240), false, false); g.LineTo(new Point(20, 240), false, false); }
            dc.DrawGeometry(new SolidColorBrush(Color.FromRgb(0x2E, 0x1A, 0x44)), null, road);
            for (int i = 0; i < 5; i++) dc.DrawRectangle(new SolidColorBrush(Color.FromRgb(0xFF, 0xC8, 0x7A)), null, new Rect(118, 168 + i * 15 + i * i * 2, 4, 6 + i * 2));
        }
        var art = new System.Windows.Media.Imaging.RenderTargetBitmap(240, 240, 96, 96, PixelFormats.Pbgra32);
        art.Render(dv);
        art.Freeze();
        _muCover.Source = art;
        _muCoverHost.Child = _muCover;
        string[] words = { "Headlights on the empty road", "Radio hums a song we know", "City fading in the mirror", "Every mile it's getting clearer",
            "Hold the wheel and let it glow", "We were never moving slow", "Turn it up into the night", "Driving till the morning light" };
        var lines = words.Select((w, i) => new LyricsService.Line(TimeSpan.FromSeconds(i * 3), w)).ToList();
        _muLyrics = new LyricsService.Lyrics(lines, null, false);
        if (MuView != "cover") MuShowLyrics(_muLyrics);
        _muBigLine.Text = words[2];
    }

    /// <summary>The made-up song's moment, set again right before a picture (the real song's timing can't move it meanwhile).</summary>
    void MuDemoNow()
    {
        _muTick?.Stop();
        _muAt.Text = "1:24";
        _muLeftTime.Text = "-2:07";
        _muProgress.Glide(0.4, 0);
        _muTitle.Text = _muBigTitle.Text = "Night Drive";
        _muArtist.Text = _muBigArtist.Text = "Lumen Coast";
        _muSource.Text = "Spotify";
        var (dim, big) = MuSizes;
        for (int i = 0; i < _muLineEls.Count; i++)
        {
            var t = _muLineEls[i];
            var sc = (ScaleTransform)t.RenderTransform;
            sc.BeginAnimation(ScaleTransform.ScaleXProperty, null);
            sc.BeginAnimation(ScaleTransform.ScaleYProperty, null);
            t.BeginAnimation(OpacityProperty, null);
            sc.ScaleX = sc.ScaleY = i == 2 ? 1 : dim / big;
            t.Opacity = i == 2 ? 1 : i == 3 ? 0.55 : 0.34;
        }
        _muLine = 2;
        _muLines.BeginAnimation(OpacityProperty, null);
        _muLines.Opacity = 1;
        MuFollow(2, animate: false);
    }

    void MuNudge(int deltaMs)
    {
        if (_muKey.Length == 0) return;
        _muOffset = Math.Clamp(_muOffset + deltaMs, -10_000, 10_000);
        string key = _muKey;
        int keep = _muOffset;
        _ = Task.Run(() => LyricsService.SetOffset(key, keep));
        _muLine = -2;
        MusicTick();
        MuSheetRefresh();
    }

    void MuCopy(string text, string said)
    {
        if (text.Length == 0) return;
        try { Clipboard.SetText(text); } catch { return; }
        FeelSound(Sfx.Cue.Tap);
        MuSourceFlash(said);
    }
}
