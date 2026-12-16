using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The AI usage page's three views (the switch on its top left, remembered):
///  • Limits: a card per provider; each bar also shows, faintly, where it will be when it resets at the pace so far
///    (red to the end when that pace runs into the limit first);
///  • Pace: one limit as a chart, from the start of its window to its reset: what you used, drawn from your readings,
///    and a dashed line on to the reset at the pace so far, with the point where it would hit the limit. It opens on
///    the limit closest to running out; the chips pick another. Above it, the answer in one line;
///  • Cost: per-provider usage, today large, the week under it; the last 7 days as bars (today in the accent) and
///    the week split by model.
/// The charts are drawn in one pass each (no shapes per point), only when the page shows or a reading arrives.
/// </summary>
public partial class NotchWindow
{
    Grid? _aiuAlt;
    StackPanel? _aiuSwitch;
    string? _aiuPaceKey;

    static readonly (string Key, string Name)[] AiuViews = { ("limits", "Limits"), ("pace", "Pace"), ("cost", "Cost") };

    /// <summary>Limits · Pace · Cost: one track, the view you're on lit.</summary>
    FrameworkElement AiuViewSwitch()
    {
        _aiuSwitch = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var (key, name) in AiuViews)
        {
            bool on = AiLimits.View == key;
            var t = AiuText(Cap(Loc.T(name)), _cyber ? 10 : 12, on ? AiuInk : AiuSoft, weight: on ? FontWeights.SemiBold : FontWeights.Normal);
            var b = new Border
            {
                Child = t, Padding = new Thickness(3, 0, 3, 2), Margin = new Thickness(0, 0, 14, 0), Cursor = Cursors.Hand,
                Background = Brushes.Transparent, BorderThickness = new Thickness(0, 0, 0, 2), BorderBrush = on ? Frozen(AiuAcc) : Brushes.Transparent,
            };
            if (!on)
            {
                b.MouseEnter += (_, _) => t.Foreground = Frozen(AiuInk);
                b.MouseLeave += (_, _) => t.Foreground = Frozen(AiuSoft);
            }
            string k = key;
            b.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                if (AiLimits.View == k) return;
                FeelSound(Services.Sfx.Cue.Tap);
                AiLimits.SetView(k);
                RebuildAiUsagePage(); // (the switch, and the view under it)
            };
            _aiuSwitch.Children.Add(b);
        }
        _aiuSwitch.HorizontalAlignment = HorizontalAlignment.Left;
        return _aiuSwitch;
    }

    /// <summary>The view the switch picked, in place of the cards (Limits are the cards themselves).</summary>
    bool AiuRenderAlt()
    {
        if (_aiuAlt == null || _aiuCards == null) return false;
        var view = AiLimits.View;
        bool alt = view != "limits";
        _aiuAlt.Visibility = alt ? Visibility.Visible : Visibility.Collapsed;
        _aiuCards.Visibility = alt ? Visibility.Collapsed : Visibility.Visible;
        if (!alt) return false;
        _aiuAlt.Children.Clear();
        _aiuAlt.Children.Add(view == "pace" ? AiuPaceView() : AiuCostView());
        return true;
    }

    // ───────────── Pace ─────────────

    /// <summary>Every limit with a reading, the one closest to running out first.</summary>
    List<(string Key, string Name, AiLimits.Reading R, AiLimits.Window W, double Projected)> AiuLimits()
    {
        var now = DateTime.UtcNow;
        var list = new List<(string, string, AiLimits.Reading, AiLimits.Window, double)>();
        foreach (var (id, name) in AiLimits.Providers)
        {
            if (!AiLimits.Shown(id) || AiLimits.Cached(id).Last is not { } r) continue;
            foreach (var w in r.Windows)
            {
                if (w.ResetsAt == null || w.Hours <= 0) continue;
                double proj = AiuProject(w, now) ?? w.Used;
                list.Add(($"{id}|{w.Label}", $"{name} · {Loc.T(w.Label)}", r, w, proj));
            }
        }
        return list.OrderByDescending(x => x.Item5).ToList();
    }

    /// <summary>Where a limit will be when it resets, at the pace since its window began (null: too early to say).</summary>
    static double? AiuProject(AiLimits.Window w, DateTime now)
    {
        if (w.ResetsAt is not { } reset || w.Hours <= 0 || w.Used <= 0) return null;
        var start = reset - TimeSpan.FromHours(w.Hours);
        double elapsed = (now - start).TotalHours;
        if (elapsed < w.Hours * 0.05) return null;
        return w.Used * w.Hours / elapsed;
    }

    FrameworkElement AiuPaceView()
    {
        var limits = AiuLimits();
        if (limits.Count == 0) return AiuEmpty(Loc.T("No limits to chart yet: they show once a provider answers"));
        var pick = limits.FirstOrDefault(l => l.Key == _aiuPaceKey);
        if (pick.Key == null) pick = limits[0];
        var now = DateTime.UtcNow;
        var root = new Grid { Margin = new Thickness(0, 7, 0, 0) };
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition());

        // the limits to choose from (the riskiest first)
        var chips = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 6) };
        foreach (var l in limits)
        {
            bool on = l.Key == pick.Key;
            var t = AiuText(l.Name, 10.5, on ? AiuInk : AiuSoft, weight: on ? FontWeights.Medium : FontWeights.Normal);
            var c = new Border { Child = t, ToolTip = l.Name, Padding = new Thickness(6, 3, 6, 4), Margin = new Thickness(0, 0, 4, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 7), Cursor = Cursors.Hand, Background = on ? Frozen(A(AiuAcc, 0x36)) : Brushes.Transparent };
            string key = l.Key;
            c.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (_aiuPaceKey == key) return; _aiuPaceKey = key; FeelSound(Services.Sfx.Cue.Tap); AiuRenderAlt(); };
            if (on) c.Loaded += (_, _) => c.BringIntoView();
            chips.Children.Add(c);
        }
        var strip = new ScrollViewer { Content = chips, Focusable = false, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled };
        strip.PreviewMouseWheel += (_, e) =>
        {
            if (strip.ScrollableWidth <= 0) return;
            strip.ScrollToHorizontalOffset(strip.HorizontalOffset - e.Delta * 0.5);
            e.Handled = true;
        };
        root.Children.Add(strip);

        // the answer, in one line: where it ends up, or when it runs out
        var w = pick.W;
        var reset = w.ResetsAt!.Value;
        double? proj = AiLimits.Projection ? AiuProject(w, now) : null;
        var start = reset - TimeSpan.FromHours(w.Hours);
        DateTime? limitAt = proj > 100 ? start + TimeSpan.FromHours((now - start).TotalHours * 100 / Math.Max(0.01, w.Used)) : null;
        var answer = new DockPanel { Margin = new Thickness(0, 0, 0, 4) };
        var big = new StackPanel { Orientation = Orientation.Horizontal };
        if (limitAt is { } la && la < reset)
        {
            big.Children.Add(AiuText(AiuWhen(la), 20, AiuHot, mono: true, weight: FontWeights.SemiBold));
            big.Children.Add(AiuText(Loc.T("the limit, at this pace"), 10.5, AiuSoft).Also(t => { t.VerticalAlignment = VerticalAlignment.Bottom; t.Margin = new Thickness(8, 0, 0, 4); }));
        }
        else
        {
            big.Children.Add(AiuText(proj is { } p ? $"{p:0}%" : $"{w.Used:0}%", 20, AiuInk, mono: true, weight: FontWeights.SemiBold));
            big.Children.Add(AiuText(proj != null ? Loc.T("at reset, if you keep this pace") : Loc.T("used so far"), 10.5, AiuSoft).Also(t => { t.VerticalAlignment = VerticalAlignment.Bottom; t.Margin = new Thickness(8, 0, 0, 4); }));
        }
        var side = AiuText(string.Format(Loc.T("{0:0}% now · resets in {1}"), w.Used, AiuIn(reset - now)), 10.5, AiuSoft, mono: true);
        side.HorizontalAlignment = HorizontalAlignment.Right;
        side.VerticalAlignment = VerticalAlignment.Bottom;
        side.Margin = new Thickness(0, 0, 0, 4);
        DockPanel.SetDock(side, Dock.Right);
        answer.Children.Add(side);
        answer.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, 0, 6, 0), Child = big });
        Grid.SetRow(answer, 1);
        root.Children.Add(answer);

        var points = AiLimits.History(pick.Key.Split('|')[0], w.Label, start);
        var chart = new PaceChart
        {
            Start = start, Reset = reset, Now = now, Used = w.Used, Projected = proj, LimitAt = limitAt, Points = points,
            Ink = AiuInk, Soft = AiuSoft, Line = AiuLine, Accent = AiuAcc, Hot = AiuHot, Font = ThemeText,
        };
        Grid.SetRow(chart, 2);
        root.Children.Add(chart);
        return root;
    }

    static string AiuWhen(DateTime utc)
    {
        var t = utc.ToLocalTime();
        return t.Date == DateTime.Today ? t.ToString("HH:mm", CultureInfo.CurrentCulture) : t.ToString("ddd HH:mm", CultureInfo.CurrentCulture);
    }

    TextBlock AiuEmpty(string text) => new()
    {
        Text = text, FontFamily = ThemeText, FontSize = 12, Foreground = Frozen(AiuSoft), TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(36, 0, 36, 0),
    };

    /// <summary>
    /// One limit's window, drawn once: a hairline at 50 %, the limit at 100 % (dashed), what was used as a line with a
    /// light fill under it, the pace on to the reset as a dashed line (red where it passes the limit, a dot where it
    /// meets it), and the times under it: when the window began, now, when it resets.
    /// </summary>
    sealed class PaceChart : FrameworkElement
    {
        public DateTime Start, Reset, Now;
        public double Used;
        public double? Projected;
        public DateTime? LimitAt;
        public List<(DateTime At, double Used)> Points = new();
        public Color Ink, Soft, Line, Accent, Hot;
        public FontFamily Font = new("Segoe UI");

        static Pen P(Color c, double w, bool dash = false) { var p = new Pen(new SolidColorBrush(c), w) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round }; if (dash) p.DashStyle = new DashStyle(new[] { 3.0, 3.0 }, 0); p.Freeze(); return p; }
        static Color A(Color c, byte a) => Color.FromArgb(a, c.R, c.G, c.B);

        protected override void OnRender(DrawingContext dc)
        {
            double w = ActualWidth, h = ActualHeight;
            if (w < 40 || h < 30) return;
            const double bottom = 14, right = 34;
            double ph = h - bottom, pw = w - right;
            double top = Math.Max(100, Math.Min(Projected ?? Used, 160)) * 1.06;
            double span = Math.Max(1, (Reset - Start).TotalSeconds);
            double X(DateTime t) => Math.Clamp((t - Start).TotalSeconds / span, 0, 1) * pw;
            double Y(double v) => ph - Math.Clamp(v, 0, top) / top * ph;
            double dip = VisualTreeHelper.GetDpi(this).PixelsPerDip;
            FormattedText Txt(string s, Color c, double size = 9.5) => new(s, CultureInfo.CurrentCulture, FlowDirection.LeftToRight, new Typeface(Font, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal), size, new SolidColorBrush(c), dip);

            // the scale: 50 % a hairline, the limit dashed and named
            dc.DrawLine(P(A(Ink, 0x12), 1), new Point(0, Y(50)), new Point(pw, Y(50)));
            dc.DrawLine(P(A(Ink, 0x40), 1, dash: true), new Point(0, Y(100)), new Point(pw, Y(100)));
            dc.DrawLine(P(A(Ink, 0x18), 1), new Point(0, ph), new Point(pw, ph));
            var lim = Txt("100%", Soft);
            dc.DrawText(lim, new Point(pw + 6, Y(100) - lim.Height / 2));
            var half = Txt("50%", A(Soft, 0x90));
            dc.DrawText(half, new Point(pw + 6, Y(50) - half.Height / 2));

            // what was used: from 0 when the window began, through every reading, to now
            var pts = new List<Point> { new(0, Y(0)) };
            foreach (var (at, u) in Points.OrderBy(p => p.At)) if (at > Start && at < Now) pts.Add(new Point(X(at), Y(u)));
            pts.Add(new Point(X(Now), Y(Used)));
            var area = new StreamGeometry();
            using (var g = area.Open())
            {
                g.BeginFigure(new Point(0, ph), true, true);
                foreach (var p in pts) g.LineTo(p, true, true);
                g.LineTo(new Point(X(Now), ph), true, true);
            }
            area.Freeze();
            dc.DrawGeometry(new SolidColorBrush(A(Accent, 0x1E)), null, area);
            var line = new StreamGeometry();
            using (var g = line.Open())
            {
                g.BeginFigure(pts[0], false, false);
                for (int i = 1; i < pts.Count; i++) g.LineTo(pts[i], true, true);
            }
            line.Freeze();
            dc.DrawGeometry(null, P(Accent, 1.6), line);

            // the pace on to the reset
            var nowPt = new Point(X(Now), Y(Used));
            if (Projected is { } proj)
            {
                if (LimitAt is { } la && la < Reset)
                {
                    var hit = new Point(X(la), Y(100));
                    dc.DrawLine(P(A(Hot, 0xC0), 1.4, dash: true), nowPt, hit);
                    dc.DrawLine(P(A(Hot, 0x50), 1.2, dash: true), hit, new Point(pw, Y(proj)));
                    dc.DrawEllipse(new SolidColorBrush(Hot), null, hit, 3, 3);
                }
                else dc.DrawLine(P(A(Ink, 0x90), 1.4, dash: true), nowPt, new Point(pw, Y(proj)));
            }
            // now: a dot on the line, a hairline down to the times
            dc.DrawLine(P(A(Ink, 0x22), 1), new Point(nowPt.X, nowPt.Y + 4), new Point(nowPt.X, ph));
            dc.DrawEllipse(new SolidColorBrush(Accent), new Pen(new SolidColorBrush(Color.FromArgb(0xFF, 0x0A, 0x0A, 0x0A)), 1.5), nowPt, 3.2, 3.2);

            // the times: when it began, now, when it resets
            string Fmt(DateTime t) { var l = t.ToLocalTime(); return (Reset - Start).TotalHours > 24 ? l.ToString("ddd", CultureInfo.CurrentCulture) : l.ToString("HH:mm", CultureInfo.CurrentCulture); }
            var s0 = Txt(Fmt(Start), Soft); dc.DrawText(s0, new Point(0, ph + 2));
            var s1 = Txt(Fmt(Reset), Soft); dc.DrawText(s1, new Point(pw - s1.Width, ph + 2));
            var sn = Txt(Loc.T("now"), Ink);
            double nx = Math.Clamp(nowPt.X - sn.Width / 2, s0.Width + 6, pw - s1.Width - sn.Width - 6);
            if (nx > s0.Width + 4 && nx + sn.Width < pw - s1.Width - 4) dc.DrawText(sn, new Point(nx, ph + 2));
        }
    }

    // ───────────── Cost ─────────────

    string _costProvider = "all";
    bool _costToday, _costChart;
    static string UsageTip(IEnumerable<UsageLedger.Entry> rows)
    {
        var summary = UsageLedger.Sum(rows);
        if (summary.Tokens == 0) return "No usage recorded for this period.";
        return $"{summary.Tokens:N0} tokens · {summary.Amount}\n" +
            $"Input {rows.Sum(x => x.Input):N0} · Output {rows.Sum(x => x.Output):N0}\n" +
            $"Cache reads {rows.Sum(x => x.Cached):N0} · Writes {rows.Sum(x => x.Writes):N0}\n" +
            (summary.Missing ? "Unpriced usage excluded from dollars.\n" : "") +
            (!summary.HasPrice ? "No price available." : rows.All(x => x.Reported) ? "Provider-reported cost" :
                "API value estimate. Your bill may differ.");
    }

    FrameworkElement AiuCostView()
    {
        if (AiLimits.Rows is not { } data)
            return AiuEmpty(AiLimits.ScanFailed ? "Usage unavailable. Refresh to retry." : "Reading local usage…");
        var providers = AiLimits.CostProviders.Where(p => AiLimits.Shown(p.Id)).ToList();
        if (providers.Count == 0) return AiuEmpty("Choose a provider to see local usage. Browser chats don’t expose token counts.");
        if (!providers.Any(p => p.Id == _costProvider)) _costProvider = "all";
        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(33) });
        root.RowDefinitions.Add(new RowDefinition());
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(20) });
        Border Pick(string label, bool selected, Action select)
        {
            var item = new Border { Child = AiuText(label, 10.5, selected ? AiuInk : AiuSoft, weight: FontWeights.Medium),
                CornerRadius = new CornerRadius(_cyber ? 0 : 6), Background = selected ? Frozen(A(AiuAcc, 0x46)) : Brushes.Transparent,
                Padding = new Thickness(6, 3, 6, 4), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center };
            item.MouseLeftButtonUp += (_, e) => { e.Handled = true; select(); FeelSound(Services.Sfx.Cue.Tap); AiuRenderAlt(); };
            return item;
        }
        var tabs = new StackPanel { Orientation = Orientation.Horizontal };
        tabs.Children.Add(Pick(Loc.T("All"), _costProvider == "all", () => _costProvider = "all"));
        foreach (var p in providers)
            tabs.Children.Add(Pick(p.Name, p.Id == _costProvider, () => _costProvider = p.Id));
        root.Children.Add(new Viewbox { Child = tabs, Stretch = Stretch.Uniform, StretchDirection = StretchDirection.DownOnly,
            HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0,0,54,0) });
        var mode = Pick(_costChart ? "Models" : "Chart", false, () => { _costChart = !_costChart; _costToday = false; });
        mode.HorizontalAlignment = HorizontalAlignment.Right;
        root.Children.Add(mode);
        var today = DateTime.Today;
        var rows = data.Where(x => x.Day >= today.AddDays(-6) && x.Day <= today && providers.Any(p => p.Id == x.Provider)
            && (_costProvider == "all" || x.Provider == _costProvider)).ToList();
        var grid = new Grid();
        Grid.SetRow(grid,1);
        root.Children.Add(grid);
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(105) });
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        var totals = new StackPanel();
        foreach (bool daily in new[] { true, false })
        {
            var period = rows.Where(r => !daily || r.Day == today).ToArray();
            bool selected = _costToday == daily;
            var total = UsageLedger.Sum(period);
            var tile = new StackPanel();
            tile.Children.Add(AiuText(Loc.T(daily ? "Today" : "7 days"),10,selected ? AiuAcc : AiuSoft));
            tile.Children.Add(AiuText(total.Amount,17,AiuInk,true,FontWeights.SemiBold));
            tile.Children.Add(AiuText(total.Tokens == 0 ? "No records" : AiuTokens(total.Tokens) + " tokens",10,AiuSoft,true));
            var box = new Border { Child = tile, Padding = new Thickness(6,3,2,4), Height = 60, Margin = new Thickness(0,0,9,4),
                Background = selected ? Frozen(A(AiuInk,0x13)) : Brushes.Transparent, CornerRadius = new CornerRadius(_cyber ? 0 : 8),
                Cursor = Cursors.Hand, ToolTip = UsageTip(period) };
            box.MouseLeftButtonUp += (_,e) => { e.Handled = true; _costToday = daily; _costChart = false; AiuRenderAlt(); };
            totals.Children.Add(box);
        }
        grid.Children.Add(totals);
        FrameworkElement detail;
        var visible = rows.Where(x => !_costToday || x.Day == today).ToArray();
        if (visible.Length == 0)
            detail = AiuEmpty(_costToday ? "No recorded tokens today. Try 7 days." : "No local usage records this week. Web chats don’t report tokens here.");
        else if (_costChart)
        {
            var days = Enumerable.Range(-6,7).Select(i => today.AddDays(i)).Select(day =>
            {
                var amount = UsageLedger.Sum(rows.Where(x => x.Day == day));
                return (day,(double)amount.Usd,amount.Tokens);
            }).ToList();
            detail = new CostBars { Days = days, Ink = AiuInk, Soft = AiuSoft, Accent = AiuAcc, Font = ThemeText,
                ToolTip = string.Join("\n",days.Select(d => $"{d.day:ddd d}   {UsageLedger.Sum(rows.Where(x => x.Day == d.day)).Amount}   {d.Tokens:N0} tokens")) };
        }
        else
        {
            var models = new StackPanel();
            foreach (var group in visible.GroupBy(x => (x.Provider,x.Model)).OrderByDescending(g => g.Sum(x => x.Tokens)))
            {
                var amount = UsageLedger.Sum(group);
                string name = providers.First(p => p.Id == group.Key.Provider).Name;
                var line = new DockPanel { Margin = new Thickness(0,1,4,1) };
                var values = new StackPanel { HorizontalAlignment = HorizontalAlignment.Right };
                var cost = AiuText(amount.Amount,12,AiuInk,true,FontWeights.SemiBold);
                var count = AiuText(AiuTokens(amount.Tokens) + " tokens",10,AiuSoft,true);
                cost.HorizontalAlignment = count.HorizontalAlignment = HorizontalAlignment.Right;
                values.Children.Add(cost);
                values.Children.Add(count);
                DockPanel.SetDock(values,Dock.Right);
                line.Children.Add(values);
                var labels = new StackPanel { Margin = new Thickness(2,0,5,0) };
                labels.Children.Add(AiuText(name,10,AiuSoft));
                labels.Children.Add(AiuText(group.Key.Model,11.5,AiuInk,weight:FontWeights.Medium));
                line.Children.Add(labels);
                models.Children.Add(new Border { Child = line, ToolTip = name + " · " + group.Key.Model + "\n" + UsageTip(group),
                    Height = 32, Background = Brushes.Transparent, BorderThickness = new Thickness(0,0,0,1), BorderBrush = Frozen(AiuLine) });
            }
            detail = new ScrollViewer { Content = models, VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false };
        }
        Grid.SetColumn(detail,1);
        grid.Children.Add(detail);
        var note = AiuText(AiLimits.ScanFailed ? "Refresh failed · showing the last reading" :
            visible.Length == 0 ? "" :
            visible.All(x => x.Reported) ? "Provider-reported costs · hover for exact tokens" :
            visible.Any(x => x.Usd == null) ? "API estimates · — means unpriced · hover for exact tokens" :
            "Local logs · estimated API value · hover for exact tokens",10,AiuSoft);
        Grid.SetRow(note,2);
        root.Children.Add(note);
        return root;
    }

    /// <summary>Seven days of cost as bars: today in the accent, the others a quiet step; the day under each, the figure over the highest and over today.</summary>
    sealed class CostBars : FrameworkElement
    {
        public List<(DateTime Day, double Usd, long Tokens)> Days = new();
        public Color Ink, Soft, Accent;
        public FontFamily Font = new("Segoe UI");

        protected override void OnRender(DrawingContext dc)
        {
            double w = ActualWidth, h = ActualHeight;
            if (w < 40 || h < 30 || Days.Count == 0) return;
            double dip = VisualTreeHelper.GetDpi(this).PixelsPerDip;
            FormattedText Txt(string s, Color c, double size = 9.5) => new(s, CultureInfo.CurrentCulture, FlowDirection.LeftToRight, new Typeface(Font, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal), size, new SolidColorBrush(c), dip);
            const double label = 14, value = 14;
            double max = Math.Max(0.01, Days.Max(d => d.Usd)), slot = w / Days.Count, bw = Math.Min(22, slot * 0.6);
            int peak = Days.FindIndex(d => d.Usd == max);
            for (int i = 0; i < Days.Count; i++)
            {
                var (day, usd, _) = Days[i];
                bool today = i == Days.Count - 1;
                double bh = Math.Max(usd > 0 ? 2 : 1, usd / max * (h - label - value));
                double x = i * slot + (slot - bw) / 2, y = h - label - bh;
                var fill = new SolidColorBrush(today ? Accent : Color.FromArgb(usd > 0 ? (byte)0x38 : (byte)0x14, Ink.R, Ink.G, Ink.B));
                dc.DrawRoundedRectangle(fill, null, new Rect(x, y, bw, bh), Math.Min(3, bw / 2), Math.Min(3, bh / 2));
                var d = Txt(day.ToString("ddd", CultureInfo.CurrentCulture)[..Math.Min(2, day.ToString("ddd", CultureInfo.CurrentCulture).Length)], today ? Ink : Soft);
                dc.DrawText(d, new Point(x + bw / 2 - d.Width / 2, h - label + 2));
                if ((today || i == peak) && usd > 0)
                {
                    var v = Txt("$" + usd.ToString(usd >= 100 ? "#,0" : "0.0", CultureInfo.InvariantCulture), today ? Ink : Soft);
                    dc.DrawText(v, new Point(Math.Clamp(x + bw / 2 - v.Width / 2, 0, Math.Max(0,w - v.Width)), y - v.Height - 1));
                }
            }
        }
    }
}
