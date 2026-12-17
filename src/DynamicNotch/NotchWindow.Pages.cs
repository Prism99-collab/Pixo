using System.Diagnostics;
using System.IO;
using System.Media;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using DynamicNotch.Controls;
using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

/// <summary>Swipeable pages: Home, Flow, Search, Calls, System, Tools, Terminal, Clipboard &amp; Files, Colors and Settings.</summary>
public partial class NotchWindow
{
    static readonly string[] PageNames = { "", "Hardware", "Tools", "Clipboard & Files", "Colors", "Settings", "Calls", "Flow", "Search", "Terminal", "Converter", "Weather", "AI usage", "Music", "Downloads", "Phone", "Toolbox" };
    /// <summary>The order pages come in by default, left to right (each keeps its own number: Calls is 6, shown fourth).</summary>
    static readonly int[] DefaultPageOrder = { 0, 13, 7, 8, 15, 6, 1, 12, 11, 2, 9, 10, 14, 16, 3, 4, 5 };
    int[]? _pageOrder;
    /// <summary>The order you chose in Preferences (Home always first; pages new since then take their usual place).</summary>
    int[] PageOrder => _pageOrder ??= MakePageOrder();
    readonly UIElement[] _pageEls = new UIElement[PageNames.Length];
    Border[] _pageHits = Array.Empty<Border>();
    /// <summary>Each page's slot in the strip: a fixed width, so a sleeping page (its content collapsed) keeps its place.</summary>
    readonly Border?[] _pageCells = new Border?[PageNames.Length];

    /// <summary>A page's own panel in the strip.</summary>
    UIElement PageElement(int page) => _pageEls[page];
    const double PageWidth = 440;

    // Match Home on ordinary pages. Wide grids use a second, tighter inset.
    // Neon has its own frame and keeps its cut-corner layout.
    static Thickness PageInset(double top, double bottom, bool dense = false)
    {
        double side = dense ? 16 : 22;
        return new Thickness(side, top, side, bottom);
    }

    void AlignPageGrids()
    {
        ToolsBody.Margin = _cyber ? new Thickness(14, 0, 14, 0) : PageInset(0, 0, dense: true);
        ClipboardBody.Margin = _cyber ? new Thickness(12, 0, 12, 4) : PageInset(0, 4, dense: true);
        SettingsBody.Margin = _cyber ? new Thickness(14, 0, 14, 3) : PageInset(0, 3, dense: true);
    }

    int _page;
    readonly List<Border> _dots = new();

    // swipe state
    bool _maybeSwipe, _swiping;
    double _swipeBase, _swipeVelocity, _lastMoveX, _lastMoveMs;
    Point _downPos;
    DateTime _lastWheelPage;

    // system page

    // timer
    TimeSpan _timerTotal = TimeSpan.FromMinutes(25), _timerLeft = TimeSpan.FromMinutes(25);
    // the stopwatch: the timer's third mode (it counts up, from when it started, less the pauses; laps on the way)
    bool _stopwatch;
    DateTime _swStart;
    TimeSpan _swElapsed;
    readonly List<TimeSpan> _laps = new();
    TimeSpan SwElapsed => _stopwatch && _timerRunning ? DateTime.UtcNow - _swStart : _swElapsed;
    /// <summary>What the timer shows: the time left (the stopwatch: the time so far).</summary>
    TimeSpan TimerShown
    {
        get
        {
            if (_stopwatch) return SwElapsed;
            var l = _timerRunning ? _timerEnd - DateTime.UtcNow : _timerLeft;
            return CountdownDisplay(l);
        }
    }
    DateTime _timerEnd;
    bool _timerRunning;
    readonly DispatcherTimer _timerTick = new() { Interval = TimeSpan.FromMilliseconds(500) };

    // tools
    DispatcherTimer? _sleepConfirm;
    QuickToggle? _sleepTile;

    // clipboard & files
    DateTime _ignoreClipboardUntil;
    bool _dragOut;
    Point _fileDown;

    readonly List<(ToggleButton Switch, Func<bool> Get)> _settingSwitches = new();

    void WirePages()
    {
        // the Calls page goes second; each page remembers its own panel
        // the XAML's pages: Home, Tools, Clipboard & Files, Colors, Settings (numbers 0, 2, 3, 4, 5)
        var made = PagesStrip.Children.Cast<UIElement>().ToList();
        int[] xamlPages = { 0, 2, 3, 4, 5 };
        for (int i = 0; i < made.Count && i < xamlPages.Length; i++) _pageEls[xamlPages[i]] = made[i];
        _pageEls[1] = BuildHardwarePage(); // the Hardware page (NotchWindow.Hardware), second
        PagesStrip.Children.Insert(1, _pageEls[1]);
        _pageEls[CallsPage] = BuildCallsPage();
        PagesStrip.Children.Insert(1, _pageEls[CallsPage]);
        _pageEls[WorkPage] = BuildWorkPage(); // NotchWindow.WorkPage
        PagesStrip.Children.Insert(1, _pageEls[WorkPage]);
        _pageEls[SearchPage] = BuildSearchPage(); // the search and the AI chat (NotchWindow.SearchPage), before Calls
        PagesStrip.Children.Insert(2, _pageEls[SearchPage]);
        _pageEls[TerminalPage] = BuildTerminalPage(); // the shell (NotchWindow.Terminal)
        _pageEls[ConverterPage] = BuildConverterPage(); // units and currencies (NotchWindow.Converter)
        _pageEls[WeatherPage] = BuildWeatherPage();     // the forecast (NotchWindow.Weather)
        _pageEls[AiUsagePage] = BuildAiUsagePage();     // your AI limits and what they cost (NotchWindow.AiUsage)
        _pageEls[MusicPage] = BuildMusicPage();         // the song and its lyrics (NotchWindow.Music), second in the order
        _pageEls[DownloadsPage] = BuildDownloadsPage(); // any link to a file (NotchWindow.Downloads)
        _pageEls[PhonePage] = BuildPhonePage(); // photos and files from your phone, over Wi-Fi (NotchWindow.PhoneLink)
        _pageEls[ToolboxPage] = BuildToolboxPage(); // a file in, the right change out, all on this PC (NotchWindow.Toolbox)
        foreach (int p in new[] { TerminalPage, ConverterPage, WeatherPage, AiUsagePage, MusicPage, DownloadsPage, PhonePage, ToolboxPage }) PagesStrip.Children.Add(_pageEls[p]);
        // every page in a slot of its own width: out of view, its content sleeps (no layout, nothing drawn), the slot holds
        // its place in the strip (thirteen pages laid out on every pass made the first opening and big layouts slow)
        for (int p = 0; p < _pageEls.Length; p++)
        {
            if (_pageEls[p] is not FrameworkElement el) continue;
            int at = PagesStrip.Children.IndexOf(el);
            if (at >= 0) PagesStrip.Children.RemoveAt(at);
            var cell = new Border { Width = PageWidth, Height = 216, Child = el };
            _pageCells[p] = cell;
            PagesStrip.Children.Insert(Math.Max(0, Math.Min(at, PagesStrip.Children.Count)), cell);
        }

        // the page bar: one small icon per page (in the order they come); a lit capsule glides to the page
        // you're on, and resting the pointer on an icon floats its name above it
        var hits = new Border[PageNames.Length];
        for (int i = 0; i < PageNames.Length; i++)
        {
            int idx = i;
            var glyph = Glyph(PageGlyphs[i], 11, Brushes.White);
            glyph.HorizontalAlignment = HorizontalAlignment.Center;
            glyph.VerticalAlignment = VerticalAlignment.Center;
            var icon = new Border { Width = 28, Height = 18, Background = Brushes.Transparent, Child = glyph, Opacity = 0.5 };
            var hit = new Border { Background = Brushes.Transparent, Padding = new Thickness(0), Child = icon, Cursor = Cursors.Hand };
            hit.MouseLeftButtonUp += (_, e) => { GoToPage(idx); e.Handled = true; };
            hit.MouseRightButtonUp += (_, e) =>
            {
                if (_cyber) return;
                e.Handled = true;
                ShowPagePicker(true);
            };
            hit.MouseEnter += (_, _) => PageBarHover(idx, true);
            hit.MouseLeave += (_, _) => PageBarHover(idx, false);
            _dots.Add(icon);
            hits[i] = hit;
        }
        _pageHits = hits;
        OrderPages(); // the strip and the bar in your order
        // each page draws only inside itself: a glow, a side rail or a row arriving can never bleed onto the
        // page next to it while the strip slides (or after it settles)
        foreach (var el in PagesStrip.Children.OfType<FrameworkElement>()) el.ClipToBounds = true;
        // Home: a small round button on the left of the dots, on every page but Home
        if (Dots.Parent is Grid bottom)
        {
            var catcher = new Border { Background = Brushes.Transparent };
            Grid.SetRow(catcher, Grid.GetRow(Dots));
            bottom.Children.Insert(0, catcher); // under the bar: the wheel between two icons still turns the page
            Dots.Background = Brushes.Transparent;
            // the capsule sits under the icons (Home has its own icon in the bar now: no separate Home button)
            _barPlate = new Border { CornerRadius = new CornerRadius(8), BorderThickness = new Thickness(1), RenderTransformOrigin = new Point(0.5, 0.5) };
            _barLit = new Border
            {
                Width = 26, Height = 17, Child = _barPlate,
                HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center, Margin = Dots.Margin,
                IsHitTestVisible = false, RenderTransform = new TransformGroup { Children = { _barScale, _barShift } }, Opacity = 0,
            };
            Grid.SetRow(_barLit, Grid.GetRow(Dots));
            bottom.Children.Insert(bottom.Children.IndexOf(Dots), _barLit);
            // the name that floats above an icon you rest on (over the page's bottom edge, never in the way of a click)
            _barTagText = new TextBlock { FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White };
            _barTag = new Border
            {
                Padding = new Thickness(8, 2, 8, 3), CornerRadius = new CornerRadius(7), BorderThickness = new Thickness(1), Child = _barTagText,
                HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 2),
                IsHitTestVisible = false, Opacity = 0, RenderTransform = new TranslateTransform(), Visibility = Visibility.Collapsed,
            };
            Grid.SetRow(_barTag, 1);
            Panel.SetZIndex(_barTag, 30);
            bottom.Children.Add(_barTag);
            // the capsule finds its place again whenever the bar changes width (a page switched off) or comes into view
            Dots.SizeChanged += (_, _) => PlaceBarLit(animate: false);
            WireBarScrub();
            PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape && _pagePicker != null) { ClosePagePicker(); e.Handled = true; } };
            Dots.IsVisibleChanged += (_, _) => { if (Dots.IsVisible) PlaceBarLit(animate: false); else PageBarHover(-1, false); };
        }
        UpdateDots(animate: false);
        ApplyPageVisibility(); // pages switched off in Preferences

        // dragging with the mouse
        Pager.PreviewMouseLeftButtonDown += OnPagerDown;
        Pager.PreviewMouseMove += OnPagerMove;
        Pager.PreviewMouseLeftButtonUp += OnPagerUp;
        Pager.LostMouseCapture += (_, e) => { if (_swiping && ReferenceEquals(e.OriginalSource, Pager)) EndSwipe(0, 0); }; // (a button losing its capture to the strip bubbles here too: not the end)
        // Shift+wheel anywhere, or plain wheel over the status line / dots
        Expanded.PreviewMouseWheel += OnExpandedWheel;


        // tools
        _timerTick.Tick += (_, _) => TimerTick();
        foreach (var chip in TimerChips.Children.OfType<Button>())
            chip.Click += (_, _) => { FeelSound(Services.Sfx.Cue.Tap); _ringLit = true; SetTimer(TimeSpan.FromMinutes(int.Parse(chip.Tag.ToString()!))); };
        TimerStart.Click += (_, _) => ToggleTimer();
        TimerReset.Click += (_, _) => ResetTimer();
        FocusTab.Click += (_, _) => SetTimerMode(breakTime: false);
        BreakTab.Click += (_, _) => SetTimerMode(breakTime: true);
        StopTab.Click += (_, _) => SetStopwatchMode();
        TimerFace.MouseLeftButtonUp += (_, e) => { ToggleTimer(); e.Handled = true; };
        TimerFace.MouseWheel += (_, e) => { e.Handled = true; foreach (int step in _timerWheel.Notches(e.Delta)) NudgeTimer(step); }; // one minute per notch (a touchpad's many small turns add up)
        // the lengths and rounds from Settings → Pages (25 min, 4 rounds unless changed)
        SetTimerChips(breakTime: false);
        _timerTotal = _timerLeft = TimeSpan.FromMinutes(TimerMinutesFor(breakTime: false));
        _timerKey = TimerKey();
        SyncRoundDots();
        foreach (var tile in ActionsGrid.Children.OfType<QuickToggle>())
        {
            tile.Click += (_, _) => RunAction((string)tile.Tag, tile);
            tile.MouseRightButtonUp += (_, e) =>
            {
                // a second, related action on right-click
                switch ((string)tile.Tag)
                {
                    case "clipboard": e.Handled = true; GoToPage(3); break;
                    case "explorer": e.Handled = true; if (_files.DownloadsDir != null) Launch(_files.DownloadsDir); break;
                    case "pick": e.Handled = true; RunAction("terminal", tile); break; // (right-click: Windows Terminal, as the tile here used to be)
                }
            };
        }
        UpdateTimerUi();

        // clipboard & files
        ClipClear.Click += (_, _) => ClearClips(); // pinned items stay
        OpenDownloads.Click += (_, _) => { if (_files.DownloadsDir != null) Launch(_files.DownloadsDir); };

        BuildSettings();
    }

    // ───────────────────────────── paging ─────────────────────────────

    /// <param name="velocity">Finger speed in px/s; the page keeps that momentum as it settles.</param>
    void GoToPage(int page, double velocity = 0, bool instant = false)
    {
        ClosePagePicker();
        page = Math.Clamp(page, 0, PageNames.Length - 1);
        bool silent = instant;
        if (!SystemParameters.ClientAreaAnimation) instant = true;
        BusyWith($"page {_page} to {page}: leaving");
        if (PageHidden(page)) page = PageHidden(_page) ? 0 : _page; // switched off in Preferences
        bool changed = page != _page;
        int from = _page;
        int dir = PagePos(page) > PagePos(_page) ? 1 : -1;
        if (changed) HideTip();
        if (changed && _page == 2) { CancelSleepConfirm(); CloseStrainLog(); }
        // Refresh of the destination can wait until scrolling settles. Stop the old
        // page immediately, including on a fast round trip to the very same page.
        if (changed && _page == 1) HardwareHidden();
        if (changed && _page == MusicPage) MusicHidden();
        if (changed && _page == AiUsagePage) _aiuTimer.Stop();
        if (changed && _page == 0) MicLive(false);
        if (changed && _page == PhonePage) PhBreathe(false);
        if (changed && _page == SearchPage) FlushNote(); // a note being written is saved as you leave
        if (changed && (_page == WorkPage || _page == 5 || _page == SearchPage || _page == TerminalPage || _page == ConverterPage || _page == WeatherPage || _page == DownloadsPage)) EndWorkTyping(giveBack: true); // the Work page's, Settings' or a note's box had the keyboard
        if (changed && _page == CallsPage && _call != null) _leftCallsPage = true; // you moved on: the next opening stays where you are
        if (_swiping) StopDrag();
        int token = ++_fadeToken; // even an instant jump supersedes queued work
        ProxyEnd(); // a page borrowed for the last move goes home first (nothing on screen changes)
        // passing through (sliding over the bar, a fast wheel): only the page you stop on gets its refresh
        var nowAt = DateTime.UtcNow;
        bool quick = changed && !instant && (_scrubbing || (nowAt - _lastPageAt).TotalMilliseconds < 200);
        if (changed) { _lastPageAt = nowAt; _lastPageDir = dir; }
        _page = page;
        if (changed && !instant && !quick && _opal != null && PrismMotion) _opal.Flash(reverse: dir < 0);
        HeaderPage(); // the quick buttons fold or open, the page's name refits
        // A full page must stop at the viewport edge, even on a high-velocity release.
        _pageX.Configure(MinimalOn ? 0.28 : 0.25, 1.0);
        _pageX.Active = true;
        int passing = PageAtPos(Math.Clamp(PagePos(page) - dir, 0, VisiblePageCount - 1));
        // fading in place (a click, a key, the wheel) only the page you go to is seen: the one beside it stays asleep
        // (waking it laid out and drew a whole page nobody saw, in the first frame of the move)
        bool fadeInPlace = !instant && changed && !_swipeLanding && !_scrubbing && !_settings.PageSlide;
        // a page more than one away (a click three icons along) slides in from right beside the page you're on, a
        // single page's trip (the pages between are asleep: they'd pass as empty space). It used to jump half a page
        // short and flash the strip in, a flicker.
        bool farSlide = !instant && changed && !_swipeLanding && (_scrubbing || _settings.PageSlide) && Math.Abs(PagePos(page) + PagesShift.X / PageWidth) > 1.4;
        if (instant || fadeInPlace || farSlide || _swipeLanding) PageAwake(page); else PageAwake(page, passing);
        // On repeat visits, defer the expensive Flow rebuild until landing. Other direct picks refresh
        // out of view, and the move starts once the page is laid out. It arrives complete and moves as one piece:
        // nothing in it redraws or slides into place once it has landed (the refresh used to wait for the landing,
        // then redrew the page in view: it changed shape a moment after it stopped)
        bool readyFirst = !instant && changed && !_swipeLanding && !_scrubbing
            && (!_pagesShownOnce.Contains(page) || (!quick && page != WorkPage));
        if (readyFirst)
        {
            _pageShowSoon.Stop();
            _showAfterMove = -1;
            _lateShow = true; // (no entrance of its own: the page arrives whole)
            var prep = System.Diagnostics.Stopwatch.StartNew();
            try { OnPageShown(page); } finally { _lateShow = false; }
            if (FrameLog != null && prep.ElapsedMilliseconds >= 12) Services.AppLog.Write($"page {PageNames[page]}: ready in {prep.ElapsedMilliseconds} ms");
        }
        // With a crossfade the pages never move. Keep live text on the same
        // pixel grid throughout, including at fractional Windows scaling.
        if (fadeInPlace) PageCache(false);
        else if (!instant && changed)
        {
            // A scrub may pass every tab before a single spring settles. Keep
            // bitmaps for the viewport and the two endpoints, not the trail.
            if (_pageCached.Count > 2) TrimPageCache(from, page);
            if (_swipeLanding) PageCache(true, page, from);
            else if (farSlide) PageCache(true, page);
            else PageCache(true, passing, page);
        }
        if (instant) { PageCache(false); _pageX.Snap(-PagePos(page) * PageWidth); PagesShift.X = _pageX.Value; PagesSleep(); }
        else if (fadeInPlace) FadeTo(page);
        else
        {
            void Slide()
            {
                ProxyEnd();
                _pageX.Value = PagesShift.X;
                _pageX.Target = -PagePos(page) * PageWidth;
                if (farSlide)
                {
                    // the far page is lent to the slot beside the one in view, and the strip goes just there
                    double at = -PagesShift.X / PageWidth;
                    int to = PagePos(page), next = (int)Math.Round(at) + Math.Sign(to - at);
                    if (next != to && ProxyLend(page, next, fade: false)) _pageX.Target = -next * PageWidth;
                }
                // Near the end of a drag a large flick can carry even a critically
                // damped spring past its target. Limit the forward speed by distance.
                double remaining = _pageX.Target - _pageX.Value;
                double limit = Math.Min(5000, Math.Abs(remaining) * 20);
                _pageX.Velocity = Math.Clamp(velocity, -limit, limit);
                StartAnimating();
            }
            // ready first: the slide starts on the next frame, once the page is laid out, so its first frames aren't
            // spent drawing it (the motion would start late and jump)
            if (readyFirst) Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Loaded, () => { if (token == _fadeToken && _page == page) Slide(); });
            else Slide();
        }
        var sw = FrameLog != null ? System.Diagnostics.Stopwatch.StartNew() : null;
        BusyWith($"page {page}: the bar");
        UpdateDots(animate: !instant);
        double tDots = sw?.Elapsed.TotalMilliseconds ?? 0;
        if (changed && !readyFirst)
        {
            if (!_swipeLanding && (quick || fadeInPlace)) ShowPageSoon();
            else
            {
                _pageShowSoonTimer?.Stop();
                ShowPageNowOrLanded(page);
            }
        }
        double tShown = sw?.Elapsed.TotalMilliseconds ?? 0;
        BusyWith($"page {page}: arriving");
        // (no rows trailing in one after another any more: the page moves as one piece, nothing in it shifts)
        if (sw != null) Services.AppLog.Write($"page {page}: dots {tDots:0.0} ms, shown {tShown - tDots:0.0} ms, arrive {sw.Elapsed.TotalMilliseconds - tShown:0.0} ms");
        // the same light tick as the Work page's side bar, for every page; passing through, a softer one whose pitch
        // climbs with the page (it never piles up)
        BusyWith($"page {page}: its sound");
        if (changed && !silent) { if (quick) ScrollSound(PagePos(page) / Math.Max(1.0, PageNames.Length - 1)); else FeelSound(Services.Sfx.Cue.Tap); }
        if (page != 0) { ShowDevices(false); CloseRadioSheet(); }
        if (page != CallsPage) CloseCallSheet(instant: true); // its Esc hook goes with it (it would take Esc on any page)
        BusyWith("");
    }

    int[] MakePageOrder()
    {
        var known = DefaultPageOrder.Where(p => p < PageNames.Length).ToList();
        var mine = _settings.PageOrder.Where(p => p != 0 && known.Contains(p)).Distinct().ToList();
        var order = new List<int> { 0 };
        order.AddRange(mine);
        // a page you haven't placed (new since you chose): right after the page it follows by default
        foreach (int p in known.Where(p => p != 0 && !mine.Contains(p)))
        {
            int before = known[known.IndexOf(p) - 1];
            int at = order.IndexOf(before);
            order.Insert(at < 0 ? order.Count : at + 1, p);
        }
        return order.ToArray();
    }

    /// <summary>The strip's pages and the bar's icons, in <see cref="PageOrder"/>; the current page stays in view.</summary>
    void OrderPages()
    {
        ResetPageMotion();
        _pageOrder = null;
        var els = PageOrder.Select(p => (UIElement?)_pageCells[p] ?? _pageEls[p]).Where(e => e != null).ToList();
        foreach (var e in els) PagesStrip.Children.Remove(e);
        foreach (var e in els) PagesStrip.Children.Add(e);
        if (_pageHits.Length > 0)
        {
            Dots.Children.Clear();
            foreach (int i in PageOrder) if (i < _pageHits.Length && _pageHits[i] != null) Dots.Children.Add(_pageHits[i]);
        }
        _pageX.Snap(-PagePos(_page) * PageWidth);
        PagesShift.X = _pageX.Value;
        PlaceBarLit(animate: false);
    }

    int _fadeToken;

    // ───────────── a page lent to another slot for one move ─────────────

    Border? _proxy;                 // the page's slot, drawn over another slot for now
    TranslateTransform? _proxyT;    // how far it's moved
    UIElement? _proxyHid;           // what that other slot held (hidden meanwhile)
    bool _proxySlide;               // lent for a slide (it goes home when the strip settles), else for a fade

    /// <summary>
    /// Lends page's slot to the slot at position pos: drawn there, live, for one move; what was there is hidden (or, for
    /// a fade, fades out under it). <see cref="ProxyEnd"/> gives it back.
    /// </summary>
    bool ProxyLend(int page, int pos, bool fade)
    {
        if (page < 0 || page >= _pageCells.Length || _pageCells[page] is not { } cell || pos < 0 || pos >= VisiblePageCount) return false;
        _proxy = cell;
        _proxyT = new TranslateTransform((pos - PagePos(page)) * PageWidth, 0);
        cell.RenderTransform = _proxyT;
        _proxySlide = !fade;
        int there = PageAtPos(pos);
        _proxyHid = there != page && there >= 0 && there < _pageCells.Length ? _pageCells[there] : null;
        // Opacity alone doesn't remove the departing page from WPF hit testing.
        if (_proxyHid != null)
        {
            _proxyHid.IsHitTestVisible = false;
            if (!fade) { _proxyHid.BeginAnimation(OpacityProperty, null); _proxyHid.Opacity = 0; }
        }
        return true;
    }

    /// <summary>The lent page goes back to its own slot and the strip shifts by the same amount: nothing on screen moves.</summary>
    void ProxyEnd()
    {
        if (_proxy == null || _proxyT == null) return;
        double dx = _proxyT.X;
        _proxySlide = false;
        _proxy.RenderTransform = null;
        _proxy.BeginAnimation(OpacityProperty, null);
        _proxy.Opacity = 1;
        if (_proxyHid != null)
        {
            _proxyHid.ClearValue(IsHitTestVisibleProperty);
            _proxyHid.BeginAnimation(OpacityProperty, null);
            _proxyHid.Opacity = 1;
        }
        PagesShift.X += dx;
        _pageX.Value += dx;
        _pageX.Target += dx;
        _proxy = null; _proxyT = null; _proxyHid = null;
    }

    /// <summary>
    /// A page appears where you look: lent to the slot in view, it fades in over the page you leave (which fades out under
    /// it). Only opacity changes, including when navigation interrupts a previous fade.
    /// </summary>
    void FadeTo(int page)
    {
        ProxyEnd();
        int at = Math.Clamp((int)Math.Round(-PagesShift.X / PageWidth), 0, VisiblePageCount - 1);
        _pageX.Snap(-at * PageWidth);
        PagesShift.X = _pageX.Value;
        if (Eco || at == PagePos(page) || !ProxyLend(page, at, fade: true))
        {
            _pageX.Snap(-PagePos(page) * PageWidth); // light mode: it's simply there
            PagesShift.X = _pageX.Value;
            PageCache(false);
            PagesSleep();
            return;
        }
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        _proxy!.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(165)) { EasingFunction = ease });
        _proxyHid?.BeginAnimation(OpacityProperty, new DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(140)) { EasingFunction = ease });
        var lent = _proxy;
        int token = _fadeToken;
        After(175, () =>
        {
            if (token != _fadeToken || !ReferenceEquals(_proxy, lent)) return;
            ProxyEnd();
            PageCache(false);
            PagesSleep();
        });
    }

    // Pay the first WPF template/layout cost one page at a time, behind the closed
    // panel. Never activate a service, read the clipboard or open a port here.
    readonly Queue<int> _warmPages = new(new[] { MusicPage, 4, PhonePage, TerminalPage, ConverterPage, 5, 1, 2, CallsPage, WorkPage, DownloadsPage });
    int _warmAttempts;

    void WarmNextPage()
    {
        if (_warmPages.Count == 0 || !IsLoaded || _updateLifetime.IsCancellationRequested || ++_warmAttempts > 80) return;
        Dispatcher.InvokeAsync(() =>
        {
            if (IsBase(_mode) && !_animating && !_peek && !Unseen && !InGame && !SaveCpu &&
                IdleTime().TotalMilliseconds > 350 && _warmPages.TryDequeue(out int id))
            {
                if (!_pagesShownOnce.Contains(id) && _pageCells[id] != null &&
                    _pageEls[id] is FrameworkElement { Visibility: Visibility.Collapsed } el)
                    Safe("page warmup", () =>
                    {
                        if (id == MusicPage && _muBuiltFor == null) BuildMusic();
                        if (id == 4 && !_studioBuilt) OnColorsShown();
                        if (id == PhonePage && _phCard == null) PhRender();
                        el.Visibility = Visibility.Hidden;
                        try
                        {
                            el.Measure(new Size(PageWidth, 216));
                            el.Arrange(new Rect(0, 0, PageWidth, 216));
                        }
                        finally { el.Visibility = Visibility.Collapsed; }
                    });
            }
            if (_warmPages.Count > 0) After(SaveCpu || Unseen || InGame ? 15000 : 250, WarmNextPage);
        }, DispatcherPriority.ApplicationIdle);
    }

    /// <summary>Wakes pages about to be seen (their content laid out and drawn again).</summary>
    void PageAwake(params int[] pages)
    {
        foreach (int p in pages)
            if (p >= 0 && p < _pageEls.Length && _pageCells[p] != null && _pageEls[p] is { Visibility: not Visibility.Visible } el) el.Visibility = Visibility.Visible;
    }

    /// <summary>
    /// Settled on a page: every other one sleeps until it's next in view. Home never sleeps: it's the page you come
    /// back to most and the heaviest to lay out again (the music, the visualizer, the switches and sliders), and
    /// waking it on every return cost a frame or two of stutter.
    /// </summary>
    void PagesSleep()
    {
        if (_swiping) return;
        int first = Environment.GetEnvironmentVariable("DYNAMICNOTCH_HOMESLEEP") == "1" ? 0 : 1; // (=1: Home sleeps too, for measuring)
        for (int p = first; p < _pageEls.Length; p++)
            if (p != _page && _pageCells[p] != null && _pageEls[p] is { Visibility: Visibility.Visible } el) el.Visibility = Visibility.Collapsed;
    }

    readonly List<UIElement> _pageCached = new();

    /// <summary>
    /// While the strip slides, the pages that pass by are drawn once into a picture and moved as that picture: one
    /// draw per page instead of one per frame (the whole page, its text, its rows), so the slide keeps the screen's pace
    /// even while another app keeps the graphics card busy. Settled, they're drawn live again (crisp, live content).
    /// </summary>
    void PageCache(bool on, params int[] pages)
    {
        if (!on)
        {
            foreach (var el in _pageCached) el.CacheMode = null;
            _pageCached.Clear();
            return;
        }
        foreach (int p in pages)
        {
            if (p < 0 || p >= _pageEls.Length || _pageEls[p] is not { } el || _pageCached.Contains(el)) continue;
            el.CacheMode = new BitmapCache { SnapsToDevicePixels = false, EnableClearType = false, RenderAtScale = Math.Max(1, _scale * _k) };
            _pageCached.Add(el);
        }
    }

    void TrimPageCache(int from, int to)
    {
        double at = Math.Clamp(-PagesShift.X / PageWidth, 0, VisiblePageCount - 1);
        int left = PageAtPos((int)at), right = PageAtPos((int)Math.Ceiling(at));
        for (int i = _pageCached.Count - 1; i >= 0; --i)
        {
            var el = _pageCached[i];
            if (el == _pageEls[from] || el == _pageEls[to] || el == _pageEls[left] || el == _pageEls[right]) continue;
            el.CacheMode = null;
            _pageCached.RemoveAt(i);
        }
    }

    void UpdateDots(bool animate)
    {
        PageTitle.Text = HeaderName(_page);
        RenderSwitch();
        RenderDeviceRings();
        var lit = BarAccent();
        var litBrush = Frozen(lit);
        bool cy = _cyber;
        LayoutPageBar();
        // Neon: a touch tighter and higher (clear of the frame's step), cyan icons, the page on a slanted solid plate
        double cell = cy ? Math.Min(24, _dotW) : _dotW; // (many pages: narrower, see ApplyPageVisibility)
        var margin = new Thickness(0, 0, 0, cy ? 4 : 2);
        if (Dots.Margin != margin) Dots.Margin = margin;
        Brush idle = cy ? CyCyanBrush : Brushes.White, onIcon = cy ? litBrush : Brushes.White;
        var t = TimeSpan.FromMilliseconds(140);
        for (int i = 0; i < _dots.Count; i++)
        {
            bool on = i == _page;
            _dots[i].Width = cell;
            if (!cy) System.Windows.Automation.AutomationProperties.SetName(_pageHits[i],PageLabel(i));
            _dots[i].Height = cy ? 18 : 20;
            if (_dots[i].Child is TextBlock g)
            {
                g.Foreground = on ? onIcon : idle;
                g.FontSize = cy || cell < 25 ? 11 : 13;
                if ((cy || on) && g.RenderTransform is TranslateTransform) g.RenderTransform = Transform.Identity;
            }
            double o = on ? 1 : _barHover == i ? BarHot : BarRest;
            if (animate && !Eco && Math.Abs(_dots[i].Opacity - o) > 0.01)
                _dots[i].BeginAnimation(OpacityProperty, new DoubleAnimation(o, t));
            else if (!animate || Eco || _dots[i].HasAnimatedProperties)
            {
                _dots[i].BeginAnimation(OpacityProperty, null);
                _dots[i].Opacity = o;
            }
        }
        if (_barLit != null && _barPlate != null)
        {
            _barLit.Width = BarCap;
            _barLit.Height = cy ? 16 : 19;
            _barLit.Margin = margin;
            bool white = lit == Colors.White;
            _barPlate.Background = Frozen(A(lit, (byte)(cy ? 0x26 : white ? 0x32 : 0x70)));
            _barPlate.BorderBrush = Frozen(A(lit, (byte)(white ? 0x58 : 0xCC)));
            _barPlate.BorderThickness = new Thickness(1);
            _barPlate.CornerRadius = new CornerRadius(cy ? 0 : 8.5);
            if (_opal != null && CustomAccent == null)
            {
                _barPlate.Background = Controls.PrismArt.Tile;
                _barPlate.BorderBrush = Controls.PrismArt.Edge;
            }
            _barPlate.RenderTransform = cy ? new SkewTransform(-18, 0) : null;
        }
        if (_barTag != null)
        {
            _barTag.Background = Frozen(cy ? Color.FromArgb(0xF6, CyNight.R, CyNight.G, CyNight.B) : Color.FromArgb(0xF4, 0x1C, 0x1C, 0x20));
            _barTag.BorderBrush = cy ? Frozen(A(lit, 0xB0)) : Frozen(Color.FromArgb(0x2A, 0xFF, 0xFF, 0xFF));
            _barTag.CornerRadius = new CornerRadius(cy ? 0 : 7);
            _barTagText.Foreground = cy ? litBrush : Brushes.White;
            _barTagText.FontStretch = cy ? FontStretches.SemiCondensed : FontStretches.Normal;
        }
        PlaceBarLit(animate);
    }

    // ───────────── the page bar ─────────────

    /// <summary>One icon per page, by page number (Home, System, Tools, Clipboard &amp; Files, Colors, Settings, Calls, Work).</summary>
    static readonly string[] PageGlyphs = { "\uE80F", "\uE7F4", "\uE90F", "\uE8C8", "\uE790", "\uE713", "\uE717", "\uE821", "\uE721", "\uE756", "\uE8AB", "\uE706", "\uE9D9", "\uE8D6", "\uE896", "\uE8EA", "\uEC7A" };

    Border? _barLit, _barPlate, _barTag;
    readonly ScaleTransform _barScale = new();
    readonly TranslateTransform _barShift = new();
    double _barL, _barW, _fromL, _fromR, _toL, _toR;

    /// <summary>Drives the capsule's move (0 → 1): a short glide with a bounded stretch.</summary>
    static readonly DependencyProperty BarTProperty = DependencyProperty.Register("BarT", typeof(double), typeof(NotchWindow),
        new PropertyMetadata(0.0, (d, e) => ((NotchWindow)d).BarStep((double)e.NewValue)));

    double _dotW = 28; // each page icon's width (NotchWindow.Prefs.ApplyPageVisibility)
    double BarCap => Math.Min(_cyber ? 22 : 31, _dotW - 2);

    /// <summary>The capsule's left and right edge when it sits on a page's icon (in the panel's space).</summary>
    (double L, double R)? BarSpanOf(int page)
    {
        if (page < 0 || page >= _dots.Count || _dots[page].Parent is not FrameworkElement hit || Dots.Parent is not Grid bottom) return null;
        if (!_cyber && !hit.IsVisible && _browsePages != null) hit = _browsePages;
        if (hit.ActualWidth <= 0 || !hit.IsVisible) return null;
        double l = hit.TranslatePoint(new Point((hit.ActualWidth - BarCap) / 2, 0), bottom).X;
        return (l, l + BarCap);
    }

    void SetBar(double l, double w)
    {
        if (_barLit == null) return;
        _barL = l; _barW = w;
        _barShift.X = l;
        _barScale.ScaleX = w / _barLit.Width; // render only, no measure/arrange per frame
    }

    void BarStep(double p)
    {
        double t = 1 - Math.Pow(1 - Math.Clamp(p, 0, 1), 3);
        double left = _fromL + (_toL - _fromL) * t;
        double right = _fromR + (_toR - _fromR) * t;
        // Even across the full strip the highlight stays local to one icon.
        double extra = 4 * t * (1 - t) * Math.Min(4, Math.Abs(_toL - _fromL) * .18);
        SetBar(left - extra / 2, right - left + extra);
    }

    void BarFollow(double f)
    {
        if (_barLit == null || Eco) return;
        int n = VisiblePageCount;
        f = Math.Clamp(f, 0, Math.Max(0, n - 1));
        int a = (int)f, b = Math.Min(a + 1, n - 1);
        if (BarSpanOf(PageAtPos(a)) is not { } sa || BarSpanOf(PageAtPos(b)) is not { } sb) return;
        double t = f - a, extra = 16 * t * (1 - t);
        SetBar(sa.L + (sb.L - sa.L) * t - extra / 2, BarCap + extra);
    }

    double BarRest => _cyber ? 0.83 : 0.69;
    double BarHot => _cyber ? 1 : 0.9;
    TextBlock _barTagText = new();
    int _barHover = -1;

    Color BarAccent() => _cyber && CustomAccent == null ? CyYellow : _accent;

    /// <summary>The lit capsule glides under the page you're on (a soft spring; instant on Eco or before the bar is laid out).</summary>
    void PlaceBarLit(bool animate)
    {
        if (_barLit == null || _launcherOpen || !Dots.IsVisible || BarSpanOf(_page) is not { } to) return; // not laid out yet: SizeChanged brings it back
        bool first = _barLit.Opacity < 0.01;
        if (animate && !Eco && !first && (Math.Abs(to.L - _barL) > 0.5 || Math.Abs(to.R - (_barL + _barW)) > 0.5))
        {
            _fromL = _barL; _fromR = _barL + _barW; _toL = to.L; _toR = to.R;
            BeginAnimation(BarTProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(260)));
        }
        else { BeginAnimation(BarTProperty, null); SetBar(to.L, BarCap); }
        if (first) _barLit.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(Eco ? 1 : 180)));
    }

    DateTime _lastPageAt;
    int _lastPageDir = 1;
    readonly WheelGesture _timerWheel = new(), _hWheelGesture = new();
    System.Windows.Threading.DispatcherTimer? _pageShowSoonTimer;
    System.Windows.Threading.DispatcherTimer _pageShowSoon => _pageShowSoonTimer ??= MakePageShowSoon();

    System.Windows.Threading.DispatcherTimer MakePageShowSoon()
    {
        var t = new System.Windows.Threading.DispatcherTimer(System.Windows.Threading.DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(180) };
        t.Tick += (_, _) =>
        {
            t.Stop();
            if (_scrubbing || _swiping) { t.Start(); return; }
            if (_animating || _settings.PageSlide) { ShowPageNowOrLanded(_page); return; }
            // fading: the fade is over by now; the page is brought up to date in place, without an entrance
            _showAfterMove = -1;
            _lateShow = _pagesShownOnce.Contains(_page);
            try { OnPageShown(_page); } finally { _lateShow = false; }
        };
        return t;
    }

    /// <summary>The page's refresh once you stop on it (not for each page passed on the way).</summary>
    void ShowPageSoon() { _pageShowSoon.Stop(); _pageShowSoon.Start(); }

    // A page's refresh (its list read again, its tab drawn anew: up to 70 ms for Flow) ran in the first frame of the
    // move, so the page started late and landed with a stutter. While the strip moves the page shows what it had, and
    // the refresh runs once it has landed. A page's first showing still runs at once (it must not arrive empty).
    int _showAfterMove = -1;
    bool _lateShow; // (the refresh runs after landing: the page's own entrance has already played, none again)
    readonly HashSet<int> _pagesShownOnce = new();

    void ShowPageNowOrLanded(int page)
    {
        if (!_animating || !_pagesShownOnce.Contains(page)) { _showAfterMove = -1; OnPageShown(page); return; }
        _showAfterMove = page;
    }

    /// <summary>The motion has settled: the page you landed on gets its refresh.</summary>
    void ShowLandedPage()
    {
        if (_showAfterMove < 0 || _pageShowSoonTimer?.IsEnabled == true) return;
        int page = _showAfterMove;
        _showAfterMove = -1;
        if (page != _page) return;
        _lateShow = true;
        try { OnPageShown(page); } finally { _lateShow = false; }
    }

    // ───────────── hold and slide ─────────────

    bool _scrubDown, _scrubbing;
    Point _scrubFrom;
    DateTime _scrubDownAt;

    /// <summary>
    /// Press on the bar and slide (or hold a moment, then slide): the pages follow the pointer icon by icon, each with a
    /// tick, its name floating above. Let go and you're on that page. A plain click still opens one.
    /// </summary>
    void WireBarScrub()
    {
        // every press starts clean: a release outside the notch (never seen) can't leave a drag or a scrub armed
        // with an old starting point (the controls below set their own again as the press reaches them)
        AddHandler(PreviewMouseLeftButtonDownEvent, new MouseButtonEventHandler((_, _) => { if (Mouse.Captured == null) { _scrubDown = false; _maybeSwipe = false; _cardDrag = false; } }), true);
        Dots.PreviewMouseLeftButtonDown += (_, e) => { if (_browsePages?.IsMouseOver == true) return; _scrubDown = true; _scrubbing = false; _scrubFrom = e.GetPosition(Dots); _scrubDownAt = DateTime.UtcNow; };
        Dots.PreviewMouseMove += (_, e) =>
        {
            if (!_scrubDown) return;
            if (e.LeftButton != MouseButtonState.Pressed) { EndScrub(); return; }
            var at = e.GetPosition(Dots);
            if (!_scrubbing)
            {
                bool held = (DateTime.UtcNow - _scrubDownAt).TotalMilliseconds > 220;
                if (Math.Abs(at.X - _scrubFrom.X) < 6 && !held) return;
                if (!Dots.CaptureMouse()) { EndScrub(); return; }
                _scrubbing = true;
            }
            if (PageAtBarX(at.X) is int page && page != _page)
            {
                GoToPage(page);
                PageBarHover(page, true);
            }
        };
        Dots.PreviewMouseLeftButtonUp += (_, e) => { if (_scrubbing) e.Handled = true; EndScrub(); };
        Dots.LostMouseCapture += (_, _) => { if (_scrubbing) EndScrub(); };
    }

    void EndScrub()
    {
        bool was = _scrubbing;
        _scrubDown = _scrubbing = false;
        if (Dots.IsMouseCaptured) Dots.ReleaseMouseCapture();
        if (was) PageBarHover(-1, false);
    }

    /// <summary>The page whose icon is nearest to this point along the bar (only icons that show).</summary>
    int? PageAtBarX(double x)
    {
        int? best = null; double bestD = double.MaxValue;
        for (int i = 0; i < _dots.Count; i++)
        {
            if (_dots[i].Parent is not FrameworkElement hit || !hit.IsVisible || hit.ActualWidth <= 0) continue;
            double cx = hit.TranslatePoint(new Point(hit.ActualWidth / 2, 0), Dots).X;
            double d = Math.Abs(cx - x);
            if (d < bestD) { bestD = d; best = i; }
        }
        return best;
    }

    /// <summary>Resting on an icon: it brightens and its name floats up above it (gliding along to the next one).</summary>
    void PageBarHover(int page, bool on)
    {
        int was = _barHover;
        if (on) _barHover = page; else if (page == _barHover || page < 0) _barHover = -1; else return;
        var fade = TimeSpan.FromMilliseconds(Eco ? 1 : 140);
        foreach (int i in new[] { was, _barHover })
            if (i >= 0 && i < _dots.Count && i != _page)
            {
                _dots[i].BeginAnimation(OpacityProperty, new DoubleAnimation(i == _barHover ? BarHot : BarRest, fade));
                if (!_cyber && !ReduceMotion && _dots[i].Child is TextBlock glyph)
                {
                    var rise = glyph.RenderTransform as TranslateTransform;
                    if (rise == null || rise.IsFrozen) glyph.RenderTransform = rise = new TranslateTransform();
                    rise.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(i == _barHover ? -1.5 : 0, fade)
                        { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
                }
            }
        if (_barTag == null) return;
        var tag = _barTag;
        var tt = (TranslateTransform)tag.RenderTransform;
        if (_barHover < 0 || Dots.Parent is not Grid bottom || _dots[_barHover].Parent is not FrameworkElement hit || hit.ActualWidth <= 0)
        {
            var off = new DoubleAnimation(0, TimeSpan.FromMilliseconds(Eco ? 1 : 110));
            off.Completed += (_, _) => { if (_barHover < 0) tag.Visibility = Visibility.Collapsed; };
            tag.BeginAnimation(OpacityProperty, off);
            return;
        }
        _barTagText.Text = Loc.T(_barHover == 0 ? "Home" : PageNames[_barHover]);
        tag.Visibility = Visibility.Visible;
        tag.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double w = tag.DesiredSize.Width;
        double x = hit.TranslatePoint(new Point(hit.ActualWidth / 2, 0), bottom).X - w / 2;
        x = Math.Max(8, Math.Min(bottom.ActualWidth - w - 8, x));
        bool shown = tag.Opacity > 0.05 && was >= 0;
        if (shown && !Eco)
            tt.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(x, TimeSpan.FromMilliseconds(200)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        else
        {
            tt.BeginAnimation(TranslateTransform.XProperty, null); tt.X = x;
            if (Eco) { tt.BeginAnimation(TranslateTransform.YProperty, null); tt.Y = 0; }
            else tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(3, 0, TimeSpan.FromMilliseconds(170)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }
        tag.BeginAnimation(OpacityProperty, new DoubleAnimation(1, fade));
    }

    void OnPageShown(int page)
    {
        if (_mode != Mode.Expanded) return;
        _pagesShownOnce.Add(page);
        BusyWith($"page {page} shown: neon"); CyberPage();
        BusyWith($"page {page} shown: vitals"); if (page == 1) OnHardwareShown(); else HardwareHidden(); // (no sound of its own: the page tick is enough)
        BusyWith($"page {page} shown: call card"); UpdateCallUi(); // the call card's voice bars run only on Home
        BusyWith($"page {page} shown: clock"); if (page == 0) RefreshClockAndProgress();
        WaveLife();
        BusyWith($"page {page} shown: mic light"); MicLive(page == 0);
        BusyWith($"page {page} shown: its content");
        if (page == 2) UpdateTimerUi();
        if (page != 3) ++_recentRender;
        if (page == 3) { RenderClipboard(); _shelfTab = _shelf.Count > 0; RenderShelfOrRecent(); } // the shelf first when something is kept
        if (page == 4) OnColorsShown();
        if (page == 5) { SyncSettingsPage(); SyncSmartPage(); }
        if (page == CallsPage) OnCallsShown();
        if (page == WorkPage) OnWorkShown();
        if (page == SearchPage) OnSearchPageShown();
        if (page == TerminalPage) OnTerminalShown();
        if (page == ConverterPage) OnConverterShown();
        if (page == WeatherPage) OnWeatherShown();
        if (page == AiUsagePage) OnAiUsageShown();
        if (page == MusicPage) OnMusicShown(); else MusicHidden();
        if (page == DownloadsPage) OnDownloadsShown();
        if (page == PhonePage) OnPhoneShown();
        if (page == ToolboxPage) OnToolboxShown();
        BusyWith(""); // done: a later freeze isn't this page's (the log names what was really running)
    }

    void OnPagerDown(object sender, MouseButtonEventArgs e)
    {
        var from = e.OriginalSource as DependencyObject;
        if (FindParent<PillSlider>(from) != null || FindParent<ColorWheel>(from) != null || FindParent<System.Windows.Controls.Primitives.TextBoxBase>(from) != null) { _maybeSwipe = false; return; }
        _maybeSwipe = true;
        _downPos = e.GetPosition(Pager);
    }

    void OnPagerMove(object sender, MouseEventArgs e)
    {
        if (!_maybeSwipe || _dragOut) return;
        if (e.LeftButton != MouseButtonState.Pressed)
        {
            _maybeSwipe = false;
            if (_swiping) EndSwipe(0, 0);
            return;
        }
        var p = e.GetPosition(Pager);
        double dx = p.X - _downPos.X, dy = p.Y - _downPos.Y;
        if (!_swiping)
        {
            if (Mouse.Captured is PillSlider or ColorWheel) { _maybeSwipe = false; return; }
            if (TouchSwipeUpToClose(dx, dy)) { e.Handled = true; return; }
            if (Math.Abs(dx) < 8 || Math.Abs(dx) < Math.Abs(dy) * 1.2) return;
            if (!Pager.CaptureMouse()) { _maybeSwipe = false; return; }
            _swiping = true;
            ++_fadeToken;
            double left = _barL, width = _barW;
            BeginAnimation(BarTProperty, null);
            if (width > 0) SetBar(left, width);
            _swipeMoves = 0; _swipeWorst = 0; _swipeFrames = 0; _swipeFrameWorst = 0; _swipeClock.Restart();
            ProxyEnd();
            _pageX.Active = false;
            _dragX = PagesShift.X;
            _swipeBase = PagesShift.X + PagePos(_page) * PageWidth;
            _dragNeighbor = -1;
            PageCache(true, _page);
            _lastMoveX = p.X;
            _lastMoveMs = 0;
            _swipeVelocity = 0;
        }
        double now = _swipeClock.Elapsed.TotalMilliseconds;
        double moveMs = now - _lastMoveMs;
        if (_swipeMoves++ > 0) _swipeWorst = Math.Max(_swipeWorst, moveMs);
        if (moveMs >= 1)
        {
            double instant = (p.X - _lastMoveX) / moveMs * 1000; // px/s
            _swipeVelocity = _swipeVelocity * 0.35 + instant * 0.65;
            _lastMoveX = p.X;
            _lastMoveMs = now;
        }
        double x = DragPosition(dx + _swipeBase);
        // the strip goes there on the next frame, not right now: a mouse reports far more often than the screen
        // draws, and moving the strip on each report (with no frame clock running) drew it at the mouse's uneven
        // pace. On the frame clock, a drag moves exactly like every other page move.
        _dragX = x;
        StartAnimating();
        e.Handled = true;
    }

    int _dragNeighbor = -1;

    double DragPosition(double dx)
    {
        // One gesture can only land one page away. Wake the side actually revealed.
        int pos = PagePos(_page);
        int dir = -Math.Sign(dx);
        bool edge = pos + dir < 0 || pos + dir >= VisiblePageCount;
        if (!edge && dir != 0 && _dragNeighbor != pos + dir)
        {
            _dragNeighbor = pos + dir;
            int neighbor = PageAtPos(_dragNeighbor);
            PageAwake(neighbor);
            PageCache(true, neighbor);
        }
        return -pos * PageWidth + Math.Clamp(dx * (edge ? 0.3 : 1), -PageWidth, PageWidth);
    }

    void StopDrag()
    {
        _maybeSwipe = _swiping = false;
        _pageX.Active = true;
        if (Pager.IsMouseCaptured) Pager.ReleaseMouseCapture();
    }

    void ResetPageMotion()
    {
        ++_fadeToken;
        StopDrag();
        if (_scrubDown || _scrubbing) EndScrub();
        _pageShowSoonTimer?.Stop();
        _showAfterMove = -1;
        ProxyEnd();
        _pageX.Snap(-PagePos(_page) * PageWidth);
        PagesShift.X = _pageX.Value;
        PageCache(false);
        PagesSleep();
        PlaceBarLit(false);
    }

    void OnPagerUp(object sender, MouseButtonEventArgs e)
    {
        _maybeSwipe = false;
        if (!_swiping) return;
        var p = e.GetPosition(Pager);
        double dx = p.X - _downPos.X + _swipeBase;
        // a pause before releasing means "no fling"
        double velocity = _swipeClock.Elapsed.TotalMilliseconds - _lastMoveMs > 80 ? 0 : _swipeVelocity;
        // A final move and release can both arrive between two render callbacks.
        PagesShift.X = DragPosition(dx);
        e.Handled = true;
        EndSwipe(dx, velocity);
    }

    // how a finger's swipe really went: the moves the notch got to follow, and the longest wait between two (a stall)
    readonly System.Diagnostics.Stopwatch _swipeClock = new();
    int _swipeMoves, _swipeFrames;
    double _swipeWorst, _swipeFrameWorst, _dragX;

    void EndSwipe(double dx, double velocity)
    {
        StopDrag();
        double each = _swipeFrames > 0 ? _swipeClock.ElapsedMilliseconds / (double)_swipeFrames : 0;
        if (_swipeFrames > 5 && (FrameLog != null || _swipeFrameWorst >= 40 || each > 1000.0 / Math.Max(60, _refreshHz) * 1.6))
            Services.AppLog.Write($"swipe: {_swipeClock.ElapsedMilliseconds} ms, {_swipeFrames} frames ({each:0.0} ms each, longest {_swipeFrameWorst:0} ms), {_swipeMoves} pointer moves (longest wait {_swipeWorst:0} ms), from page {_page}");
        // project where the flick would coast to, then pick the nearest page
        int pos = PagePos(_page);
        double projected = -pos * PageWidth + dx + velocity * 0.18;
        int target = Math.Clamp((int)Math.Round(-projected / PageWidth), Math.Max(0, pos - 1), Math.Min(VisiblePageCount - 1, pos + 1));
        if (target == pos && Math.Abs(dx) > 24 && (pos == 0 && dx > 0 || pos == VisiblePageCount - 1 && dx < 0)) FaceBump(dx > 0 ? -1 : 1, 0); // pulled past an end
        _swipeLanding = true;
        try { GoToPage(PageAtPos(target), velocity); } finally { _swipeLanding = false; }
    }

    bool _swipeLanding;

    void OnHorizontalWheel(short delta)
    {
        if (_launcherOpen) return;
        int step = _hWheelGesture.Once(delta, 90); // one page per sideways swipe, however long it runs
        if (step == 0) return;
        int to = StepPage(step > 0 ? 1 : -1);
        if (to == _page) FaceBump(step > 0 ? 1 : -1, 0); // the end: the face bumps against it (NotchWindow.FacePages)
        GoToPage(to);
        _lastWheelPage = DateTime.UtcNow;
    }

    int _vwheel, _wheelDir;
    bool _wheelStepped;
    DateTime _vwheelAt;

    void OnExpandedWheel(object sender, MouseWheelEventArgs e)
    {
        var src = e.OriginalSource as DependencyObject;
        if (_pagePicker != null) { e.Handled = true; return; }
        if (_launcherOpen) return; // the launcher is in front: the page behind it stays put
        if (FindParent<PillSlider>(src) != null) return;
        if (FindParent<ScrollViewer>(src) is { } sv && (Keyboard.Modifiers != ModifierKeys.Shift || sv.ScrollableHeight > 0)) return;
        if (LiveSwitch.IsVisible && IsWithin(src, LiveSwitch)) { e.Handled = true; WheelSwitch(e.Delta); return; } // the chips: the wheel walks through them
        bool overChrome = e.GetPosition(Expanded).Y < 34 || e.GetPosition(Expanded).Y > 34 + 216;
        if (Keyboard.Modifiers != ModifierKeys.Shift && !overChrome) return;
        e.Handled = true;
        var now = DateTime.UtcNow;
        // one wheel gesture, one page: a gesture is the turns that come without a pause (smooth mice and touchpads send
        // many small ones, and keep sending after you let go); once it has turned a page, the rest of it is ignored, so
        // the page never runs one further than you meant. Turning the other way counts at once (back and forth).
        int dir = e.Delta < 0 ? 1 : -1;
        bool newGesture = (now - _vwheelAt).TotalMilliseconds > 220;
        _vwheelAt = now;
        if (newGesture || _wheelStepped && dir != _wheelDir) { _vwheel = 0; _wheelStepped = false; }
        if (_wheelStepped) return;
        _vwheel += e.Delta;
        if (Math.Abs(_vwheel) < 100) return;
        int next = StepPage(dir);
        if (next == _page) FaceBump(dir, 0);
        GoToPage(next);
        _vwheel = 0;
        _wheelStepped = true;
        _wheelDir = dir;
        _lastWheelPage = now;
    }

    /// <summary>
    /// A wheel gesture (the turns that come without a 220 ms pause; a smooth mouse or a touchpad sends many small ones
    /// and keeps sending after you let go). <see cref="Once"/>: one step per gesture, turning the other way counts at
    /// once. <see cref="Notches"/>: one step per full notch (120), however it arrives.
    /// </summary>
    sealed class WheelGesture
    {
        DateTime _at;
        int _sum, _dir;
        bool _stepped;

        public int Once(int delta, int threshold = 100)
        {
            var now = DateTime.UtcNow;
            int dir = Math.Sign(delta);
            if ((now - _at).TotalMilliseconds > 220 || _stepped && dir != _dir) { _sum = 0; _stepped = false; }
            _at = now;
            if (_stepped || dir == 0) return 0;
            _sum += delta;
            if (Math.Abs(_sum) < threshold) return 0;
            _sum = 0; _stepped = true; _dir = dir;
            return dir;
        }

        public IEnumerable<int> Notches(int delta)
        {
            var now = DateTime.UtcNow;
            if ((now - _at).TotalMilliseconds > 400 || Math.Sign(delta) != Math.Sign(_sum)) _sum = 0;
            _at = now;
            _sum += delta;
            var steps = new List<int>();
            while (Math.Abs(_sum) >= 120) { steps.Add(Math.Sign(_sum)); _sum -= 120 * Math.Sign(_sum); }
            return steps;
        }
    }

    static T? FindParent<T>(DependencyObject? d) where T : DependencyObject
    {
        while (d != null)
        {
            if (d is T t) return t;
            d = d is Visual or System.Windows.Media.Media3D.Visual3D ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d);
        }
        return null;
    }

    // ───────────────────────────── page 2 · system ─────────────────────────────

    static readonly Brush Faint = Frozen(Color.FromArgb(0x3A, 0xFF, 0xFF, 0xFF));
    bool _ringLit;
    SolidColorBrush? _ringInk;
    Color? _ringInkTo;

    // One ink for the dial, the selected mode and the primary control.
    Color DialColor => !_cyber && !_timerBreak && !_stopwatch && CustomAccent is { } custom
        ? MinimalMapIf(custom) : TimerBrush is SolidColorBrush brush ? brush.Color : Colors.White;

    void PaintTimerRing(bool lit)
    {
        var mode = DialColor;
        var to = A(mode, _timerRunning ? (byte)255 : lit ? (byte)208 : (byte)178);
        _ringInk ??= new SolidColorBrush(to);
        if (!ReferenceEquals(TimerRing.RingBrush, _ringInk)) TimerRing.RingBrush = _ringInk;
        if (_ringInkTo == to) return;
        _ringInkTo = to;
        _ringInk.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(to, TimeSpan.FromMilliseconds(Eco ? 1 : 420)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
    }
    static readonly Brush DotTodo = Frozen(Color.FromArgb(0x26, 0xFF, 0xFF, 0xFF));

    // ───────────────────────────── page 3 · tools ─────────────────────────────

    void SetTimer(TimeSpan total)
    {
        // a countdown (a length picked, or asked for from the launcher): the stopwatch makes way for it
        if (_stopwatch) { _stopwatch = false; _swElapsed = TimeSpan.Zero; _laps.Clear(); }
        _timerTotal = total;
        _timerRunning = false;
        _timerTick.Stop();
        _timerLeft = total;
        UpdateTimerUi();
        RefreshBase();
    }

    void StartTimer(bool quiet = false)
    {
        _ringLit = true;
        if (_stopwatch)
        {
            _swStart = DateTime.UtcNow - _swElapsed;
            _timerRunning = true;
            _timerTick.Start();
            FeelSound(Services.Sfx.Cue.Start);
            UpdateTimerUi();
            RefreshBase();
            return;
        }
        if (_timerLeft <= TimeSpan.Zero) _timerLeft = _timerTotal;
        _timerEnd = DateTime.UtcNow + _timerLeft;
        _timerRunning = true;
        _timerTick.Start();
        if (!quiet) FeelSound(Services.Sfx.Cue.Start);
        UpdateTimerUi();
        RefreshBase();
    }

    void PauseTimer()
    {
        if (_stopwatch)
        {
            _swElapsed = DateTime.UtcNow - _swStart;
            _timerRunning = false;
            _timerTick.Stop();
            FeelSound(Services.Sfx.Cue.Pause);
            UpdateTimerUi();
            RefreshBase();
            return;
        }
        _timerLeft = _timerEnd - DateTime.UtcNow;
        _timerRunning = false;
        _timerTick.Stop();
        FeelSound(Services.Sfx.Cue.Pause);
        UpdateTimerUi();
        RefreshBase();
    }

    void ResetTimer() { if (_stopwatch) { LapOrReset(); return; } FeelSound(Services.Sfx.Cue.Reset); _ringLit = false; SetTimer(_timerTotal); }

    /// <summary>The stopwatch's second button: a lap while it runs, back to zero once it's paused.</summary>
    void LapOrReset()
    {
        if (_timerRunning)
        {
            var sum = TimeSpan.Zero;
            foreach (var l in _laps) sum += l;
            _laps.Add(SwElapsed - sum);
            FeelSound(Services.Sfx.Cue.Tap);
        }
        else
        {
            FeelSound(Services.Sfx.Cue.Reset);
            _ringLit = false;
            _swElapsed = TimeSpan.Zero;
            _laps.Clear();
        }
        UpdateTimerUi();
        RefreshBase();
    }

    /// <summary>The stopwatch tab: the timer becomes a stopwatch at zero (a running timer stops, like switching to a break).</summary>
    void SetStopwatchMode()
    {
        if (_stopwatch) return;
        _stopwatch = true;
        _ringLit = false;
        _timerRunning = false;
        _timerTick.Stop();
        _swElapsed = TimeSpan.Zero;
        _laps.Clear();
        UpdateTimerUi();
        RefreshBase();
    }

    static string FormatLap(TimeSpan t) => $"{(int)t.TotalMinutes}:{t.Seconds:00}.{t.Milliseconds / 100}";

    // Pomodoro: focus rounds and breaks; after 4 rounds the next break is a long one
    bool _timerBreak;
    int _focusRounds;
    static readonly int[] FocusPresets = { 15, 25, 45, 60 }, BreakPresets = { 5, 10, 15, 20 };

    /// <summary>Orange while focusing, green on a break, blue for the stopwatch: the ring, the button, the live activity and the slim glow.</summary>
    // in the theme's own palette (Neon yellow, the glass themes' tints): the timer card repaints every second, so it
    // asks for its colours here rather than waiting for the theme to repaint the page
    Brush TimerBrush => SkinBrush(_stopwatch ? StopwatchBlue : _timerBreak ? Green : Orange);
    static readonly Brush StopwatchBlue = Frozen(Color.FromRgb(0x64, 0xD2, 0xFF)); // the stopwatch's own: a cool blue beside focus orange and break green
    Brush SkinBrush(Brush b) => _skinOn && b is SolidColorBrush s && _skinMap(s.Color) is var m && m != s.Color ? Frozen(m) : b;

    void ToggleTimer() { if (_timerRunning) PauseTimer(); else StartTimer(); }

    void SetTimerMode(bool breakTime)
    {
        if (!_stopwatch && breakTime == _timerBreak) return;
        _stopwatch = false;
        _timerBreak = breakTime;
        _ringLit = false;
        SetTimerChips(breakTime);
        SetTimer(TimeSpan.FromMinutes(TimerMinutesFor(breakTime)));
    }

    // the lengths and rounds chosen in Settings → Pages (a hand-edited file can't make a 0-minute timer)
    int RoundsPerSet => Math.Clamp(_settings.TimerRounds, 2, 6);
    int TimerMinutesFor(bool breakTime) => Math.Clamp(breakTime ? (_focusRounds >= RoundsPerSet ? _settings.TimerLongBreakMin : _settings.TimerBreakMin) : _settings.TimerFocusMin, 1, 180);
    string TimerKey() => $"{_settings.TimerFocusMin}|{_settings.TimerBreakMin}|{_settings.TimerLongBreakMin}|{_settings.TimerRounds}";
    string _timerKey = "";

    /// <summary>The chips for focus or a break, with the length chosen in Settings among them (in the nearest one's place).</summary>
    void SetTimerChips(bool breakTime)
    {
        var presets = (int[])(breakTime ? BreakPresets : FocusPresets).Clone();
        int want = TimerMinutesFor(breakTime);
        if (Array.IndexOf(presets, want) < 0)
        {
            presets[Array.IndexOf(presets, presets.MinBy(p => Math.Abs(p - want)))] = want;
            Array.Sort(presets);
        }
        int i = 0;
        foreach (var chip in TimerChips.Children.OfType<Button>())
        {
            chip.FontSize = presets[i] >= 100 ? 9.5 : 11;
            chip.Tag = presets[i];
            chip.Content = presets[i++].ToString();
        }
    }

    /// <summary>One dot per focus round of the set.</summary>
    void SyncRoundDots()
    {
        int n = RoundsPerSet;
        if (RoundDots.Children.Count == n) return;
        while (RoundDots.Children.Count > n) RoundDots.Children.RemoveAt(RoundDots.Children.Count - 1);
        while (RoundDots.Children.Count < n)
            RoundDots.Children.Add(new Border { Width = 8, Height = 3, CornerRadius = new CornerRadius(1.5), Margin = new Thickness(1.5, 0, 1.5, 0) }); // even both sides: the row is centred
        RoundDots.ToolTip = string.Format(Loc.T("Focus rounds · long break after {0}"), n);
    }

    /// <summary>The timer's lengths changed in Settings: a timer at rest takes them at once (one under way keeps its own).</summary>
    internal void TimerSettingsChanged()
    {
        string key = TimerKey();
        if (_timerKey.Length == 0 || key == _timerKey) return; // (the page not built yet, or another setting changed: a length picked on a chip stays)
        _timerKey = key;
        if (_stopwatch || _timerRunning || _timerLeft < _timerTotal) { UpdateTimerUi(); return; }
        SetTimerChips(_timerBreak);
        SetTimer(TimeSpan.FromMinutes(TimerMinutesFor(_timerBreak)));
    }

    /// <summary>Scroll on the ring: a minute more or less (while running it moves the end time).</summary>
    void NudgeTimer(int minutes)
    {
        if (_stopwatch) return; // (the stopwatch has no length to set)
        _ringLit = true;
        var step = TimeSpan.FromMinutes(minutes);
        if (_timerRunning)
        {
            var left = _timerEnd - DateTime.UtcNow + step;
            if (left < TimeSpan.FromMinutes(1)) { Bump(minutes); return; }
            _timerEnd += step;
            TickSound(left.TotalMinutes / 60.0);
            _timerTotal = TimeSpan.FromMinutes(Math.Max(_timerTotal.TotalMinutes, Math.Ceiling(left.TotalMinutes)));
            UpdateTimerUi();
            return;
        }
        double total = _timerTotal.TotalMinutes + minutes;
        if (total < 1 || total > 180) { Bump(minutes); FeelSound(Services.Sfx.Cue.Nothing); return; }
        TickSound(total / 60.0); // a wooden tick, higher the more time
        SetTimer(TimeSpan.FromMinutes(total));
    }

    void TimerTick()
    {
        if (!_stopwatch) _timerLeft = _timerEnd - DateTime.UtcNow;
        if (!_stopwatch && _timerLeft <= TimeSpan.Zero) // (the stopwatch never ends: it only counts on)
        {
            _timerRunning = false;
            _timerTick.Stop();
            _timerLeft = _timerTotal;
            _ringLit = false; // (done: white again, ready for the next one)
            Services.Sfx.Play(Services.Sfx.Cue.Timer, always: true); // a bright bell run (it used to be Windows' own ding)
            if (!_timerBreak)
            {
                // a focus round done: offer the matching break
                _focusRounds++;
                bool longBreak = _focusRounds >= RoundsPerSet;
                int breakMin = TimerMinutesFor(breakTime: true);
                bool auto = _settings.TimerAutoNext is "breaks" or "both"; // (Settings → Pages: the break starts by itself)
                PalReact(Controls.Companion.Act.Pump, 2.6); // a focus round done: the companion cheers you on
                ShowOsd("timer", "", null, longBreak ? string.Format(Loc.T("{0} rounds done · well earned"), RoundsPerSet) : string.Format(Loc.T("Focus round {0} done"), _focusRounds),
                    auto ? string.Format(Loc.T("{0} min of focus · your {1} min break has started"), $"{_timerTotal.TotalMinutes:0}", breakMin)
                         : string.Format(Loc.T("{0} min of focus · click for a {1} min break"), $"{_timerTotal.TotalMinutes:0}", breakMin), null,
                    glyphBrush: Orange, seconds: 8, force: true, prio: Prio.High,
                    onClick: auto ? null : () => { SetTimerMode(breakTime: true); StartTimer(); });
                if (auto) { SetTimerMode(breakTime: true); StartTimer(quiet: true); } // (the bell just rang: no start sound on top)
            }
            else
            {
                if (_focusRounds >= RoundsPerSet) _focusRounds = 0; // the long break closes the set
                int focusMin = TimerMinutesFor(breakTime: false);
                bool auto = _settings.TimerAutoNext == "both";
                ShowOsd("timer", "", null, Loc.T("Break's over"), auto ? string.Format(Loc.T("Your {0}-minute focus has started"), focusMin) : string.Format(Loc.T("Click to start another {0}-minute focus"), focusMin), null,
                    glyphBrush: Green, seconds: 8, force: true, prio: Prio.High,
                    onClick: auto ? null : () => { SetTimerMode(breakTime: false); StartTimer(); });
                if (auto) { SetTimerMode(breakTime: false); StartTimer(quiet: true); }
            }
            UpdateTimerUi();
            RefreshBase();
            return;
        }
        if (_mode == Mode.Expanded && _page == 2) { UpdateTimerUi(); FaceWatchTimer(); }
        if (_mode == Mode.Activity) UpdateActivityContent();
        if (_slotLShown == LiveActivity.Timer || _secondShown == LiveActivity.Timer || _slotRThird == LiveActivity.Timer) UpdateSecond(); // the timer beside the music, in the island too
    }

    string _timerCardFor = "";

    /// <summary>The timer's card in the same glass as the other pages' cards (the theme's tint and rim, Neon's angles).</summary>
    void StyleTimerCard()
    {
        string key = Skin.Key + "|" + _cyber;
        if (key == _timerCardFor) return;
        _timerCardFor = key;
        var look = CallsLook();
        TimerCard.Background = Frozen(look.Plate);
        TimerCard.BorderBrush = Frozen(look.Edge);
        double r = look.Neon ? 2 : 16;
        TimerCard.CornerRadius = new CornerRadius(r);
        if (TimerCard.Child is Grid g && g.Children.OfType<Border>().FirstOrDefault() is { } shine) shine.CornerRadius = new CornerRadius(Math.Max(0, r - 1));
        UtilityPanel.CornerRadius = new CornerRadius(look.Neon ? 2 : 14);
        UtilityPanel.Background = TimerCard.Background;
        UtilityPanel.BorderBrush = TimerCard.BorderBrush;
        foreach (var tool in ActionsGrid.Children.OfType<QuickToggle>())
        {
            // Unify the smaller shortcuts on a single surface while retaining individual hit targets.
            bool primary = tool.Tag is "snip" or "awake";
            tool.Background = primary ? TimerCard.Background : Brushes.Transparent;
            tool.BorderBrush = primary ? TimerCard.BorderBrush : Brushes.Transparent;
        }
    }

    void UpdateTimerUi()
    {
        StyleTimerCard();
        var left = _timerRunning ? _timerEnd - DateTime.UtcNow : _timerLeft;
        if (left < TimeSpan.Zero) left = TimeSpan.Zero;
        var accent = TimerBrush;
        var el = SwElapsed;
        SetDigits(TimerText, FormatTimer(_stopwatch ? el : CountdownDisplay(left)));
        bool started = _stopwatch ? el > TimeSpan.Zero : left < _timerTotal;
        // Keep the figures legible while the dial changes mode.
        TimerText.Foreground = _cyber && _timerRunning ? accent : Brushes.White;
        TimerRing.Fine = !_cyber;
        TimerBezel.Visibility = Visibility.Visible;
        // the ring drains as time runs out (the stopwatch: a full ring once it's going)
        if (_cyber) TimerRing.RingBrush = accent;
        else PaintTimerRing(_ringLit || _timerRunning || started);
        TimerRing.AnimateTo(_stopwatch ? (el > TimeSpan.Zero ? 1 : 0) : left.TotalSeconds / Math.Max(1, _timerTotal.TotalSeconds));
        // the bezel: once started, the ticks still ahead in the timer's colour, the ones gone faint
        // (the stopwatch: the minute's seconds light up one by one, like a hand going round)
        TimerBezel.TickBrush = _cyber ? accent : TimerRing.RingBrush;
        TimerBezel.Lit = started;
        TimerBezel.Left = _stopwatch ? el.TotalSeconds % 60 / 60 : left.TotalSeconds / Math.Max(1, _timerTotal.TotalSeconds);
        TimerStartText.Text = Loc.T(_timerRunning ? "Pause" : started ? "Resume" : "Start");
        TimerStart.ToolTip = TimerStartText.Text;
        TimerStartGlyph.Text = _timerRunning ? "" : "";
        // Match the main control to the dial, including a custom focus colour.
        var dial = DialColor;
        if (TimerStart.Background is not SolidColorBrush ink || ink.Color != dial)
            TimerStart.Background = Frozen(dial);
        TimerStart.Foreground = Luma(dial) > 0.48 ? Brushes.Black : Brushes.White;
        TimerHint.Text = _stopwatch ? (_timerRunning ? (_laps.Count > 0 ? string.Format(Loc.T("Lap {0}"), _laps.Count + 1) : Loc.T("Stopwatch")) : Loc.T(started ? "Paused" : "Stopwatch"))
            : _timerRunning ? string.Format(Loc.T("ends {0}"), (DateTime.Now + left).ToString("t")) : Loc.T(started ? "Paused" : _timerBreak ? (_focusRounds >= RoundsPerSet ? "Long break" : "Break") : "Focus");

        SyncRoundDots();
        for (int i = 0; i < RoundDots.Children.Count; i++)
            ((Border)RoundDots.Children[i]).Background = i < _focusRounds ? TimerStart.Background : DotTodo;
        RoundDots.Visibility = _stopwatch ? Visibility.Hidden : Visibility.Visible; // (focus rounds: not the stopwatch's)
        // the stopwatch's second button: a flag for a lap while it runs, reset once paused
        bool lap = _stopwatch && _timerRunning;
        if (TimerReset.Content is TextBlock rg) rg.Text = lap ? "\uE7C1" : "\uE72C";
        TimerReset.ToolTip = lap ? "Lap" : "Reset";
        PaintTimerTracks(); // the sliding highlights and the glow (NotchWindow.ToolsLook)
    }

    // ───────────────────────────── keep awake ─────────────────────────────

    bool _keepAwake;

    [System.Runtime.InteropServices.DllImport("kernel32.dll")]
    static extern uint SetThreadExecutionState(uint flags);

    /// <summary>Screen stays on and the PC doesn't sleep (like PowerToys Awake) until switched off or the notch exits.</summary>
    void SetKeepAwake(bool on)
    {
        _keepAwake = on;
        // ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED, or just ES_CONTINUOUS to let go
        SetThreadExecutionState(on ? 0x80000003u : 0x80000000u);
        AwakeTile.IsOn = on;
        AwakeTile.Label = Loc.T(on ? "Awake" : "Keep awake");
        AwakeSub.Text = on ? Loc.T("Screen stays on") : Loc.T("Off");
    }

    // Keep the dial and the closed notch on the same second. Only a countdown
    // rounds up. Elapsed times advance when a second has actually passed.
    static TimeSpan CountdownDisplay(TimeSpan left) =>
        left <= TimeSpan.Zero ? TimeSpan.Zero : TimeSpan.FromSeconds(Math.Ceiling(left.TotalSeconds));

    static string FormatTimer(TimeSpan t) =>
        t.TotalHours >= 1 ? $"{(int)t.TotalHours}:{t.Minutes:00}:{t.Seconds:00}" : $"{(int)t.TotalMinutes:00}:{t.Seconds:00}";

    void RunAction(string action, QuickToggle tile)
    {
        FeelSound(Services.Sfx.Cue.Press);
        switch (action)
        {
            case "awake": SetKeepAwake(!_keepAwake); break;
            case "snip": Collapse(); Dispatcher.InvokeAsync(async () => { await Task.Delay(350); Launch("ms-screenclip:"); }); break;
            case "taskmgr": Launch("taskmgr.exe"); break;
            case "explorer": Launch("explorer.exe"); break;
            case "calc": Launch("calc.exe"); break;
            case "pick": StartColorPick(); break;
            case "settings": Launch("ms-settings:"); break;
            case "terminal":
                try { Process.Start(new ProcessStartInfo("wt.exe") { UseShellExecute = true }); Collapse(); }
                catch { Launch("powershell.exe"); }
                break;
            case "clipboard": Collapse(); SendWinV(); break;
            case "lock": Collapse(); LockWorkStation(); break;
            case "sleep":
                if (_sleepConfirm?.IsEnabled == true)
                {
                    CancelSleepConfirm();
                    Collapse();
                    Dispatcher.InvokeAsync(async () => { await Task.Delay(500); SetSuspendState(false, false, false); });
                }
                else
                {
                    _sleepTile = tile;
                    tile.IsOn = true;
                    tile.Label = "Click again";
                    SleepAsks(true);
                    _sleepConfirm = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
                    _sleepConfirm.Tick += (_, _) => CancelSleepConfirm();
                    _sleepConfirm.Start();
                }
                break;
        }
    }

    void CancelSleepConfirm()
    {
        _sleepConfirm?.Stop();
        _sleepConfirm = null;
        if (_sleepTile != null) { _sleepTile.IsOn = false; _sleepTile.Label = ""; }
        SleepAsks(false);
    }

    /// <summary>Sleep asks again: it takes Lock's place beside it, wide enough to say so; then the pair is back.</summary>
    void SleepAsks(bool asking)
    {
        LockTile.Visibility = asking ? Visibility.Collapsed : Visibility.Visible;
        Grid.SetColumn(SleepTile, asking ? 4 : 6);
        Grid.SetColumnSpan(SleepTile, asking ? 3 : 1);
    }

    static void SendWinV()
    {
        // Win+V opens Windows' own clipboard history
        Task.Run(async () =>
        {
            await Task.Delay(250);
            Keybd(0x5B, false); Keybd(0x56, false); Keybd(0x56, true); Keybd(0x5B, true);
        });
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    static void Keybd(byte vk, bool up) => keybd_event(vk, 0, up ? 2u : 0u, UIntPtr.Zero);

    // ───────────────────────────── page 4 · clipboard & files ─────────────────────────────

    static bool LooksLikeLink(string s) => s.StartsWith("http://", StringComparison.OrdinalIgnoreCase) || s.StartsWith("https://", StringComparison.OrdinalIgnoreCase);

    static void FlashRow(FrameworkElement el)
    {
        var a = new DoubleAnimation(0.35, 1, TimeSpan.FromMilliseconds(350));
        el.BeginAnimation(OpacityProperty, a);
    }

    int _recentRender;
    string? _recentPainted;

    async Task RenderFilesAsync()
    {
        int generation = ++_recentRender;
        // the newest 50, minus those you've hidden (asked for a few more so hiding doesn't shorten the list)
        var hidden = new HashSet<string>(_settings.RecentHidden, StringComparer.OrdinalIgnoreCase);
        var files = (await _files.RecentAsync(Math.Min(400, RecentShown + hidden.Count))).Where(f => !hidden.Contains(f.FullName)).Take(RecentShown).ToList();
        if (generation != _recentRender || _shelfTab) return;
        _recentPaths = files.Select(f => f.FullName).ToList();
        if (!_shelfTab) ShelfClear.Visibility = files.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        var style = $"{Skin.Key}|{_accent}|{Loc.Lang}|{DateTime.UtcNow.Ticks / TimeSpan.TicksPerMinute}|" +
            string.Join("|", files.Select(f => $"{f.FullName}:{f.LastWriteTimeUtc.Ticks}"));
        if (_recentPainted == style) return;
        _recentPainted = null;
        FilesList.Children.Clear();
        if (files.Count == 0)
        {
            FilesList.Children.Add(ClipEmptyState(Loc.T("No new files"), Loc.T("New downloads, screenshots and desktop files appear here.")));
            _recentPainted = style;
            return;
        }

        // Paint the first viewport immediately. Shell icons and thumbnails can
        // involve a slow disk. Never let an older request replace a newer list.
        var icons = new List<(string Path, Border Target)>();
        foreach (var file in files)
        {
            if (icons.Count > 0 && icons.Count % 6 == 0)
            {
                await System.Windows.Threading.Dispatcher.Yield(DispatcherPriority.Background);
                if (generation != _recentRender) return;
            }
            string path = file.FullName;
            var (nice, tag) = NiceFileName(file.Name, file.LastWriteTime);
            var icon = new Border { Width = 22, Height = 22, CornerRadius = new CornerRadius(_cyber ? 0 : 5),
                Background = (Brush)FindResource("Tile"), Child = Glyph("\uE8A5", 11, DimBrush) };
            icons.Add((path, icon));
            var row = ClipLine(icon, nice, tag, ShortAgo(file.LastWriteTime),
                ClipAction("\uE838", Loc.T("Show in folder"), () => Launch("explorer.exe", $"/select,\"{path}\"")),
                ClipAction("\uE711", Loc.T("Hide from Recent (the file stays)"), () => HideRecent(path), DimBrush));
            var btn = new Button { Style = (Style)FindResource("RowButton"), Content = row, Height = ClipRowHeight + 2,
                ToolTip = $"{file.Name}\n{SystemMonitor.Bytes(file.Length)}\n\n{Loc.T("Click to open, or drag it into any app")}" };
            btn.Click += (_, _) => { if (!_dragOut) Launch(path); };
            btn.MouseRightButtonUp += (_, e) => { e.Handled = true; Launch("explorer.exe", $"/select,\"{path}\""); };
            btn.PreviewMouseLeftButtonDown += (_, e) => _fileDown = e.GetPosition(this);
            btn.PreviewMouseMove += (_, e) =>
            {
                if (e.LeftButton != MouseButtonState.Pressed || _swiping || _dragOut) return;
                var p = e.GetPosition(this);
                double dx = p.X - _fileDown.X, dy = p.Y - _fileDown.Y;
                if (Math.Abs(dy) < 8 || Math.Abs(dy) < Math.Abs(dx)) return;
                _dragOut = true;
                _maybeSwipe = false;
                try { DragDrop.DoDragDrop(btn, new DataObject(DataFormats.FileDrop, new[] { path }), DragDropEffects.Copy | DragDropEffects.Move); }
                catch { }
                finally { _dragOut = false; }
                e.Handled = true;
            };
            FilesList.Children.Add(btn);
        }
        foreach (var batch in icons.Chunk(6))
        {
            var images = await Task.Run(() => batch.Select(item =>
            {
                try { return IconHelper.ForFile(item.Path); }
                catch { return null; }
            }).ToArray());
            if (generation != _recentRender) return;
            for (int i = 0; i < batch.Length; i++)
            {
                if (images[i] is not { IsFrozen: true } image) continue;
                var icon = batch[i].Target;
                icon.Child = null;
                icon.Background = IconBrush(image);
            }
        }
        _recentPainted = style;
    }

    const int RecentShown = 50;
    List<string> _recentPaths = new();

    /// <summary>A file off the Recent list (it stays on disk): remembered, the list closes up.</summary>
    void HideRecent(string path)
    {
        if (!_settings.RecentHidden.Contains(path, StringComparer.OrdinalIgnoreCase)) _settings.RecentHidden.Add(path);
        if (_settings.RecentHidden.Count > 500) _settings.RecentHidden.RemoveRange(0, _settings.RecentHidden.Count - 500);
        _settings.Save();
        FeelSound(Services.Sfx.Cue.Clear);
        _ = RenderFilesAsync();
    }

    /// <summary>Everything on the Recent list hidden at once (new files still show up).</summary>
    void ClearRecent()
    {
        foreach (var p in _recentPaths)
            if (!_settings.RecentHidden.Contains(p, StringComparer.OrdinalIgnoreCase)) _settings.RecentHidden.Add(p);
        if (_settings.RecentHidden.Count > 500) _settings.RecentHidden.RemoveRange(0, _settings.RecentHidden.Count - 500);
        _settings.Save();
        FeelIt(Feel.Eat);
        _ = RenderFilesAsync();
    }

    static string Ago(DateTime t)
    {
        var d = DateTime.Now - t;
        return d.TotalMinutes < 1 ? Loc.T("just now") : d.TotalHours < 1 ? string.Format(Loc.T("{0} min ago"), (int)d.TotalMinutes) : d.TotalDays < 1 ? string.Format(Loc.T("{0} h ago"), (int)d.TotalHours) : t.ToString("d MMM", WxCulture);
    }

    // ───────────────────────────── page 5 · settings ─────────────────────────────

    void BuildSettings()
    {
        // Display: how it looks
        var grid = SettingsGrid;
        Add("Minimal when idle", () => _settings.MinimalWhenIdle, v => _settings.MinimalWhenIdle = v);
        Add("Slim over windows", () => _settings.SlimOverWindows, v => _settings.SlimOverWindows = v);
        Add("Music activity", () => _settings.ShowMediaActivity, v => _settings.ShowMediaActivity = v);
        AddWaveCell(grid); // the music's style: a chip that moves to the next one (the last, Still, keeps it from moving)
        Add("Hide in full screen", () => _settings.HideInFullscreen, v => _settings.HideInFullscreen = v);
        Add("FPS in games", () => _settings.GameStats, SetFpsInGames);
        AddThemeCell(grid); // which theme: a chip that moves to the next one
        Add("Battery mode", () => _settings.EcoOnBattery, v => _settings.EcoOnBattery = v);
        AddIslandCell(grid); // the island style, right under Theme (NotchWindow.IslandStyles)
        // Behaviour: how it reacts, what it tells you
        grid = BehaviourGrid;
        Add("Open at top edge", () => _settings.HoverToOpen, v => _settings.HoverToOpen = v);
        Add("Drop files on the notch", () => _settings.ShelfDrop, v => _settings.ShelfDrop = v);
        Add("Notification alerts", () => _settings.NotificationAlerts, v => _settings.NotificationAlerts = v);
        Add("System alerts", () => _settings.SystemAlerts, v => _settings.SystemAlerts = v);
        Add("App launch alerts", () => _settings.AppLaunchAlerts, v => _settings.AppLaunchAlerts = v);
        Add("“Copied” alerts", () => _settings.ClipboardAlerts, v => _settings.ClipboardAlerts = v);
        Add("Lock the notch", () => _settings.Locked, v => { _settings.Locked = !v; SetLocked(v); });
        Add("Always keep running", () => _settings.KeepRunning, v => { _settings.KeepRunning = v; KeepAlive.Sync(_settings); });
        Add("Start with Windows", () => _settings.StartWithWindows, v => { _settings.StartWithWindows = v; KeepAlive.Sync(_settings); });
        Add("Companion", () => _settings.FaceCompanion, v => _settings.FaceCompanion = v);
        Add("Face in the notch", () => _settings.NotchFace, v => { _settings.NotchFace = v; RefreshBase(); });
        Add("Compact when resting", () => _settings.CompactWhenResting, v => { _settings.CompactWhenResting = v; FaceWake(); });
        Add("Face sounds", () => _settings.FaceSounds, v => _settings.FaceSounds = v);
        Add("Interface sounds", () => _settings.UiSounds, v => _settings.UiSounds = v);
        Add("Tips from Pixo", () => _settings.FaceTips, v => _settings.FaceTips = v);
        Add("Tuck pills into the notch", () => _settings.TuckPills, v => { _settings.TuckPills = v; RefreshIslands(); });
        BuildSettingsTabs(); // Smart is the third tab (its switches are built with the Smart page code)
        CompactSettings(); // short rows, the ask box on top (NotchWindow.SettingsAsk)

        void Add(string label, Func<bool> get, Action<bool> set)
        {
            var cell = new Grid { Margin = new Thickness(4, 0, 10, 0), Height = 25 };
            cell.Children.Add(Localized(new TextBlock { FontSize = 11.5, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 0, 36, 0) }, label));
            var sw = new ToggleButton { Style = (Style)FindResource("Switch"), IsChecked = get(), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, LayoutTransform = new ScaleTransform(0.8, 0.8) };
            RegisterSetting(label, "", grid == SettingsGrid ? 0 : 1, get, set); // findable from the ask box
            sw.Click += (_, _) =>
            {
                set(sw.IsChecked == true);
                _settings.Save();
                OnSettingsChanged();
            };
            cell.Children.Add(sw);
            _settingSwitches.Add((sw, get));
            grid.Children.Add(cell);
        }
    }

    void SyncSettingsPage()
    {
        foreach (var (sw, get) in _settingSwitches)
            if (sw.IsChecked != get()) sw.IsChecked = get();
    }
}
