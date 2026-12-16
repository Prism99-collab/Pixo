using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The AI usage page: the limits of the AI subscriptions signed in on this PC (Services/AiLimits), one card each.
/// Every limit is a row: its name and how much is used, a thin bar (orange from 70 %, red from 90 %), when it resets
/// and what's left, and where it's heading at this pace. Claude's card ends with what Claude Code used today and in the
/// last 7 days, in tokens and in dollars, read from its own logs. "Choose" picks which cards show.
/// It asks once a minute, and only while the page is on screen; the last answer shows at once when it opens.
/// </summary>
public partial class NotchWindow
{
    const int AiUsagePage = 12;

    Grid? _aiuPage;
    UniformGrid? _aiuCards;
    Grid? _aiuChoose;
    string? _aiuBuiltFor;
    readonly DispatcherTimer _aiuTimer = new(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(60) };
    bool _aiuWired, _aiuQueued;
    long _aiuScanAfter;
    (AiLimits.State? Claude, AiLimits.State? ChatGpt, AiLimits.Cost? Cost, long Minute) AiuSnapshot() =>
        (AiLimits.Shown("claude") ? AiLimits.Cached("claude") : null,
         AiLimits.Shown("chatgpt") ? AiLimits.Cached("chatgpt") : null,
         AiLimits.CostNow, DateTime.UtcNow.Ticks / TimeSpan.TicksPerMinute);
    (AiLimits.State?, AiLimits.State?, AiLimits.Cost?, long) _aiuDrawn;

    Color AiuInk => Skin.Lit;
    Color AiuSoft => Skin.Label;
    Color AiuLine => Skin.Line;
    Color AiuAcc => _cyber ? CyCyan : Skin.Accent;
    Color AiuWarm => MinimalMapIf(_cyber ? CyYellow : Color.FromRgb(0xFF, 0x9F, 0x0A));
    Color AiuHot => MinimalMapIf(_cyber ? CyRed : Color.FromRgb(0xFF, 0x6B, 0x60));

    Grid BuildAiUsagePage()
    {
        _aiuPage = new Grid { Width = PageWidth, Height = 216 };
        return _aiuPage; // read provider data on first visit
    }

    void OnAiUsageShown()
    {
        if (!_aiuWired)
        {
            _aiuWired = true;
            _aiuTimer.Tick += (_, _) =>
            {
                if (_page != AiUsagePage || _mode != Mode.Expanded) { _aiuTimer.Stop(); return; }
                AiuRefresh();
            };
        }
        if (_aiuBuiltFor != Skin.Key + "|" + _accent) RebuildAiUsagePage();
        else if (_aiuDrawn != AiuSnapshot()) AiuRenderCards();
        _aiuTimer.Start();
        AiuRefresh();
    }

    /// <summary>Asks every shown provider (each at most every 5 min, the service decides) and reads the new log lines.</summary>
    void AiuRefresh()
    {
        foreach (var (id, _) in AiLimits.Providers)
            if (AiLimits.Shown(id)) Observe(AiLimits.ReadAsync(id));

        if (AiLimits.Shown("claude") && Environment.TickCount64 >= _aiuScanAfter)
        {
            _aiuScanAfter = Environment.TickCount64 + 55_000;
            Observe(AiLimits.CostAsync());
        }
        Schedule();

        async void Observe(Task read)
        {
            try { await read; }
            catch (Exception ex) { AppLog.Write("ai usage: " + ex.GetBaseException().Message); }
            Schedule();
        }

        // Multiple cached responses often complete in one dispatcher turn.
        void Schedule()
        {
            if (_aiuQueued || _page != AiUsagePage) return;
            _aiuQueued = true;
            Dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
            {
                _aiuQueued = false;
                if (_page == AiUsagePage && _aiuDrawn != AiuSnapshot()) AiuRenderCards();
            });
        }
    }

    void RebuildAiUsagePage()
    {
        if (_aiuPage == null) return;
        _aiuBuiltFor = Skin.Key + "|" + _accent;
        _aiuPage.Children.Clear();
        var root = new Grid { Margin = new Thickness(20, 0, 20, 6) };
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(27) });
        root.RowDefinitions.Add(new RowDefinition());
        root.Children.Add(new Border { Height = 1, Background = Frozen(AiuLine), VerticalAlignment = VerticalAlignment.Bottom });
        root.Children.Add(AiuViewSwitch());
        var head = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
        head.Children.Add(AiuButton("", Loc.T("Ask again"), () => { _aiuScanAfter = 0; AiuRefresh(); }));
        head.Children.Add(AiuButton("", Loc.T("Choose"), () => AiuShowChoose(_aiuChoose?.Visibility != Visibility.Visible)));
        root.Children.Add(head);
        _aiuCards = new UniformGrid { Rows = 1, Margin = new Thickness(0, 2, 0, 0) };
        Grid.SetRow(_aiuCards, 1);
        root.Children.Add(_aiuCards);
        _aiuAlt = new Grid { Visibility = Visibility.Collapsed };
        Grid.SetRow(_aiuAlt, 1);
        root.Children.Add(_aiuAlt);
        _aiuChoose = new Grid { Visibility = Visibility.Collapsed };
        Grid.SetRow(_aiuChoose, 1);
        root.Children.Add(_aiuChoose);
        _aiuPage.Children.Add(root);
        AiuRenderCards();
    }

    Border AiuButton(string glyph, string tip, Action click)
    {
        var g = new TextBlock { Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 12, Foreground = Frozen(AiuSoft), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        var b = new Border { Width = 28, Height = 26, CornerRadius = new CornerRadius(_cyber ? 0 : 6), Background = Brushes.Transparent, Child = g, Cursor = Cursors.Hand, ToolTip = tip };
        b.MouseEnter += (_, _) => { b.Background = Frozen(A(AiuInk, 0x12)); g.Foreground = Frozen(AiuInk); };
        b.MouseLeave += (_, _) => { b.Background = Brushes.Transparent; g.Foreground = Frozen(AiuSoft); };
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); click(); };
        return b;
    }

    TextBlock AiuText(string text, double size, Color c, bool mono = false, FontWeight? weight = null)
    {
        var t = new TextBlock
        {
            Text = text, FontSize = size, Foreground = Frozen(c), FontFamily = ThemeText, FontWeight = weight ?? FontWeights.Normal,
            TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center,
        };
        if (mono) System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular); // (figures keep their width)
        return t;
    }

    // ───────────── the cards ─────────────

    void AiuRenderCards()
    {
        if (_aiuCards == null || _aiuChoose?.Visibility == Visibility.Visible) return;
        _aiuDrawn = AiuSnapshot();
        if (AiuRenderAlt()) return; // (Pace or Cost: NotchWindow.AiUsageViews)
        _aiuCards.Children.Clear();
        var shown = AiLimits.Providers.Where(p => AiLimits.Shown(p.Id)).ToList();
        if (shown.Count == 0)
        {
            _aiuCards.Columns = 1;
            _aiuCards.Children.Add(AiuEmpty(Loc.T("Pixo reads the Claude Code and Codex sign-ins on this PC, and nothing else. None is here yet: sign in to one of them, or pick one in Choose.")));
            return;
        }
        // the provider closest to a limit first
        var at = DateTime.UtcNow;
        shown = shown.OrderByDescending(p => AiLimits.Cached(p.Id).Last is { } lr && lr.Windows.Count > 0 ? lr.Windows.Max(w => AiuRisk(w, lr.ReadAt, at)) : -1).ToList();
        _aiuCards.Columns = shown.Count;
        for (int i = 0; i < shown.Count; i++)
        {
            var card = AiuCard(shown[i].Id, shown[i].Name);
            if (_cyber) card.Margin = new Thickness(i == 0 ? 0 : 4, 0, i == shown.Count - 1 ? 0 : 4, 0);
            else
            {
                card.Padding = new Thickness(i == 0 ? 0 : 12, 0, i == shown.Count - 1 ? 0 : 12, 0);
                if (i > 0) card.BorderThickness = new Thickness(1, 0, 0, 0);
            }
            _aiuCards.Children.Add(card);
        }
    }

    Border AiuCard(string id, string name)
    {
        var state = AiLimits.Cached(id);
        var r = state.Last;
        var now = DateTime.UtcNow;
        bool stale = r == null || (now - r.ReadAt).TotalMinutes > 15 || state.Error != null;
        var body = new StackPanel();

        var titleRow = new DockPanel { Margin = new Thickness(0, 0, 0, 3) };
        if (id == "claude" && r != null && AiLimits.CostNow is { } spent)
        {
            // the limits fill the card: today's cost waits on the title row, the week in its tooltip
            var today = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            today.Children.Add(AiuText(spent.TodayUsd.ToString("$#,0.00", System.Globalization.CultureInfo.InvariantCulture), 12, AiuInk, mono: true, weight: FontWeights.Medium));
            today.Children.Add(AiuText(Loc.T("today"), 10.5, AiuSoft).Also(t => t.Margin = new Thickness(5, 1, 0, 0)));
            today.ToolTip = string.Format(Loc.T("{0} tokens"), AiuTokens(spent.TodayTokens)) + "\n"
                + string.Format(Loc.T("{0} in 7 days · {1} tokens"), spent.WeekUsd.ToString("$#,0.00", System.Globalization.CultureInfo.InvariantCulture), AiuTokens(spent.WeekTokens));
            DockPanel.SetDock(today, Dock.Right);
            titleRow.Children.Add(today);
        }
        titleRow.Children.Add(AiuText(Cap(name), _cyber ? 10 : 13, AiuInk, weight: FontWeights.SemiBold));
        if (r?.Plan is { } plan)
            titleRow.Children.Add(AiuText(Cap(plan), 10.5, AiuSoft).Also(t => { t.Margin = new Thickness(6, 1, 4, 0); t.ToolTip = plan; }));
        body.Children.Add(titleRow);

        if (r != null && r.Windows.Count > 0)
        {
            var ordered = r.Windows.OrderByDescending(w => AiuRisk(w, r.ReadAt, now)).ToList();
            body.Children.Add(AiuFront(id, ordered[0], r.ReadAt, now, stale));
            foreach (var w in ordered.Skip(1))
                body.Children.Add(AiuMini(id, w, r.ReadAt, now, stale));
        }
        // what went wrong, or how old the numbers are (they stay, dimmed, until a new answer comes)
        string? note = state.Error != null && r == null ? Loc.T(state.Error)
            : r != null && stale ? string.Format(Loc.T("Updated {0} ago"), AiuAgo(now - r.ReadAt)) + (state.Error != null ? " · " + Loc.T(state.Error) : "")
            : null;
        if (note != null)
        {
            var t = AiuText(note, 10.5, AiuSoft); // (a note, not an alarm: quiet like the rest)
            t.TextWrapping = TextWrapping.Wrap;
            t.Margin = new Thickness(0, 2, 0, 0);
            body.Children.Add(t);
        }

        if (id == "claude" && r == null && AiLimits.CostNow is { } c)
        {
            // what it cost: today's figure is the card's one big number (bigger still when there are no limits to show),
            // the week under it in a quiet line
            static string Usd(double v) => v.ToString("$#,0.00", System.Globalization.CultureInfo.InvariantCulture);
            bool hero = r == null;
            var cost = new StackPanel { Margin = new Thickness(0, hero ? 12 : 6, 0, 0), ToolTip = Loc.T("What Claude Code used on this PC, from its own logs, at Anthropic's list prices") };
            var today = new StackPanel { Orientation = Orientation.Horizontal };
            today.Children.Add(AiuText(Usd(c.TodayUsd), hero ? 24 : 15, AiuInk, mono: true, weight: hero ? FontWeights.Light : FontWeights.Medium));
            today.Children.Add(AiuText(Loc.T("today"), 10.5, AiuSoft).Also(t => { t.VerticalAlignment = VerticalAlignment.Bottom; t.Margin = new Thickness(6, 0, 0, hero ? 5 : 2); }));
            cost.Children.Add(today);
            cost.Children.Add(AiuText(string.Format(Loc.T("{0} tokens"), AiuTokens(c.TodayTokens)), 10.5, AiuSoft, mono: true));
            cost.Children.Add(AiuText(string.Format(Loc.T("{0} in 7 days · {1} tokens"), Usd(c.WeekUsd), AiuTokens(c.WeekTokens)), 10.5, AiuSoft, mono: true).Also(t => t.Margin = new Thickness(0, hero ? 8 : 4, 0, 0)));
            body.Children.Add(cost);
        }

        var card = new Border
        {
            Child = new ScrollViewer { Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false },
            Padding = new Thickness(8, 2, 8, 2), Margin = new Thickness(0, 7, 0, 0), BorderThickness = new Thickness(_cyber ? 1 : 0),
            Background = _cyber ? Frozen(Color.FromArgb(0xA6, 0x02, 0x08, 0x0C)) : Brushes.Transparent,
            BorderBrush = Frozen(_cyber ? A(CyCyan, 0x50) : AiuLine),
        };
        if (_cyber) NeonCorner(card, 7, 0);
        return card;
    }

    /// <summary>How close a limit is to running out: where it ends up at this pace (past the limit: first), else how much is used.</summary>
    static double AiuRisk(AiLimits.Window w, DateTime readAt, DateTime now)
    {
        var (atReset, limitAt) = AiLimits.Pace(w, readAt, now);
        return limitAt != null ? 1000 + w.Used : atReset ?? w.Used;
    }

    Color AiuLevel(double used) => used >= 90 ? AiuHot : used >= 70 ? AiuWarm : AiuAcc;

    // the gauges' last values: drawn again (each answer, each minute), a ring glides from where it was, not from empty
    readonly Dictionary<string, double> _aiuGaugeAt = new();

    Controls.RingGauge AiuRing(string key, double used, double size, bool fine)
    {
        double v = Math.Clamp(used / 100, 0, 1);
        var ring = new Controls.RingGauge { Width = size, Height = size, Soft = true, Fine = fine, RingBrush = Frozen(AiuLevel(used)), Value = _aiuGaugeAt.TryGetValue(key, out var was) ? was : 0 };
        _aiuGaugeAt[key] = v;
        if (ReduceMotion) ring.Value = v; else ring.Loaded += (_, _) => ring.AnimateTo(v);
        return ring;
    }

    // One repeating mask keeps the ticks aligned while the fill moves, at either card width.
    FrameworkElement AiuMeter(string key, double used)
    {
        var ticks = new DrawingBrush(new GeometryDrawing(Brushes.White, null, new RectangleGeometry(new Rect(0, 0, 3, 10), 1, 1)))
        {
            ViewboxUnits = BrushMappingMode.Absolute, Viewbox = new Rect(0, 0, 4.5, 10),
            ViewportUnits = BrushMappingMode.Absolute, Viewport = new Rect(0, 0, 4.5, 10), TileMode = TileMode.Tile,
        };
        double value = Math.Clamp(used / 100, 0, 1);
        var fill = new ScaleTransform(value, 1);
        var meter = new Border
        {
            Height = 10, Margin = new Thickness(0, 3, 0, 6), Background = Frozen(A(AiuInk, 0x2D)), OpacityMask = Frozen(ticks),
            Child = new Border { Background = Frozen(AiuLevel(used)), RenderTransform = fill },
        };
        double previous = _aiuGaugeAt.GetValueOrDefault(key);
        _aiuGaugeAt[key] = value;
        if (!ReduceMotion && previous != value)
            meter.Loaded += (_, _) => fill.BeginAnimation(ScaleTransform.ScaleXProperty,
                new DoubleAnimation(previous, value, TimeSpan.FromMilliseconds(350)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut }, FillBehavior = FillBehavior.Stop });
        return meter;
    }

    FrameworkElement AiuFront(string id, AiLimits.Window w, DateTime readAt, DateTime now, bool stale)
    {
        var panel = new StackPanel { Opacity = stale ? 0.55 : 1 };
        var headline = new DockPanel();
        var remaining = AiuText(string.Format(Loc.T("{0:0}% left"), Math.Max(0, 100 - w.Used)), 11, AiuSoft, mono: true);
        DockPanel.SetDock(remaining, Dock.Right);
        headline.Children.Add(remaining);
        headline.Children.Add(AiuText($"{w.Used:0}%", 26, w.Used >= 70 ? AiuLevel(w.Used) : AiuInk, mono: true, weight: FontWeights.SemiBold));
        headline.Children.Add(AiuText(Loc.T(w.Label), 11, AiuSoft).Also(t => { t.Margin = new Thickness(6, 2, 4, 0); t.ToolTip = t.Text; }));
        panel.Children.Add(headline);
        panel.Children.Add(AiuMeter(id + "|" + w.Label, w.Used));

        bool resets = w.ResetsAt is { } reset && reset > now;
        var time = new DockPanel();
        var value = AiuText(resets ? AiuIn(w.ResetsAt!.Value - now) : $"{w.Used:0}%", 12, AiuInk, mono: true, weight: FontWeights.SemiBold);
        DockPanel.SetDock(value, Dock.Right);
        time.Children.Add(value);
        time.Children.Add(AiuText(resets ? Loc.T("Resets in") : Loc.T("Used"), 11, AiuSoft));
        panel.Children.Add(time);
        var (atReset, limitAt) = AiLimits.Pace(w, readAt, now);
        if (AiLimits.Projection && (limitAt != null || atReset != null))
        {
            string projection = limitAt is { } at
                ? string.Format(Loc.T("Limit around {0}"), at.ToLocalTime().ToString(at.ToLocalTime().Date == DateTime.Today ? "HH:mm" : "ddd HH:mm"))
                : string.Format(Loc.T("On pace for {0:0}% at reset"), atReset);
            panel.Children.Add(AiuText(projection, 10.5, limitAt != null ? AiuWarm : AiuSoft).Also(t => { t.TextWrapping = TextWrapping.Wrap; t.Margin = new Thickness(0, 2, 0, 0); }));
        }
        return new Border { Child = panel, BorderBrush = Frozen(AiuLine), BorderThickness = new Thickness(0, 0, 0, 1), Padding = new Thickness(0, 0, 0, 7), Margin = new Thickness(0, 0, 0, 4) };
    }

    /// <summary>Another limit of the same provider, in one line: a small ring, its name, how much is used and when it resets.</summary>
    FrameworkElement AiuMini(string id, AiLimits.Window w, DateTime readAt, DateTime now, bool stale)
    {
        var g = new Grid { Height = 22, Opacity = stale ? 0.55 : 1, Margin = new Thickness(0, 1, 0, 0) };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(22) });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.Children.Add(AiuRing(id + "|" + w.Label, w.Used, 16, fine: true).Also(r => r.HorizontalAlignment = HorizontalAlignment.Left));
        var name = AiuText(Loc.T(w.Label), 10.5, AiuInk);
        Grid.SetColumn(name, 1);
        g.Children.Add(name);
        var right = new TextBlock { FontFamily = ThemeText, FontSize = 10.5, VerticalAlignment = VerticalAlignment.Center };
        System.Windows.Documents.Typography.SetNumeralAlignment(right, FontNumeralAlignment.Tabular);
        right.Inlines.Add(new System.Windows.Documents.Run($"{w.Used:0}%") { Foreground = Frozen(w.Used >= 70 ? AiuLevel(w.Used) : AiuInk) });
        if (w.ResetsAt is { } reset && reset > now) right.Inlines.Add(new System.Windows.Documents.Run("  ·  " + AiuIn(reset - now)) { Foreground = Frozen(AiuSoft) });
        Grid.SetColumn(right, 2);
        g.Children.Add(right);
        var (atReset, limitAt) = AiLimits.Pace(w, readAt, now);
        if (!AiLimits.Projection) { limitAt = null; atReset = null; }
        g.ToolTip = string.Format(Loc.T("{0:0}% left"), Math.Max(0, 100 - w.Used))
            + (limitAt is { } at ? " · " + string.Format(Loc.T("Limit around {0}"), at.ToLocalTime().ToString("ddd HH:mm")) : atReset is { } p ? " · " + string.Format(Loc.T("On pace for {0:0}% at reset"), p) : "");
        return g;
    }

    FrameworkElement AiuWindow(AiLimits.Window w, DateTime readAt, DateTime now, bool stale)
    {
        var st = new StackPanel { Margin = new Thickness(0, 0, 0, 5), Opacity = stale ? 0.55 : 1 };
        var top = new Grid();
        top.Children.Add(AiuText(Loc.T(w.Label), 11, AiuInk));
        var pct = AiuText($"{w.Used:0}%", 11, w.Used >= 90 ? AiuHot : w.Used >= 70 ? AiuWarm : AiuInk, mono: true, weight: FontWeights.Medium);
        pct.HorizontalAlignment = HorizontalAlignment.Right;
        top.Children.Add(pct);
        st.Children.Add(top);
        // the bar: accent, orange from 70 %, red from 90 %; faint behind it, where it will be at reset at this pace
        // (red to the end when that pace reaches the limit first)
        double f = Math.Clamp(w.Used / 100, 0, 1);
        var fill = new Rectangle { RadiusX = 1.5, RadiusY = 1.5, HorizontalAlignment = HorizontalAlignment.Stretch, RenderTransform = new ScaleTransform(f, 1), Fill = Frozen(w.Used >= 90 ? AiuHot : w.Used >= 70 ? AiuWarm : AiuAcc) };
        var bar = new Grid { Height = 3, Margin = new Thickness(0, 3, 0, 2), Children = { new Rectangle { RadiusX = 1.5, RadiusY = 1.5, Fill = Frozen(A(AiuInk, 0x1C)) } } };
        var (ahead, runsOut) = AiLimits.Pace(w, readAt, now);
        if (AiLimits.Projection && (ahead is > 0 || runsOut != null))
            bar.Children.Add(new Rectangle
            {
                RadiusX = 1.5, RadiusY = 1.5, HorizontalAlignment = HorizontalAlignment.Stretch,
                RenderTransform = new ScaleTransform(runsOut != null ? 1 : Math.Clamp(ahead!.Value / 100, f, 1), 1),
                Fill = Frozen(runsOut != null ? A(AiuHot, 0x60) : A(AiuInk, 0x40)),
            });
        bar.Children.Add(fill);
        st.Children.Add(bar);
        var parts = new List<string>();
        if (w.ResetsAt is { } reset && reset > now) parts.Add(string.Format(Loc.T("in {0}"), AiuIn(reset - now)));
        parts.Add(string.Format(Loc.T("{0:0}% left"), Math.Max(0, 100 - w.Used)));
        st.Children.Add(AiuText(string.Join(" · ", parts), 10, AiuSoft));
        var (atReset, limitAt) = AiLimits.Pace(w, readAt, now);
        if (atReset is { } p) st.Children.Add(AiuText(string.Format(Loc.T("On pace for {0:0}% at reset"), p), 10, A(AiuSoft, 0xB0)));
        else if (limitAt is { } at) st.Children.Add(AiuText(string.Format(Loc.T("Limit around {0}"), at.ToLocalTime().ToString(at.ToLocalTime().Date == DateTime.Today ? "HH:mm" : "ddd HH:mm")), 10, AiuWarm));
        return st;
    }

    static string AiuTokens(long n) => n switch
    {
        >= 1_000_000_000 => $"{n / 1e9:0.0}B",
        >= 1_000_000 => $"{n / 1e6:0.0}M",
        >= 1_000 => $"{n / 1e3:0.0}K",
        _ => n.ToString(),
    };

    static string AiuIn(TimeSpan t) => t.TotalDays >= 1 ? $"{(int)t.TotalDays} d {t.Hours} h" : t.TotalHours >= 1 ? $"{(int)t.TotalHours} h {t.Minutes} min" : $"{Math.Max(1, t.Minutes)} min";
    static string AiuAgo(TimeSpan t) => t.TotalDays >= 1 ? $"{(int)t.TotalDays} d" : t.TotalHours >= 1 ? $"{(int)t.TotalHours} h" : $"{Math.Max(1, (int)t.TotalMinutes)} min";

    // ───────────── choose ─────────────

    void AiuShowChoose(bool on)
    {
        if (_aiuChoose == null || _aiuCards == null) return;
        _aiuChoose.Children.Clear();
        _aiuChoose.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        _aiuCards.Visibility = on ? Visibility.Collapsed : Visibility.Visible;
        if (_aiuAlt != null && on) _aiuAlt.Visibility = Visibility.Collapsed;
        if (!on) { AiuRenderCards(); AiuRefresh(); return; }
        Border CheckBoxFrame(TextBlock mark)
        {
            mark.FontSize = 10;
            mark.HorizontalAlignment = HorizontalAlignment.Center;
            return new Border
            {
                Child = mark, BorderBrush = Frozen(A(AiuInk, 0x50)), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(_cyber ? 0 : 4),
                Width = 16, Height = 16, Margin = new Thickness(0, 0, 8, 0),
            };
        }
        var list = new StackPanel { Margin = new Thickness(0, 8, 0, 0) };
        list.Children.Add(AiuText(Loc.T("Show the limits of"), 12, AiuInk, weight: FontWeights.SemiBold).Also(t => t.Margin = new Thickness(0, 0, 0, 6)));
        foreach (var (id, name) in AiLimits.Providers)
        {
            bool shown = AiLimits.Shown(id), found = AiLimits.Found(id);
            var check = new TextBlock { Text = shown ? "" : "", FontFamily = (FontFamily)FindResource("IconFont"), Foreground = Frozen(AiuAcc), VerticalAlignment = VerticalAlignment.Center };
            var row = new Grid { Height = 28, Background = Brushes.Transparent, Cursor = Cursors.Hand };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.Children.Add(CheckBoxFrame(check));
            var label = AiuText(name, 11.5, AiuInk);
            var sub = AiuText(found ? Loc.T("signed in on this PC") : Loc.T("not found on this PC"), 11, AiuSoft);
            var texts = new DockPanel { Children = { label, sub.Also(s => { s.Margin = new Thickness(8, 1, 4, 0); s.HorizontalAlignment = HorizontalAlignment.Right; }) } };
            Grid.SetColumn(texts, 1);
            row.Children.Add(texts);
            row.MouseEnter += (_, _) => row.Background = Frozen(A(AiuInk, 0x0C));
            row.MouseLeave += (_, _) => row.Background = Brushes.Transparent;
            row.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                FeelSound(Services.Sfx.Cue.Tap);
                AiLimits.SetShown(id, !AiLimits.Shown(id));
                check.Text = AiLimits.Shown(id) ? "" : "";
            };
            list.Children.Add(row);
        }
        // the option: the bars and the chart show where each limit is heading
        list.Children.Add(AiuText(Loc.T("Options"), 12, AiuInk, weight: FontWeights.SemiBold).Also(t => t.Margin = new Thickness(0, 10, 0, 4)));
        var projCheck = new TextBlock { Text = AiLimits.Projection ? "\uE73E" : "", FontFamily = (FontFamily)FindResource("IconFont"), Foreground = Frozen(AiuAcc), VerticalAlignment = VerticalAlignment.Center };
        var projRow = new Grid { Height = 28, Background = Brushes.Transparent, Cursor = Cursors.Hand };
        projRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        projRow.ColumnDefinitions.Add(new ColumnDefinition());
        projRow.Children.Add(CheckBoxFrame(projCheck));
        var projText = AiuText(Loc.T("Show where each limit is heading at this pace"), 11.5, AiuInk);
        Grid.SetColumn(projText, 1);
        projRow.Children.Add(projText);
        projRow.MouseEnter += (_, _) => projRow.Background = Frozen(A(AiuInk, 0x0C));
        projRow.MouseLeave += (_, _) => projRow.Background = Brushes.Transparent;
        projRow.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); AiLimits.SetProjection(!AiLimits.Projection); projCheck.Text = AiLimits.Projection ? "\uE73E" : ""; };
        list.Children.Add(projRow);
        var done = new Border
        {
            Child = AiuText(Loc.T("Done"), 11, AiuInk, weight: FontWeights.Medium), Padding = new Thickness(12, 4, 12, 5), Margin = new Thickness(0, 4, 0, 0),
            CornerRadius = new CornerRadius(_cyber ? 0 : 8), Background = Frozen(A(AiuAcc, 0x36)), HorizontalAlignment = HorizontalAlignment.Right, Cursor = Cursors.Hand,
        };
        done.MouseLeftButtonUp += (_, e) => { e.Handled = true; AiuShowChoose(false); };
        done.VerticalAlignment = VerticalAlignment.Top;
        _aiuChoose.Children.Add(done);
        Panel.SetZIndex(done, 1);
        _aiuChoose.Children.Add(new ScrollViewer { Content = list, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false });
    }
}
