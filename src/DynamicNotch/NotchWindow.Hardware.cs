using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Hardware page (the System page's place, second after Tools in the old order): your PC on one sheet, every
/// reading updated on its own schedule.
///  • left, one row per part: CPU (a bar for every core, the clock, the heat, the load), memory (a bar, used of total;
///    resting on it shows the cache and the commit), GPU (its name, heat, load), network (down, up, this PC's local
///    address), battery (charging, time left, health, the draw) and the connection's ping;
///  • right, the apps doing the most, by CPU or by memory (click one, then click again to end it), and the drives.
/// Readings come off the UI thread only while the page is on screen. The rows are
/// made once and only their numbers and bars change, so nothing on the page is rebuilt while it runs.
/// </summary>
public partial class NotchWindow
{
    /// <summary>One part's tile: its name, a big number, a line of detail and a live graph of the last twelve samples.</summary>
    sealed class HwRow
    {
        public required Border Root;
        public required TextBlock Detail, Value, Side;
        public required System.Windows.Documents.Run Num, Unit;
        public required Path Line;
        public required TranslateTransform Slide;
        public required Canvas Graph;
        public readonly List<double> Hist = new();
        public double Top;                // the graph's top now: eases toward what the readings need (no jumps)
        public double Floor = 1;          // the graph's top at least this (0–1 parts: 1; speeds and pings grow with what's seen)
        public Color Ink;
    }

    Grid? _hwPage;
    string? _hwBuiltFor;
    readonly DispatcherTimer _hwTimer = new(DispatcherPriority.Background);
    readonly HardwareInfo _hw = new();
    // These meters own the intervals between samples. AI and strain reads must not reset them.
    readonly SystemMonitor _hwMeter = new();
    readonly HwPoll _hwTraffic = new();
    long _hwMeasuredAt;
    readonly AppLoad _appLoad = new();
    StrainService? _hwStrain;
    bool _hwBusy, _hwByMemory;
    int _hwGeneration;
    sealed class HwPoll
    {
        public bool Running;
        public long Due;
    }
    readonly HwPoll _hwSensors = new(), _hwDetails = new(), _hwPrograms = new(), _hwPower = new(), _hwNetwork = new();
    HwRow? _hwCpu, _hwRam, _hwGpu, _hwNet, _hwBat, _hwPing;
    StackPanel? _hwApps, _hwDrives;
    Border? _hwCpuTab, _hwMemTab;
    SystemSnapshot? _hwSnap;
    StrainService.Reading? _hwRead;
    HardwareInfo.Live? _hwLive;
    List<AppLoad.App> _hwAppList = new();
    readonly System.Collections.Concurrent.ConcurrentDictionary<string, ImageSource?> _hwIcons = new(StringComparer.OrdinalIgnoreCase);
    BatteryDetails? _hwBattery;
    ConnectionDetails? _hwConn;
    string? _hwArmed;            // the app a first click picked: a second click ends it
    DateTime _hwArmedAt;

    Color HwInk => Skin.Lit;
    Color HwSoft => Skin.Label;
    Color HwLine => Skin.Line;
    Color HwAcc => _cyber ? CyCyan : Skin.Accent;
    Color HwWarm => MinimalMapIf(_cyber ? CyYellow : Color.FromRgb(0xFF, 0x9F, 0x0A));
    Color HwHot => MinimalMapIf(_cyber ? CyRed : Color.FromRgb(0xFF, 0x6B, 0x60));
    Color HwGood => MinimalMapIf(_cyber ? Color.FromRgb(0x00, 0xFF, 0xA3) : Color.FromRgb(0x30, 0xD1, 0x58));

    /// <summary>Neon: a frame with one corner cut (and optionally the bottom-left), following the element's size.</summary>
    static void NeonCorner(FrameworkElement el, double cut, double cutBL = 0)
    {
        el.SizeChanged += (_, e) => el.Clip = Controls.NeonFrame.Outline(e.NewSize.Width, e.NewSize.Height, 0, cut, 0, cutBL, 0);
    }

    Grid BuildHardwarePage()
    {
        _hwPage = new Grid { Width = PageWidth, Height = 216 };
        _hwTimer.Tick += async (_, _) => await SampleHardwareAsync();
        RebuildHardwarePage();
        return _hwPage;
    }

    void OnHardwareShown()
    {
        if (_hwBuiltFor != Skin.Key + "|" + _accent + "|" + Loc.Lang) RebuildHardwarePage();
        else HwRenderApps(); // clear any previous confirmation before accepting a click
        if (!_hwTimer.IsEnabled)
        {
            _hwSensors.Due = _hwDetails.Due = _hwPrograms.Due = _hwPower.Due = _hwNetwork.Due = _hwTraffic.Due = 0;
            if (Environment.TickCount64 - _hwMeasuredAt > 5000)
            {
                _hwSnap = null;
                _hwBattery = null;
                _hwRead = null;
                _hwConn = null;
                _hwLive = null;
                HwRenderDrives([]);
                _hwAppList.Clear();
                HwRenderApps();
                foreach (var row in new[] { _hwCpu, _hwGpu, _hwRam, _hwNet, _hwPing, _hwBat })
                {
                    if (row == null) continue;
                    row.Side.Text = row.Detail.Text = "";
                    row.Root.ToolTip = null;
                    HwSet(row, "–", "", HwSoft, null);
                }
            }
        }
        _hwTimer.Interval = TimeSpan.FromMilliseconds(Eco ? 2000 : 400);
        _hwTimer.Start();
        _ = SampleHardwareAsync();
    }

    void HardwareHidden()
    {
        if (_hwTimer.IsEnabled) _hwGeneration++;
        _hwTimer.Stop();
        _hwArmed = null;
        if (_hwStrain != null && !_hwSensors.Running) { _hwStrain.Dispose(); _hwStrain = null; } // (its per-app GPU query stops with the page)
    }

    Border HwCard(UIElement child, Thickness pad) => new()
    {
        Child = child, Padding = pad, CornerRadius = SurfaceRadius(12), BorderThickness = new Thickness(1),
        Background = Frozen(_cyber ? Color.FromArgb(0xA6, 0x02, 0x08, 0x0C) : A(HwInk, 0x0C)), BorderBrush = Frozen(_cyber ? A(CyCyan, 0x50) : A(HwInk, 0x14)),
    };

    TextBlock HwText(string text, double size, Color c, bool mono = false, FontWeight? weight = null)
    {
        var t = new TextBlock
        {
            Text = text, FontSize = size, Foreground = Frozen(c), FontFamily = ThemeText, FontWeight = weight ?? FontWeights.Normal,
            VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis,
        };
        if (mono) System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular); // (figures keep their width as they change)
        return t;
    }

    void RebuildHardwarePage()
    {
        if (_hwPage == null) return;
        _hwBuiltFor = Skin.Key + "|" + _accent + "|" + Loc.Lang;
        _hwPage.Children.Clear();
        var root = new Grid { Margin = _cyber ? new Thickness(12, 3, 12, 7) : PageInset(4, 6, dense: true), UseLayoutRounding = !_cyber };
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(_cyber ? 262 : 258) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
        root.ColumnDefinitions.Add(new ColumnDefinition());

        // left: the parts, a tile each (three across, two down)
        var rows = new Grid();
        for (int c = 0; c < 5; c++) rows.ColumnDefinitions.Add(new ColumnDefinition { Width = c % 2 == 1 ? new GridLength(6) : new GridLength(1, GridUnitType.Star) });
        for (int r = 0; r < 3; r++) rows.RowDefinitions.Add(new RowDefinition { Height = r == 1 ? new GridLength(6) : new GridLength(1, GridUnitType.Star) });
        _hwCpu = HwRowMake("", "CPU");
        _hwRam = HwRowMake("", Cap(Loc.T("Memory")));
        _hwGpu = HwRowMake("", "GPU");
        _hwNet = HwRowMake("", Cap(Loc.T("Network")));
        _hwBat = HwRowMake("", Cap(Loc.T("Battery")));
        _hwPing = HwRowMake("", "Ping");
        // the network row: a click copies this PC's local address (never shown on screen)
        _hwNet.Root.Cursor = Cursors.Hand;
        _hwNet.Root.MouseLeftButtonUp += (_, e) =>
        {
            if (_hwLive?.LocalIp is not { } ip) return;
            e.Handled = true;
            PickCopy(ip);
            ShowOsd("copied-ip", "\uE8C8", null, Loc.T("Copied"), Loc.T("This PC's address"), null, seconds: 1.2, prio: Prio.High);
        };
        _hwNet.Floor = 256 * 1024; _hwPing.Floor = 100;
        _hwCpu.Floor = _hwGpu.Floor = 0.5; // (a light load still makes a shape: the scale is half until it's needed whole) // (a graph of speeds or pings: tall enough that a trickle stays low)
        var all = new[] { _hwCpu, _hwGpu, _hwRam, _hwNet, _hwBat, _hwPing };
        for (int i = 0; i < all.Length; i++)
        {
            Grid.SetColumn(all[i].Root, i % 3 * 2);
            Grid.SetRow(all[i].Root, i / 3 * 2);
            rows.Children.Add(all[i].Root);
        }
        root.Children.Add(rows);

        // right: the apps, then the drives
        var right = new Grid();
        right.RowDefinitions.Add(new RowDefinition());
        right.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        var apps = new StackPanel();
        var head = new Grid { Margin = new Thickness(0, 0, 0, 3) };
        head.ColumnDefinitions.Add(new ColumnDefinition());
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.Children.Add(HwText(Cap(Loc.T("Apps")), _cyber ? 8.5 : 11, HwInk, weight: FontWeights.Medium));
        var tabs = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
        _hwCpuTab = HwTab("CPU", false);
        _hwMemTab = HwTab(Loc.T("Memory"), true);
        tabs.Children.Add(_hwCpuTab);
        tabs.Children.Add(_hwMemTab);
        Grid.SetColumn(tabs, 1);
        head.Children.Add(tabs);
        apps.Children.Add(head);
        _hwApps = new StackPanel();
        apps.Children.Add(_hwApps);
        right.Children.Add(HwCard(apps, new Thickness(7, 5, 7, 3)));
        _hwDrives = new StackPanel();
        var drives = HwCard(_hwDrives, new Thickness(7, 5, 7, 5));
        drives.Visibility = Visibility.Collapsed;
        drives.Margin = new Thickness(0, 6, 0, 0);
        Grid.SetRow(drives, 1);
        right.Children.Add(drives);
        Grid.SetColumn(right, 2);
        root.Children.Add(right);
        _hwPage.Children.Add(root);
        HwTabs();
        RenderHardware();
        HwRenderApps();
        HwRenderPing();
    }

    HwRow HwRowMake(string glyph, string label)
    {
        // top: the part's icon and name, and on the right one small reading (the heat); then the number, big; a line of
        // detail; and at the bottom the last twelve samples as a soft graph that slides in with each reading
        var g = new Grid();
        // A wider reading or a shorter sensor name must never move the next row.
        g.RowDefinitions.Add(new RowDefinition { Height = _cyber ? GridLength.Auto : new GridLength(16) });
        g.RowDefinitions.Add(new RowDefinition { Height = _cyber ? GridLength.Auto : new GridLength(30) });
        g.RowDefinitions.Add(new RowDefinition { Height = _cyber ? GridLength.Auto : new GridLength(15) });
        g.RowDefinitions.Add(new RowDefinition());
        var top = new Grid();
        top.ColumnDefinitions.Add(new ColumnDefinition());
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var name = new Grid();
        name.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        name.ColumnDefinitions.Add(new ColumnDefinition());
        var mark = Glyph(glyph, 10, HwB(HwAcc));
        mark.Margin = new Thickness(0, 0, 4, 0);
        name.Children.Add(mark);
        var title = HwText(label, _cyber ? 9 : 11, HwInk, weight: FontWeights.SemiBold);
        title.ToolTip = label;
        Grid.SetColumn(title, 1);
        name.Children.Add(title);
        var fit = new Viewbox { Child = name, Stretch = Stretch.Uniform, StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, MaxHeight = 16 };
        top.Children.Add(fit);
        var side = HwText("", 9.5, HwSoft, mono: true);
        side.MaxWidth = 40;
        side.Margin = new Thickness(_cyber ? 2 : 4, 0, 0, 0);
        Grid.SetColumn(side, 1);
        top.Children.Add(side);
        // Reserve the reading first. Drop the decorative glyph before shrinking a label.
        top.SizeChanged += (_, _) => FitHeader();
        side.SizeChanged += (_, _) => FitHeader();
        void FitHeader() => mark.Visibility = _cyber && top.ActualWidth - side.ActualWidth >= 46 ? Visibility.Visible : Visibility.Collapsed;
        g.Children.Add(top);
        var num = new System.Windows.Documents.Run("–") { FontSize = _cyber ? 18 : 21 };
        var unit = new System.Windows.Documents.Run("") { FontSize = 10.5, Foreground = Frozen(HwSoft) };
        var value = HwText("", 19, HwInk, mono: true, weight: FontWeights.SemiBold);
        value.Inlines.Add(num);
        value.Inlines.Add(unit);
        value.Margin = new Thickness(0, 2, 0, 0);
        FrameworkElement reading = value;
        if (!_cyber)
        {
            // Keep full units for long network rates. Fit the pair together
            // against the bottom of the same reading row on every tile.
            value.Margin = default;
            reading = new Viewbox
            {
                Child = value, StretchDirection = StretchDirection.DownOnly,
                HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom
            };
        }
        Grid.SetRow(reading, 1);
        g.Children.Add(reading);
        var detail = HwText("", label == Cap(Loc.T("Network")) ? 10 : 10.5, HwSoft);
        detail.Margin = new Thickness(0, 0, 0, 0);
        Grid.SetRow(detail, 2);
        g.Children.Add(detail);
        var slide = new TranslateTransform();
        var line = new Path { StrokeThickness = 1.5, StrokeLineJoin = PenLineJoin.Round, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
        // the shape moves as one picture: drawn once a second, then only slid by the graphics card every frame
        // (the cost of a moving image, not of redrawing a curve 60 times a second)
        var shape = new Canvas { RenderTransform = slide, CacheMode = new BitmapCache(), Children = { line } };
        // the graph fills the tile's lower half, behind the words: a shape, not a line along the bottom
        var graph = new Canvas { ClipToBounds = true, Height = 32, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(-7, 0, -7, 0), IsHitTestVisible = false, Children = { shape } };
        Grid.SetRowSpan(graph, 4);
        g.Children.Insert(0, graph);
        var root = HwCard(g, new Thickness(7, 7, 7, 0));
        if (!_cyber)
        {
            graph.Height = 24;
            root.Background = SurfaceFill(0x18);
            mark.Visibility = Visibility.Collapsed;
            title.Foreground = HwB(A(HwInk, 0xC8));
            detail.Foreground = HwB(A(HwInk, 0xB8));
        }
        root.ClipToBounds = true;
        // the graph runs to the tile's edges: the tile's own rounded shape cuts it
        root.SizeChanged += (_, e) => root.Clip = _cyber ? null : new RectangleGeometry(new Rect(e.NewSize), root.CornerRadius.TopLeft, root.CornerRadius.TopLeft);
        var row = new HwRow { Root = root, Detail = detail, Value = value, Side = side, Num = num, Unit = unit, Line = line, Slide = slide, Graph = graph, Ink = HwAcc };
        graph.SizeChanged += (_, _) => HwDrawGraph(row, slide: false);
        return row;
    }

    /// <summary>A reading for a tile: its number and unit, its colour, and one more point on its graph (0–Floor or more).</summary>
    void HwSet(HwRow r, string num, string unit, Color ink, double? point)
    {
        if (r.Num.Text != num || r.Unit.Text != unit)
        {
            r.Num.Text = num;
            if (_cyber) r.Num.FontSize = num.Length >= 4 && unit.Length > 1 ? 15 : 18;
        }
        if (r.Unit.Text != unit) r.Unit.Text = unit;
        if (r != _hwNet) r.Detail.ToolTip = r.Detail.Text;
        r.Value.Foreground = HwB(ink == HwSoft ? HwSoft : HwInk);
        r.Ink = ink == HwInk || ink == HwSoft ? HwAcc : ink; // (the graph keeps the accent until a part runs hot)
        if (point is not { } p)
        {
            r.Hist.Clear();
            r.Top = 0;
            r.Line.Data = null;
            return;
        }
        r.Hist.Add(Math.Max(0, p));
        if (r.Hist.Count > HwSpan + 2) r.Hist.RemoveAt(0);
        HwDrawGraph(r, slide: true);
    }

    /// <summary>The graph shows the last dozen readings: short enough that it visibly glides as it runs.</summary>
    const int HwSpan = 12;

    /// <summary>
    /// The graph: a soft filled shape with a smooth edge, the newest reading at the right edge. It glides left all the
    /// time, each new reading coming in from the right as the last one settles (no stop, no jump), unless saving power.
    /// </summary>
    void HwDrawGraph(HwRow r, bool slide)
    {
        double w = r.Graph.ActualWidth, h = r.Graph.ActualHeight;
        if (w <= 0 || h <= 0 || r.Hist.Count < 2) { r.Line.Data = null; return; }
        const int n = HwSpan;
        // the scale follows the readings: quickly up for a peak, slowly back down after it
        double want = Math.Max(r.Floor, r.Hist.Max() * 1.15);
        r.Top = r.Top <= 0 || !slide ? want : r.Top + (want - r.Top) * (want > r.Top ? 0.6 : 0.2);
        double step = w / (n - 1), top = r.Top;
        var pts = new List<Point>();
        for (int i = 0; i < r.Hist.Count; i++)
        {
            // each reading softened with its neighbours (1-2-1): the shape breathes instead of jittering
            double v = (r.Hist[Math.Max(0, i - 1)] + 2 * r.Hist[i] + r.Hist[Math.Min(r.Hist.Count - 1, i + 1)]) / 4;
            pts.Add(new Point(w - (r.Hist.Count - 1 - i) * step + step, h - 2 - (h - 6) * Math.Clamp(v / top, 0, 1)));
        }
        var line = new StreamGeometry();
        using (var c = line.Open())
        {
            c.BeginFigure(pts[0], true, false);
            for (int i = 0; i < pts.Count - 1; i++)
            {
                // Catmull-Rom as Béziers: a curve through every reading, no corners
                Point p0 = pts[Math.Max(0, i - 1)], p1 = pts[i], p2 = pts[i + 1], p3 = pts[Math.Min(pts.Count - 1, i + 2)];
                c.BezierTo(new Point(p1.X + (p2.X - p0.X) / 6, p1.Y + (p2.Y - p0.Y) / 6), new Point(p2.X - (p3.X - p1.X) / 6, p2.Y - (p3.Y - p1.Y) / 6), p2, true, true);
            }
            // One frozen path. Close only the fill to the baseline, without
            // stroking its edges or expanding a second mutable PathGeometry.
            c.LineTo(new Point(pts[^1].X, h + 1), false, false);
            c.LineTo(new Point(pts[0].X, h + 1), false, false);
        }
        line.Freeze();
        r.Line.Data = line;
        r.Line.Stroke = HwB(A(r.Ink, 0xC8));
        r.Line.Fill = HwFill(r.Ink);
        // the graph rolls on without a stop or a jump: the new line is one step further left, so it starts where the
        // old one had got to (plus that step) and glides on to its place; a reading that comes a bit early or late
        // only changes the pace a little (it used to start over from 0 each time, a hitch every second)
        if (slide && !ReduceMotion)
        {
            double from = Math.Clamp(r.Slide.X + step, -step, step);
            var ms = Math.Max(250, _hwTimer.Interval.TotalMilliseconds * 1.05);
            r.Slide.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(from, -step, TimeSpan.FromMilliseconds(ms)));
        }
        else { r.Slide.BeginAnimation(TranslateTransform.XProperty, null); r.Slide.X = -step; }
    }

    readonly Dictionary<Color, Brush> _hwFills = new();
    Brush HwFill(Color c)
    {
        if (_hwFills.TryGetValue(c, out var b)) return b;
        if (_hwFills.Count > 16) _hwFills.Clear();
        var g = new LinearGradientBrush(A(c, 0x70), A(c, 0x08), 90);
        g.Freeze();
        return _hwFills[c] = g;
    }

    Border HwTab(string text, bool memory)
    {
        var t = HwText(text, 10.5, HwSoft, weight: FontWeights.SemiBold);
        var b = new Border { Child = t, Height = 21, MaxWidth = 62, ToolTip = text, Padding = new Thickness(5, 0, 5, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 6), Cursor = Cursors.Hand, Background = Brushes.Transparent, Margin = new Thickness(2, 0, 0, 0) };
        b.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            if (_hwByMemory == memory) return;
            _hwByMemory = memory;
            _hwArmed = null;
            FeelSound(Services.Sfx.Cue.Tap);
            HwTabs();
            HwRenderApps();
        };
        return b;
    }

    void HwTabs()
    {
        foreach (var (tab, on) in new[] { (_hwCpuTab, !_hwByMemory), (_hwMemTab, _hwByMemory) })
        {
            if (tab == null) continue;
            tab.Background = on ? HwB(A(HwAcc, 0x30)) : Brushes.Transparent;
            ((TextBlock)tab.Child).Foreground = Frozen(on ? HwInk : HwSoft);
        }
    }

    // ───────────── reading ─────────────

    // Each slow source can have at most one request in flight. None delays the
    // system counters, and late completions cannot paint over a reopened page.
    async Task SampleHardwareAsync()
    {
        if (_page != 1 || _mode != Mode.Expanded) { HardwareHidden(); return; }
        var interval = TimeSpan.FromMilliseconds(Eco ? 2000 : 400);
        if (_hwTimer.Interval != interval) _hwTimer.Interval = interval;
        int generation = _hwGeneration;
        long now = Environment.TickCount64;
        bool Current() => generation == _hwGeneration && _hwTimer.IsEnabled && _page == 1 && _mode == Mode.Expanded;
        async Task Poll<T>(HwPoll slot, int period, Func<Task<T>> read, Action<T> paint)
        {
            if (slot.Running || now < slot.Due) return;
            slot.Running = true;
            slot.Due = now + period;
            try
            {
                var data = await read();
                if (Current()) paint(data);
            }
            catch (Exception ex) { AppLog.Write("hardware: " + ex.Message); }
            finally
            {
                slot.Running = false;
                if (slot == _hwSensors && !_hwTimer.IsEnabled) HardwareHidden();
            }
        }

        _hwStrain ??= new StrainService();
        var strain = _hwStrain;
        bool programs = !_hwPrograms.Running && now >= _hwPrograms.Due;
        var byProcess = strain.GpuByProcess; // capture the last completed set before another sample begins
        _ = Poll(_hwSensors, 750, () => Task.Run(() => strain.Sample(perApp: programs)), reading =>
        {
            _hwRead = reading;
            RenderHardware(fast: false);
        });
        _ = Poll(_hwDetails, 1800, () => Task.Run(() => { _ = _hw.Names; return _hw.Sample(); }), live =>
        {
            bool resize = (_hwLive?.Drives.Count > 2) != (live.Drives.Count > 2);
            _hwLive = live;
            HwRenderDrives(live.Drives);
            if (resize) HwRenderApps();
        });
        _ = Poll(_hwPower, 3000, _monitor.BatteryAsync, battery => { _hwBattery = battery; HwRenderBattery(); });
        _ = Poll(_hwTraffic, 0, () => Task.Run(_hwMeter.ReadNetwork), rates => HwRenderTraffic(rates.Down, rates.Up));
        _ = Poll(_hwNetwork, 3000, _monitor.ConnectionAsync, connection => { _hwConn = connection; HwRenderPing(); });
        if (programs)
        {
            _ = Poll(_hwPrograms, 1150, () => Task.Run(() =>
            {
                var list = _appLoad.Sample(byProcess);
                if (_hwIcons.Count > 128)
                {
                    var active = list.Select(a => a.Path).ToHashSet(StringComparer.OrdinalIgnoreCase);
                    foreach (string key in _hwIcons.Keys)
                        if (!active.Contains(key)) _hwIcons.TryRemove(key, out _);
                }
                foreach (var a in list.OrderByDescending(x => x.Cpu).Take(6).Concat(list.OrderByDescending(x => x.MemoryMb).Take(6)))
                {
                    if (a.Path == null || _hwIcons.ContainsKey(a.Path)) continue;
                    ImageSource? ic = null;
                    try { ic = IconHelper.ForPath(a.Path); if (ic is { CanFreeze: true, IsFrozen: false }) ic.Freeze(); } catch { }
                    _hwIcons[a.Path] = ic is { IsFrozen: true } ? ic : null;
                }
                return list;
            }), apps => { _hwAppList = apps; HwRenderApps(); });
        }
        if (_hwBusy) return;
        _hwBusy = true;
        try
        {
            var snapshot = await Task.Run(_hwMeter.Vitals);
            if (!Current()) return;
            bool priming = _hwMeasuredAt == 0 || now - _hwMeasuredAt > 5000;
            _hwMeasuredAt = now;
            _hwSnap = snapshot;
            RenderHardware(sensors: false, priming: priming);
        }
        catch (Exception ex) { AppLog.Write("hardware counters: " + ex.Message); }
        finally { _hwBusy = false; }
    }

    // ───────────── painting (in place: only numbers and bars change) ─────────────

    readonly Dictionary<Color, Brush> _hwBrushes = new();
    Brush HwB(Color c)
    {
        if (_hwBrushes.TryGetValue(c, out var b)) return b;
        if (_hwBrushes.Count > 64) _hwBrushes.Clear(); // (a theme change: the old colours go)
        return _hwBrushes[c] = Frozen(c);
    }

    Color HwLevel(double v) => v >= 0.9 ? HwHot : v >= 0.75 ? HwWarm : HwInk;
    Color HwHeat(double? t, double warm, double hot) => t is not { } c ? HwSoft : c >= hot ? HwHot : c >= warm ? HwWarm : HwSoft;
    /// <summary>A temperature as shown: °C, or °F if chosen in Settings → Pages (the heat colours still read °C).</summary>
    string HwDeg(double c) => $"{(_settings.TempUnit == "f" ? c * 9 / 5 + 32 : c):0}°";

    void RenderHardware(bool fast = true, bool sensors = true, bool priming = false)
    {
        if (_hwCpu == null || _hwRam == null || _hwGpu == null || _hwNet == null || _hwBat == null) return;
        var s = _hwSnap;
        var r = _hwRead;
        var l = _hwLive;
        // First device discovery runs in SampleHardwareAsync, never during layout.
        var chip = _hw.CachedNames;
        // CPU and memory can be drawn while the model names are still being discovered.
        string ghz = l?.Ghz is { } g ? $"{g:0.0} GHz" : "";
        _hwCpu.Side.Text = r?.CpuTemp is { } ct ? HwDeg(ct) : "";
        _hwCpu.Side.Foreground = HwB(HwHeat(r?.CpuTemp, 80, 92));
        _hwCpu.Detail.Text = ghz.Length > 0 ? ghz : chip?.Cores > 0 ? $"{chip.Cores} " + Loc.T("cores") : "";
        if (chip != null) _hwCpu.Root.ToolTip = $"{chip.Cpu}\n{chip.Cores} " + Loc.T("cores") + $", {chip.Threads} " + Loc.T("threads") + (ghz.Length > 0 ? " · " + ghz : "");
        if (fast && priming) HwSet(_hwCpu, "–", "", HwSoft, null);
        else if (fast && s != null) HwSet(_hwCpu, $"{s.Cpu * 100:0}", "%", HwLevel(s.Cpu), s.Cpu);

        if (fast && s != null)
        {
            double used = s.MemUsed / 1073741824.0, total = s.MemTotal / 1073741824.0;
            _hwRam.Detail.Text = string.Format(Loc.T("{0:0.0} of {1:0} GB"), used, total);
            HwSet(_hwRam, $"{s.Memory * 100:0}", "%", HwLevel(s.Memory), s.Memory);
            if (l != null) _hwRam.Root.ToolTip = string.Format(Loc.T("Cache {0:0.0} GB · commit {1:0.0} of {2:0.0} GB"), l.CacheGb, l.CommitGb, l.CommitLimitGb);
        }

        bool gpuKnown = r?.GpuKnown != false;
        _hwGpu.Root.Opacity = gpuKnown ? 1 : 0.45;
        _hwGpu.Side.Text = gpuKnown && r?.GpuTemp is { } gt ? HwDeg(gt) : "";
        _hwGpu.Side.Foreground = HwB(HwHeat(r?.GpuTemp, 78, 88));
        _hwGpu.Detail.Text = gpuKnown ? chip?.GpuShort ?? "" : Loc.T("Not readable");
        _hwGpu.Root.ToolTip = chip?.Gpu;
        if (sensors && !gpuKnown) HwSet(_hwGpu, "–", "", HwSoft, null);
        else if (sensors && r != null) HwSet(_hwGpu, $"{r.Gpu:0}", "%", HwLevel(r.Gpu / 100), r.Gpu / 100);

        // The network counter paints on its own schedule.
        _hwNet.Root.ToolTip = l?.LocalIp != null ? Loc.T("Click to copy this PC's address") : null; // never the address itself: it would show in a stream

        if (fast && sensors) HwRenderBattery();
        if (fast && sensors && _hwDrives != null && l != null) HwRenderDrives(l.Drives);
    }

    void HwRenderTraffic(double rx, double tx)
    {
        if (_hwNet == null) return;
        string down = SystemMonitor.Bytes(rx), up = SystemMonitor.Bytes(tx);
        _hwNet.Detail.ToolTip = $"↓ {down}/s   ↑ {up}/s";
        static string Compact(string speed) => speed.Replace(" ", "").Replace("KB", "K").Replace("MB", "M").Replace("GB", "G");
        _hwNet.Detail.Text = $"↓{Compact(down)} ↑{Compact(up)}";
        var (n, u) = HwSplit(SystemMonitor.Bytes(rx + tx));
        HwSet(_hwNet, n, " " + u + "/s", HwInk, rx + tx);
    }

    /// <summary>"808 KB" → ("808", "KB"): the number big, its unit small.</summary>
    static (string Num, string Unit) HwSplit(string s)
    {
        int sp = s.LastIndexOf(' ');
        return sp > 0 ? (s[..sp], s[(sp + 1)..]) : (s, "");
    }

    void HwRenderBattery()
    {
        if (_hwBat == null) return;
        var b = _hwBattery;
        if (!_power.HasBattery || b is { Present: false })
        {
            _hwBat.Side.Text = "";
            _hwBat.Root.ToolTip = null;
            _hwBat.Detail.Foreground = HwB(HwSoft);
            _hwBat.Detail.Text = Loc.T("Plugged in");
            HwSet(_hwBat, "AC", "", HwSoft, null);
            return;
        }
        var parts = new List<string>();
        if (b?.Full == true || (_power.PluggedIn && _power.Percent >= 100)) parts.Add(Loc.T("Full"));
        else if (_power.PluggedIn && b?.Charging == false) parts.Add(Loc.T("Plugged in"));
        else if (_power.PluggedIn) parts.Add(b?.TimeToFull is { } tf ? string.Format(Loc.T("Full in {0}"), SystemMonitor.Duration(tf)) : Loc.T("Charging"));
        else if (b?.TimeLeft is { } tl) parts.Add(string.Format(Loc.T("{0} left"), SystemMonitor.Duration(tl)));
        // the draw beside the name, the health in the tooltip (the tile has one line for what matters now)
        _hwBat.Side.Text = b?.WattsNow is { } w && Math.Abs(w) >= 0.5 ? $"{Math.Abs(w):0.0} W" : "";
        _hwBat.Detail.Text = string.Join(" · ", parts);
        _hwBat.Detail.Foreground = HwB(b?.HealthPercent is < 70 ? HwWarm : HwSoft);
        _hwBat.Root.ToolTip = b?.HealthPercent is { } h ? string.Format(Loc.T("health {0:0}%"), h) : null;
        HwSet(_hwBat, $"{_power.Percent}", "%", _power.Percent <= 20 && !_power.PluggedIn ? HwHot : _power.PluggedIn ? HwGood : HwInk, _power.Percent / 100.0);
    }

    void HwRenderPing()
    {
        if (_hwPing == null) return;
        var c = _hwConn;
        if (c == null) return;
        if (!c.Online || c.Captive) { _hwPing.Side.Text = ""; _hwPing.Root.ToolTip = null; _hwPing.Detail.Text = c.Captive ? Loc.T("sign-in needed") : Loc.T("Offline"); HwSet(_hwPing, "–", "", HwHot, null); return; }
        _hwPing.Detail.Text = c.Name;
        _hwPing.Side.Text = c.JitterMs is { } j ? $"±{j}" : "";
        _hwPing.Root.ToolTip = c.JitterMs is { } jt ? $"{c.Name} · " + string.Format(Loc.T("jitter {0} ms"), jt) : c.Name;
        long? ms = c.PingMs;
        HwSet(_hwPing, ms is { } m ? $"{m}" : "–", ms != null ? " ms" : "", ms is > 150 ? HwHot : ms is > 80 ? HwWarm : HwInk, ms);
    }

    sealed record HwAppRow(AppLoad.App App, TextBlock Value, bool Armed);
    void HwRenderApps()
    {
        if (_hwApps == null) return;
        int rows = _hwLive?.Drives.Count > 2 ? 4 : 5;
        var list = (_hwByMemory ? _hwAppList.Where(a => a.MemoryMb > 0).OrderByDescending(a => a.MemoryMb) : _hwAppList.Where(a => a.Cpu >= 0.1).OrderByDescending(a => a.Cpu)).Take(rows).ToList();
        if (_hwArmed != null && (DateTime.UtcNow - _hwArmedAt).TotalSeconds > 4) _hwArmed = null;
        if (_hwArmed != null && !list.Any(a => a.Name == _hwArmed && a.CanEnd)) _hwArmed = null;
        if (list.Count == 0 && _hwApps.Children.Count == 1 && _hwApps.Children[0] is TextBlock placeholder)
        {
            placeholder.Text = _hwAppList.Count == 0 ? Loc.T("Reading…") : Loc.T("Nothing busy");
            return;
        }
        while (_hwApps.Children.Count > list.Count) _hwApps.Children.RemoveAt(_hwApps.Children.Count - 1);
        for (int index = 0; index < list.Count; index++)
        {
            var a = list[index];
            bool armed = _hwArmed == a.Name;
            string val = _hwByMemory ? (a.MemoryMb >= 1024 ? $"{a.MemoryMb / 1024.0:0.0} GB" : $"{a.MemoryMb} MB") : $"{a.Cpu:0.0}%";
            if (index < _hwApps.Children.Count)
            {
                if (_hwApps.Children[index] is Grid { Tag: HwAppRow old } &&
                    old.Armed == armed && old.App.Name == a.Name && old.App.Path == a.Path &&
                    old.App.Display == a.Display && old.App.CanEnd == a.CanEnd && old.App.Count == a.Count)
                {
                    if (!armed && old.Value.Text != val) old.Value.Text = val;
                    continue;
                }
                _hwApps.Children.RemoveAt(index);
            }
            var g = new Grid { Height = 21, Background = armed ? HwB(A(HwHot, 0x18)) : Brushes.Transparent, Cursor = a.CanEnd ? Cursors.Hand : null, ToolTip = a.Count > 1 ? string.Format(Loc.T("{0} · {1} processes"), a.Display, a.Count) : a.Display };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(20) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
            if (a.Path != null && _hwIcons.TryGetValue(a.Path, out var icon) && icon != null) g.Children.Add(new Image { Source = icon, Width = 13, Height = 13, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center });
            else g.Children.Add(new Border
            {
                Width = 13, Height = 13, CornerRadius = new CornerRadius(6.5), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center,
                Background = Frozen(Color.FromArgb(0x26, 0xFF, 0xFF, 0xFF)),
                Child = new TextBlock { Text = a.Display.Length > 0 ? a.Display[..1].ToUpperInvariant() : "·", FontSize = 8, FontWeight = FontWeights.SemiBold, Foreground = Frozen(Color.FromArgb(0xC8, 0xFF, 0xFF, 0xFF)), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, FontFamily = ThemeText },
            });
            var name = HwText(armed ? string.Format(Loc.T("End {0}?"), a.Display) : a.Display, 11, armed ? HwHot : HwInk);
            Grid.SetColumn(name, 1);
            g.Children.Add(name);
            var v = HwText(armed ? Loc.T("End") : val, 10.5, armed ? HwHot : HwSoft, mono: true);
            v.HorizontalAlignment = HorizontalAlignment.Right;
            Grid.SetColumn(v, 2);
            g.Children.Add(v);
            if (a.CanEnd)
            {
                string key = a.Name;
                g.MouseEnter += (_, _) => g.Background = HwB(A(HwInk, 0x0C));
                g.MouseLeave += (_, _) => g.Background = armed ? HwB(A(HwHot, 0x18)) : Brushes.Transparent;
                g.MouseLeftButtonUp += async (_, e) =>
                {
                    e.Handled = true;
                    if (armed && _hwArmed == key && (DateTime.UtcNow - _hwArmedAt).TotalSeconds <= 4)
                    {
                        _hwArmed = null;
                        HwRenderApps();
                        int generation = _hwGeneration;
                        bool ok = await Task.Run(() => AppLoad.End(key, a.Path));
                        AppLog.Write($"hardware page: end app ({(ok ? "ok" : "refused")})");
                        if (_hwGeneration != generation) return;
                        if (ok) _hwAppList.RemoveAll(x => x.Name == key && x.Path == a.Path);
                        _hwPrograms.Due = 0;
                    }
                    else { _hwArmed = key; _hwArmedAt = DateTime.UtcNow; FeelSound(Services.Sfx.Cue.Tap); }
                    HwRenderApps();
                };
            }
            _hwApps.Children.Insert(index, g);
            g.Tag = new HwAppRow(a, v, armed);
        }
        if (list.Count == 0) _hwApps.Children.Add(HwText(_hwAppList.Count == 0 ? Loc.T("Reading…") : Loc.T("Nothing busy"), 10.5, HwSoft));
    }

    void HwRenderDrives(IReadOnlyList<HardwareInfo.Drive> drives)
    {
        if (_hwDrives == null) return;
        if (_hwDrives.Parent is Border panel) panel.Visibility = drives.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        var shown = drives.Take(3).ToList();
        string key = string.Join("|", shown.Select(d => $"{d.Name}|{d.Label}|{d.UsedGb:0}|{d.TotalGb:0}"));
        if ((string?)_hwDrives.Tag == key) return;
        _hwDrives.Tag = key;
        _hwDrives.Children.Clear();
        foreach (var d in shown)
        {
            double f = d.TotalGb > 0 ? d.UsedGb / d.TotalGb : 0;
            var g = new Grid { Height = 20, ToolTip = d.Label.Length > 0 ? d.Label : null };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(22) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.Children.Add(HwText(d.Name, 11, HwInk, weight: FontWeights.Medium));
            var bar = new Grid { Height = 3, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(2, 0, 8, 0) };
            bar.Children.Add(new Rectangle { Fill = HwB(A(HwInk, 0x1C)), RadiusX = 1.5, RadiusY = 1.5 });
            bar.Children.Add(new Rectangle { Fill = HwB(f >= 0.9 ? HwHot : HwAcc), RadiusX = 1.5, RadiusY = 1.5, HorizontalAlignment = HorizontalAlignment.Stretch, RenderTransform = new ScaleTransform(f, 1) });
            Grid.SetColumn(bar, 1);
            g.Children.Add(bar);
            var t = HwText($"{d.UsedGb:0} / {d.TotalGb:0} GB", 10.5, HwSoft, mono: true);
            Grid.SetColumn(t, 2);
            g.Children.Add(t);
            _hwDrives.Children.Add(g);
        }
    }
}
