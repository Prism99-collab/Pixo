using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using DynamicNotch.Services;
using Wx = DynamicNotch.Services.WeatherService;

namespace DynamicNotch;

/// <summary>
/// The Weather page: now on the left (the place, the temperature, the sky in a word, how it feels, the wind, the
/// humidity, today's high and low), the next 24 hours in a strip on the right, and the week under it, each day's low
/// to high drawn on one shared scale, coloured from cold to warm, with a dot where it is right now (Services/WeatherService).
/// The place is typed once. The forecast is asked for only when the page opens and the last one is older than
/// 15 minutes, never on the notch's own thread, and the last one is kept to show at once, offline too.
/// </summary>
public partial class NotchWindow
{
    const int WeatherPage = 11;

    Grid? _wxPage;
    Wx.State? _wx;
    string? _wxBuiltFor;
    bool _wxBusy, _wxSearching, _wxFailed, _wxLoading, _wxCheckedRange;
    DateTime? _wxSelectedDay;

    void WxSelect(DateTime? date)
    {
        if (_wxSelectedDay == date) return;
        _wxSelectedDay = date;
        FeelSound(Services.Sfx.Cue.Tap);
        WxRender();
    }
    Task _wxSaved = Task.CompletedTask;

    void SaveWeather()
    {
        if (_wx == null) return;
        var snapshot = new Wx.State { Place = _wx.Place, Last = _wx.Last, Fahrenheit = _wx.Fahrenheit };
        _wxSaved = _wxSaved.ContinueWith(_ => Wx.Save(snapshot), TaskScheduler.Default);
    }
    List<Wx.Place>? _wxFound;
    string _wxFindNote = "";
    TextBox? _wxBox;
    CancellationTokenSource? _wxAsk;

    Color WxInk => Skin.Lit;
    Color WxSoft => Skin.Label;
    Color WxLine => Skin.Line;
    Color WxTint(Color c) => MinimalOn ? MinimalMap(c) : c;

    Grid BuildWeatherPage()
    {
        _wxPage = new Grid { Width = PageWidth, Height = 216 };
        return _wxPage; // (drawn the first time it's shown: no file read while Pixo starts)
    }

    async void OnWeatherShown()
    {
        if (_wx == null)
        {
            if (_wxLoading) return;
            _wxLoading = true;
            var loaded = await Task.Run(Wx.Load);
            _wxLoading = false;
            _wx ??= loaded;
            WxRender();
        }
        else if (_wxBuiltFor != Skin.Key + "|" + _accent + "|" + _settings.WindUnit + "|" + ReduceMotion + "|" + Loc.Lang) WxRender();
        // Upgrade a cached seven-day forecast once. Keep it usable if the first refresh fails.
        bool shortCache = !_cyber && !_wxCheckedRange && _wx.Last?.Days.Count <= 7;
        if (shortCache) _wxCheckedRange = true;
        if (_wx.Place != null && (_wx.Last == null || shortCache || (DateTime.UtcNow - _wx.Last.FetchedUtc).TotalMinutes > 15)) WxFetch();
    }

    CancellationTokenSource? _wxFetch;
    async void WxFetch(bool replace = false)
    {
        if (_wx?.Place is not { } place || (_wxBusy && !replace)) return;
        using var request = new CancellationTokenSource();
        var previous = _wxFetch;
        _wxFetch = request;
        previous?.Cancel();
        _wxBusy = true;
        _wxFailed = false;
        if (_wxFound == null && !_wxSearching && _page == WeatherPage) WxRender();
        try
        {
            var f = await Task.Run(() => Wx.FetchAsync(place, request.Token));
            if (ReferenceEquals(request, _wxFetch) && _wx.Place == place)
            {
                _wx.Last = f;
                SaveWeather();
            }
        }
        catch (Exception) when (request.IsCancellationRequested) { return; }
        catch (Exception ex) { _wxFailed = true; AppLog.Write("weather: " + ex.GetBaseException().Message); }
        finally
        {
            if (ReferenceEquals(request, _wxFetch)) { _wxBusy = false; _wxFetch = null; }
        }
        if (request.IsCancellationRequested) return;
        if (_wx.Place != place) { WxFetch(); return; }
        // Background widget refreshes must never replace the city search field or steal focus.
        if (_wxFound == null && !_wxSearching)
        {
            if (_page == WeatherPage) WxRender();
            else _wxBuiltFor = null;
        }
    }

    void WxRender()
    {
        if (_wxPage == null || _wx == null) return;
        _wxBuiltFor = Skin.Key + "|" + _accent + "|" + _settings.WindUnit + "|" + ReduceMotion + "|" + Loc.Lang;
        _wxPage.Children.Clear();
        if (_wx.Place == null || _wxFound != null || _wxSearching) { _wxPage.Children.Add(WxFindView()); return; }
        if (_wx.Last is not { } f)
        {
            var msg = WxText(_wxFailed ? Loc.T("No connection · try again") : Loc.T("Getting the forecast…"), 12, WxSoft);
            msg.HorizontalAlignment = HorizontalAlignment.Center;
            msg.VerticalAlignment = VerticalAlignment.Center;
            if (_wxFailed) { msg.Cursor = Cursors.Hand; msg.MouseLeftButtonUp += (_, _) => WxFetch(); }
            var status = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            status.Children.Add(WxIcon(Wx.Kind.PartlyCloudy, true, 36).Also(i => i.Margin = new Thickness(0, 0, 0, 10)));
            var city = WxText(_wx.Place.Name, 15, WxInk);
            city.FontWeight = FontWeights.SemiBold;
            city.HorizontalAlignment = HorizontalAlignment.Center;
            city.TextTrimming = TextTrimming.CharacterEllipsis;
            city.MaxWidth = 340;
            city.Margin = new Thickness(0, 0, 0, 4);
            city.ToolTip = Loc.T("Change the place");
            city.Cursor = Cursors.Hand;
            city.MouseLeftButtonUp += (_, e) => { e.Handled = true; _wxFound = new(); _wxFindNote = ""; WxRender(); };
            status.Children.Add(city);
            status.Children.Add(msg);
            _wxPage.Children.Add(status);
            return;
        }
        bool fh = Wx.UsesFahrenheit(_wx);
        int selected = _cyber ? 0 : Math.Max(0, f.Days.FindIndex(d => d.Date == _wxSelectedDay));
        var chosen = selected > 0 ? f.Days[selected] : null;
        if (!_cyber && chosen == null) _wxSelectedDay = null;
        int first = selected >= 7 ? 7 : 0;
        string Deg(double c) => $"{Math.Round(fh ? Wx.ToF(c) : c):0}°";

        var root = new Grid { Margin = _cyber ? new Thickness(12, 2, 14, 10) : PageInset(4, 8, dense: true) };
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(152) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(14) });
        root.ColumnDefinitions.Add(new ColumnDefinition());

        // now, on its own sky (the hour's light and the weather, rain or snow falling in it)
        var left = new Grid { Margin = new Thickness(11, 8, 11, 9) };
        left.RowDefinitions.Add(new RowDefinition());
        left.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        var now = new StackPanel { Width = 130 };
        var placeRow = new DockPanel();
        var place = WxText(_wx.Place.Name, 13, Colors.White);
        place.FontWeight = FontWeights.SemiBold;
        place.VerticalAlignment = VerticalAlignment.Center;
        place.TextTrimming = TextTrimming.CharacterEllipsis;
        var location = new DockPanel { Background = Brushes.Transparent, Cursor = Cursors.Hand, ToolTip = Loc.T("Change the place") };
        location.Children.Add(new Path
        {
            Data = Geometry.Parse("M6,14 C5,13 1,9 1,6 A5,5 0 1 1 11,6 C11,9 7,13 6,14 Z M4,6 A2,2 0 1 0 8,6 A2,2 0 1 0 4,6"),
            Stroke = Brushes.White, StrokeThickness = 1.25, StrokeLineJoin = PenLineJoin.Round,
            VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 5, 0),
        });
        location.Children.Add(place);
        location.MouseLeftButtonUp += (_, e) => { e.Handled = true; _wxFound = new(); _wxFindNote = ""; WxRender(); };
        now.Children.Add(placeRow);
        var temp = WxText(Deg(chosen?.Max ?? f.Current.Temp), 46, Colors.White);
        temp.FontWeight = FontWeights.Normal;
        temp.Margin = new Thickness(-2, 0, 0, -5);
        System.Windows.Documents.Typography.SetNumeralAlignment(temp, FontNumeralAlignment.Tabular);
        now.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, MaxWidth = 86, Child = temp });
        now.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, Child = WxText(WxSays(chosen?.Code ?? f.Current.Code), 12, Colors.White).Also(t => { t.FontWeight = FontWeights.SemiBold; t.VerticalAlignment = VerticalAlignment.Center; t.TextTrimming = TextTrimming.CharacterEllipsis; }) });

        var readings = new StackPanel();
        var pale = A(Colors.White, 0xDC);
        if (chosen != null)
        {
            var date = WxText(chosen.Date.ToString("ddd d MMM", WxCulture), 12, Colors.White);
            date.FontWeight = FontWeights.SemiBold;
            readings.Children.Add(date);
        }
        if (f.Days.Count > 0)
            readings.Children.Add(WxText(string.Format(Loc.T("High {0} · low {1}"), Deg(f.Days[selected].Max), Deg(f.Days[selected].Min)), 11.5, Colors.White).Also(t => { t.FontWeight = FontWeights.SemiBold; t.VerticalAlignment = VerticalAlignment.Center; t.TextTrimming = TextTrimming.CharacterEllipsis; }));
        // the wind in the unit chosen in Settings → Pages ("auto": km/h, or mph with °F)
        string wind = (_settings.WindUnit is "kmh" or "mph" or "ms" or "kn" ? _settings.WindUnit : fh ? "mph" : "kmh") switch
        {
            "mph" => $"{Math.Round(f.Current.Wind * 0.621371):0} mph",
            "ms" => $"{Math.Round(f.Current.Wind / 3.6):0} m/s",
            "kn" => $"{Math.Round(f.Current.Wind * 0.539957):0} kn",
            _ => $"{Math.Round(f.Current.Wind):0} km/h",
        };
        var detail = WxText(string.Format(Loc.T("Feels {0} · wind {1} · humidity {2}%"), Deg(f.Current.Feels), wind, f.Current.Humidity), 11, pale);
        if (chosen != null)
            detail.Text = string.Format(Loc.T("{0}% rain"), chosen.Rain);
        detail.TextWrapping = TextWrapping.Wrap;
        detail.Margin = new Thickness(0, 3, 0, 0);
        readings.Children.Add(detail);
        var foot = new DockPanel { Margin = new Thickness(0, 7, 0, 0), Cursor = Cursors.Hand, Background = Brushes.Transparent, ToolTip = Loc.T("Refresh") };
        var when = WxText(_wxFailed ? Loc.T("No connection · try again") : _wxBusy ? Loc.T("Updating…") : string.Format(Loc.T("Updated {0}"), f.FetchedUtc.ToLocalTime().ToString("t", WxCulture)), 10, pale);
        when.TextTrimming = TextTrimming.CharacterEllipsis;
        if (_wxFailed) when.ToolTip = when.Text;
        when.VerticalAlignment = VerticalAlignment.Center;
        foot.MouseLeftButtonUp += (_, e) => { e.Handled = true; WxFetch(); };
        foot.Children.Add(new TextBlock
        {
            Text = "\uE72C", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 10, Foreground = Frozen(pale),
            VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 5, 0),
        });
        foot.Children.Add(when);
        var unit = new Border
        {
            Child = WxText(fh ? "°F" : "°C", 11, Colors.White), Padding = new Thickness(6, 2, 6, 3), Margin = new Thickness(4, 0, 0, 0),
            CornerRadius = new CornerRadius(_cyber ? 0 : 6), Background = Frozen(A(Colors.White, 0x26)), Cursor = Cursors.Hand, ToolTip = Loc.T("Celsius or Fahrenheit"),
        };
        unit.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            FeelSound(Services.Sfx.Cue.Tap);
            _wx.Fahrenheit = !fh;
            SaveWeather();
            WxRender();
        };
        DockPanel.SetDock(unit, Dock.Right);
        placeRow.Children.Add(unit);
        placeRow.Children.Add(location);
        readings.Children.Add(new Border { Child = foot, BorderBrush = Frozen(A(Colors.White, 0x32)), BorderThickness = new Thickness(0, 1, 0, 0), Margin = new Thickness(0, 7, 0, 0) });
        left.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Child = now });
        Grid.SetRow(readings, 1);
        left.Children.Add(readings);
        root.Children.Add(WxSky(f, left, chosen));

        // the next 24 hours, every 3 hours: the hour and its sky above, the temperature as one smooth line through them
        var right = new Grid();
        right.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        right.RowDefinitions.Add(new RowDefinition());
        var hourList = new List<Wx.Hour>();
        var window = f.HoursFor(chosen?.Date);
        for (int i = 0; i < window.Count && hourList.Count < 8; i += 3) hourList.Add(window[i]);
        var hours = new StackPanel { Margin = new Thickness(0, 1, 0, 0) };
        var heads = new UniformGrid { Rows = 1, Columns = Math.Max(1, hourList.Count) };
        for (int i = 0; i < hourList.Count; i++)
        {
            var h = hourList[i];
            var cell = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Background = Brushes.Transparent };
            cell.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Center, Child = WxText(i == 0 && chosen == null ? Loc.T("Now (hourly forecast)", "Now") : WxHour(h.At), 10, i == 0 ? WxInk : WxSoft) });
            cell.Children.Add(WxIcon(Wx.Describe(h.Code).Kind, h.IsDay, 15).Also(v => v.Margin = new Thickness(0, 3, 0, 0)));
            cell.ToolTip = $"{Deg(h.Temp)} · {WxSays(h.Code)}" + (h.Rain > 0 ? " · " + string.Format(Loc.T("{0}% rain"), h.Rain) : "");
            heads.Children.Add(cell);
        }
        hours.Children.Add(heads);
        if (hourList.Count > 1) hours.Children.Add(WxCurve(hourList, Deg));
        else hours.Children.Add(WxText(Loc.T("No hourly data"), 11, WxSoft).Also(t => t.Height = 35));
        right.Children.Add(hours);

        // the week: each day's low to high on one shared scale
        var week = new StackPanel { Margin = new Thickness(0, 3, 0, 0) };
        if (!_cyber && f.Days.Count > 7)
        {
            var weeks = new UniformGrid { Rows = 1, Columns = 2, Height = 22, Margin = new Thickness(0, 0, 0, 2) };
            for (int k = 0; k < 2; k++)
            {
                bool next = k == 1, active = next == (first == 7);
                var label = WxText(Loc.T(next ? "Next week" : "Next 7 days"), 10.5, active ? WxInk : WxSoft);
                label.FontWeight = FontWeights.SemiBold;
                var tab = new Border { Child = new Viewbox { StretchDirection = StretchDirection.DownOnly, Child = label },
                    CornerRadius = SurfaceRadius(8), Background = active ? SurfaceFill(0x42) : Brushes.Transparent,
                    Cursor = Cursors.Hand, Padding = new Thickness(4, 1, 4, 1) };
                var start = f.Days[next ? 7 : 0].Date;
                var end = f.Days[Math.Min(next ? 13 : 6, f.Days.Count - 1)].Date;
                tab.ToolTip = $"{start.ToString("d MMM", WxCulture)} – {end.ToString("d MMM", WxCulture)}";
                tab.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
                tab.MouseLeftButtonUp += (_, e) => { e.Handled = true; WxSelect(next ? start : null); };
                weeks.Children.Add(tab);
            }
            week.Children.Add(weeks);
        }
        var days = f.Days.Skip(first).Take(7).ToList();
        if (days.Count > 0)
        {
            double lo = days.Min(d => d.Min), hi = Math.Max(days.Max(d => d.Max), lo + 1);
            for (int i = 0; i < days.Count; i++)
            {
                var day = days[i];
                int index = i + first;
                var row = WxDayRow(day, index, lo, hi, index == 0 ? f.Current.Temp : null, Deg);
                if (_cyber) { week.Children.Add(row); continue; }
                bool on = index == selected;
                row.Height = 16;
                var pick = new Border { Child = row, CornerRadius = SurfaceRadius(5), Cursor = Cursors.Hand,
                    Padding = new Thickness(4, 0, 4, 0), Background = on ? Frozen(A(SectionTint, 0x29)) : Brushes.Transparent,
                    ToolTip = day.Date.ToString("ddd d MMM", WxCulture) + " · " + WxSays(day.Code) + " · " + string.Format(Loc.T("{0}% rain"), day.Rain) };
                pick.MouseEnter += (_, _) => pick.Background = Frozen(A(SectionTint, 0x40));
                pick.MouseLeave += (_, _) => pick.Background = on ? Frozen(A(SectionTint, 0x29)) : Brushes.Transparent;
                pick.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
                pick.MouseLeftButtonUp += (_, e) => { e.Handled = true; WxSelect(index == 0 || on ? null : day.Date); };
                week.Children.Add(pick);
            }
        }
        Grid.SetRow(week, 1);
        right.Children.Add(week);
        Grid.SetColumn(right, 2);
        root.Children.Add(right);
        _wxPage.Children.Add(root);
    }

    FrameworkElement WxDayRow(Wx.Day d, int index, double lo, double hi, double? now, Func<double, string> deg)
    {
        var row = new Grid { Height = 17.5 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(30) });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(30) });
        var name = WxText(index == 0 ? Loc.T("Today (daily forecast)", "Today") : Cap(d.Date.ToString("ddd", WxCulture)), 10.5, WxInk);
        if (index == 0) name.FontWeight = FontWeights.SemiBold;
        row.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center, Child = name });
        var icon = WxIcon(Wx.Describe(d.Code).Kind, true, 13);
        icon.HorizontalAlignment = HorizontalAlignment.Left;
        Grid.SetColumn(icon, 1);
        row.Children.Add(icon);
        var min = WxText(deg(d.Min), 10.5, WxSoft).Also(t => { t.HorizontalAlignment = HorizontalAlignment.Right; t.VerticalAlignment = VerticalAlignment.Center; });
        Grid.SetColumn(min, 2);
        row.Children.Add(min);
        var max = WxText(deg(d.Max), 10.5, WxInk).Also(t => { t.HorizontalAlignment = HorizontalAlignment.Right; t.VerticalAlignment = VerticalAlignment.Center; });
        Grid.SetColumn(max, 4);
        row.Children.Add(max);

        // the bar: the week's span is the track, the day's low to high is lit, warm or cold by its own temperatures
        var bar = new Grid { Height = 4, Margin = new Thickness(8, 0, 2, 0), VerticalAlignment = VerticalAlignment.Center };
        bar.Children.Add(new Border { CornerRadius = new CornerRadius(2), Background = Frozen(A(WxInk, 0x16)) });
        var span = new Grid();
        span.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0, d.Min - lo), GridUnitType.Star) });
        span.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0.4, d.Max - d.Min), GridUnitType.Star) });
        span.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0, hi - d.Max), GridUnitType.Star) });
        var lit = new Border { CornerRadius = new CornerRadius(2), Background = Frozen(new LinearGradientBrush(WxTint(TempColor(d.Min)), WxTint(TempColor(d.Max)), 0)) };
        Grid.SetColumn(lit, 1);
        span.Children.Add(lit);
        bar.Children.Add(span);
        if (now is { } t)
        {
            // where it is right now, on today's bar
            double at = Math.Clamp(t, lo, hi);
            var dot = new Grid { Margin = new Thickness(0, -2, 0, -2) };
            dot.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0, at - lo), GridUnitType.Star) });
            dot.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
            dot.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0, hi - at), GridUnitType.Star) });
            var e = new Ellipse { Width = 8, Height = 8, Fill = Frozen(WxInk), Stroke = Frozen(Color.FromArgb(0xE0, 0x10, 0x10, 0x12)), StrokeThickness = 1.5, Margin = new Thickness(-4, 0, 4, 0) };
            Grid.SetColumn(e, 1);
            dot.Children.Add(e);
            bar.Children.Add(dot);
        }
        Grid.SetColumn(bar, 3);
        row.Children.Add(bar);
        return row;
    }

    // ───────────── the sky and the hours ─────────────

    /// <summary>The sky's two colours, top and bottom: the weather, by day or by night, warm when the sun is rising or setting.</summary>
    static (Color Top, Color Bottom) WxSkyColors(Wx.Kind kind, bool day, bool turning)
    {
        static Color C(uint v) => Color.FromRgb((byte)(v >> 16), (byte)(v >> 8), (byte)v);
        if (turning && kind is Wx.Kind.Clear or Wx.Kind.PartlyCloudy) return day ? (C(0x2E2A55), C(0xB0603E)) : (C(0x1D1C40), C(0x8E4B45));
        return kind switch
        {
            Wx.Kind.Clear => day ? (C(0x1B4C88), C(0x3C7CC0)) : (C(0x070B1C), C(0x18224A)),
            Wx.Kind.PartlyCloudy => day ? (C(0x255079), C(0x557FA8)) : (C(0x0B1024), C(0x222A44)),
            Wx.Kind.Cloudy => day ? (C(0x323E4B), C(0x55616E)) : (C(0x13161C), C(0x292E37)),
            Wx.Kind.Fog => day ? (C(0x393F47), C(0x5A616A)) : (C(0x181B20), C(0x2F333A)),
            Wx.Kind.Rain => day ? (C(0x222E3B), C(0x3A4A5C)) : (C(0x0E131A), C(0x212A35)),
            Wx.Kind.Snow => day ? (C(0x374760), C(0x6A7C99)) : (C(0x151C2B), C(0x2D3951)),
            Wx.Kind.Storm => (C(0x16141E), C(0x332F48)),
            _ => (C(0x1E2530), C(0x343D4A)),
        };
    }

    /// <summary>
    /// The "now" card on its sky: the hour's light (a sun glow by day, warm at sunrise and sunset; a moon's glow and a
    /// few stars by night), drifting clouds, and rain, snow or a storm falling when it is. All of it moves only while the
    /// card is on screen, and stays still on battery saver.
    /// </summary>
    FrameworkElement WxSky(Wx.Forecast f, FrameworkElement content, Wx.Day? chosen)
    {
        var kind = Wx.Describe(chosen?.Code ?? f.Current.Code).Kind;
        bool day = chosen != null || f.Current.IsDay, turning = chosen == null && f.Hours.Count > 1 && f.Hours[1].IsDay != day;
        var (top, bottom) = WxSkyColors(kind, day, turning);
        const double W = 152, H = 204;
        var card = new Grid();
        double radius = _cyber ? 0 : 14;
        card.Children.Add(new Border
        {
            CornerRadius = new CornerRadius(radius), BorderThickness = new Thickness(1), BorderBrush = Frozen(A(WxInk, 0x16)),
            Background = Frozen(new LinearGradientBrush(WxTint(top), WxTint(bottom), 90)),
        });
        var fx = new Canvas { IsHitTestVisible = false, ClipToBounds = true };
        card.Children.Add(fx);
        card.Children.Add(content);
        card.SizeChanged += (_, e) => fx.Clip = new RectangleGeometry(new Rect(e.NewSize), radius, radius);
        var moving = new List<(IAnimatable On, DependencyProperty P, AnimationTimeline A)>();
        var rnd = new Random((chosen?.Code ?? f.Current.Code) * 31 + (day ? 1 : 0)); // (the same sky each time it's drawn: no reshuffle)

        Ellipse Glow(double x, double y, double size, Color c, byte alpha)
        {
            var g = new RadialGradientBrush(A(c, alpha), A(c, 0)); g.Freeze();
            var e = new Ellipse { Width = size, Height = size, Fill = g };
            Canvas.SetLeft(e, x - size / 2); Canvas.SetTop(e, y - size / 2);
            fx.Children.Add(e);
            return e;
        }
        // the light
        if (kind is Wx.Kind.Clear or Wx.Kind.PartlyCloudy)
        {
            if (day || turning) Glow(W - 24, turning ? H - 10 : 10, turning ? 200 : 150, WxTint(turning ? Color.FromRgb(0xFF, 0xA8, 0x5C) : Color.FromRgb(0xFF, 0xE6, 0x9A)), (byte)(turning ? 0x80 : 0x5C));
            else
            {
                Glow(W - 28, 22, 90, Color.FromRgb(0xC8, 0xD4, 0xFF), 0x40);
                for (int i = 0; i < 16; i++)
                {
                    double s = rnd.NextDouble() < 0.25 ? 2 : 1.3;
                    var star = new Ellipse { Width = s, Height = s, Fill = Brushes.White, Opacity = 0.25 + rnd.NextDouble() * 0.5 };
                    Canvas.SetLeft(star, rnd.NextDouble() * W); Canvas.SetTop(star, rnd.NextDouble() * H * 0.62);
                    fx.Children.Add(star);
                    if (i % 3 == 0) moving.Add((star, OpacityProperty, new DoubleAnimation(0.15, 0.85, TimeSpan.FromSeconds(1.6 + rnd.NextDouble() * 2)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, BeginTime = TimeSpan.FromSeconds(rnd.NextDouble() * 2) }));
                }
            }
        }
        // Clouds drift behind the ridgeline.
        int clouds = kind switch { Wx.Kind.PartlyCloudy => 2, Wx.Kind.Cloudy or Wx.Kind.Rain or Wx.Kind.Storm or Wx.Kind.Snow => 3, Wx.Kind.Fog => 4, _ => 0 };
        for (int i = 0; i < clouds; i++)
        {
            var tone = kind == Wx.Kind.Storm || !day ? Color.FromRgb(0x8A, 0x92, 0xA6) : Colors.White;
            var cl = Glow(30 + i * 52, 18 + (i % 2) * 34 + (kind == Wx.Kind.Fog ? 60 : 0), 120 + i * 14, tone, (byte)(kind == Wx.Kind.Fog ? 0x2C : 0x22));
            var tt = new TranslateTransform();
            cl.RenderTransform = tt;
            moving.Add((tt, TranslateTransform.XProperty, new DoubleAnimation(-14 - i * 4, 14 + i * 4, TimeSpan.FromSeconds(14 + i * 5)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase() }));
        }
        // A small landscape, in the same light as the sky. Keep the lower slope dark
        // so the readings stay legible even in daylight and during snowfall.
        if (kind is Wx.Kind.Clear or Wx.Kind.PartlyCloudy)
        {
            var light = WxTint(day ? Color.FromRgb(255, 231, 163) : Color.FromRgb(219, 234, 255));
            Glow(116, day ? 63 : 52, 96, light, 0x80);
            var disc = new Path
            {
                Data = day ? new EllipseGeometry(new Point(13, 13), 13, 13) : Geometry.Parse("M17,1 A13,13 0 1 0 25,19 A12,12 0 0 1 17,1 Z"),
                Fill = Frozen(new LinearGradientBrush(Colors.White, light, 90)),
            };
            Canvas.SetLeft(disc, 103);
            Canvas.SetTop(disc, day ? 50 : 39);
            fx.Children.Add(disc);
        }
        void Ridge(string path, Color fill) => fx.Children.Add(new Path { Data = Geometry.Parse(path), Fill = Frozen(fill) });
        var shadow = WxTint(day ? Color.FromRgb(11, 30, 52) : Color.FromRgb(6, 11, 24));
        Ridge("M0,72 L12,77 21,76 44,85 65,79 76,83 93,74 98,75 116,69 128,73 152,60 V204 H0 Z", A(shadow, 0x4C));
        Ridge("M0,90 C24,84 30,87 52,93 S81,90 96,85 L108,83 124,76 138,79 152,72 V204 H0 Z", A(shadow, 0x80));
        Ridge("M0,75 Q24,79 40,88 T94,104 Q119,100 152,86 V204 H0 Z", A(shadow, 0xBC));
        Ridge("M0,111 Q42,119 87,107 T152,93 V204 H0 Z", A(shadow, 0xCF));
        // falling: rain in slanted streaks, snow in slow swaying flakes
        if (kind is Wx.Kind.Rain or Wx.Kind.Storm)
        {
            var drop = Frozen(Color.FromArgb(0x70, 0xB8, 0xD8, 0xFF));
            for (int i = 0; i < 26; i++)
            {
                double len = 6 + rnd.NextDouble() * 5;
                var l = new Line { X1 = 0, Y1 = 0, X2 = -len * 0.22, Y2 = len, Stroke = drop, StrokeThickness = 1, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round, Opacity = 0.5 + rnd.NextDouble() * 0.5 };
                var tt = new TranslateTransform(rnd.NextDouble() * (W + 20), -20);
                l.RenderTransform = tt;
                fx.Children.Add(l);
                double sec = 0.7 + rnd.NextDouble() * 0.45, x0 = tt.X;
                var begin = TimeSpan.FromSeconds(rnd.NextDouble() * sec);
                moving.Add((tt, TranslateTransform.YProperty, new DoubleAnimation(-16, H + 8, TimeSpan.FromSeconds(sec)) { RepeatBehavior = RepeatBehavior.Forever, BeginTime = begin }));
                moving.Add((tt, TranslateTransform.XProperty, new DoubleAnimation(x0, x0 - (H + 24) * 0.22, TimeSpan.FromSeconds(sec)) { RepeatBehavior = RepeatBehavior.Forever, BeginTime = begin }));
            }
        }
        if (kind == Wx.Kind.Snow)
        {
            for (int i = 0; i < 22; i++)
            {
                double s = 1.6 + rnd.NextDouble() * 2.2;
                var flake = new Ellipse { Width = s, Height = s, Fill = Brushes.White, Opacity = 0.45 + rnd.NextDouble() * 0.45 };
                var tt = new TranslateTransform(rnd.NextDouble() * W, -10);
                flake.RenderTransform = tt;
                fx.Children.Add(flake);
                double sec = 5 + rnd.NextDouble() * 4, x0 = tt.X;
                moving.Add((tt, TranslateTransform.YProperty, new DoubleAnimation(-8, H + 6, TimeSpan.FromSeconds(sec)) { RepeatBehavior = RepeatBehavior.Forever, BeginTime = TimeSpan.FromSeconds(-rnd.NextDouble() * sec) }));
                moving.Add((tt, TranslateTransform.XProperty, new DoubleAnimation(x0 - 6, x0 + 6, TimeSpan.FromSeconds(1.8 + rnd.NextDouble() * 1.5)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } }));
            }
        }
        if (kind == Wx.Kind.Storm)
        {
            // now and then, the sky lights up
            var flash = new Border { Width = W, Height = H, Background = Brushes.White, Opacity = 0 };
            fx.Children.Add(flash);
            var k = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromSeconds(7.5), RepeatBehavior = RepeatBehavior.Forever };
            foreach (var (t, v) in new[] { (0.0, 0.0), (5.0, 0.0), (5.08, 0.16), (5.2, 0.0), (5.32, 0.09), (5.6, 0.0) }) k.KeyFrames.Add(new LinearDoubleKeyFrame(v, KeyTime.FromTimeSpan(TimeSpan.FromSeconds(t))));
            moving.Add((flash, OpacityProperty, k));
        }
        var shade = new LinearGradientBrush(A(shadow, 0), A(shadow, 0xD0), 90);
        var foreground = new Border { Width = W, Height = 116, Background = Frozen(shade) };
        Canvas.SetTop(foreground, H - foreground.Height);
        fx.Children.Add(foreground);
        // falling streaks start at their top before the first frame (none caught mid-screen while still)
        if (moving.Count > 0 && !ReduceMotion)
        {
            void Run(bool on) { foreach (var (o, p, a) in moving) o.BeginAnimation(p, on ? a : null); }
            fx.IsVisibleChanged += (_, e) => Run((bool)e.NewValue && !ReduceMotion);
            if (fx.IsVisible) Run(true);
        }
        else if (kind is Wx.Kind.Rain or Wx.Kind.Storm or Wx.Kind.Snow)
            foreach (var (o, p, a) in moving) if (o is TranslateTransform tt && p == TranslateTransform.YProperty) tt.Y = rnd.NextDouble() * H; // (still: drops spread over the sky)
        return card;
    }

    /// <summary>
    /// The hours' temperatures as one smooth line, each point coloured cold to warm, its degrees above it; the chance of
    /// rain as faint blue bars underneath.
    /// </summary>
    FrameworkElement WxCurve(List<Wx.Hour> hs, Func<double, string> deg)
    {
        double Hh = _cyber ? 43 : 32;
        var c = new Canvas { Height = Hh, Margin = new Thickness(0, 2, 0, 0) };
        if (hs.Count < 2) return c;
        double lo = hs.Min(h => h.Temp), hi = Math.Max(hs.Max(h => h.Temp), lo + 1);
        c.SizeChanged += (_, e) =>
        {
            double w = e.NewSize.Width;
            if (w <= 0) return;
            c.Children.Clear();
            double cw = w / hs.Count;
            var pts = hs.Select((h, i) => new Point(cw * (i + 0.5), Hh - 6 - (Hh - 26) * (h.Temp - lo) / (hi - lo))).ToList();
            for (int i = 0; i < hs.Count; i++)
                if (hs[i].Rain >= 10)
                {
                    double bh = 2 + 10 * hs[i].Rain / 100.0;
                    var bar = new Rectangle { Width = 12, Height = bh, RadiusX = 2, RadiusY = 2, Fill = Frozen(A(WxTint(WxRainC), (byte)(0x30 + hs[i].Rain))) };
                    Canvas.SetLeft(bar, pts[i].X - 6); Canvas.SetTop(bar, Hh - bh);
                    c.Children.Add(bar);
                }
            var line = new StreamGeometry();
            using (var g = line.Open())
            {
                g.BeginFigure(pts[0], false, false);
                for (int i = 0; i < pts.Count - 1; i++)
                {
                    Point p0 = pts[Math.Max(0, i - 1)], p1 = pts[i], p2 = pts[i + 1], p3 = pts[Math.Min(pts.Count - 1, i + 2)];
                    g.BezierTo(new Point(p1.X + (p2.X - p0.X) / 6, p1.Y + (p2.Y - p0.Y) / 6), new Point(p2.X - (p3.X - p1.X) / 6, p2.Y - (p3.Y - p1.Y) / 6), p2, true, true);
                }
            }
            line.Freeze();
            var ink = new LinearGradientBrush { MappingMode = BrushMappingMode.Absolute, StartPoint = new Point(0, 0), EndPoint = new Point(w, 0) };
            for (int i = 0; i < hs.Count; i++) ink.GradientStops.Add(new GradientStop(WxTint(TempColor(hs[i].Temp)), pts[i].X / w));
            ink.Freeze();
            var area = new PathGeometry();
            area.AddGeometry(line);
            area.Figures[0].Segments.Add(new LineSegment(new Point(pts[^1].X, Hh), false));
            area.Figures[0].Segments.Add(new LineSegment(new Point(pts[0].X, Hh), false));
            area.Figures[0].IsClosed = true;
            area.Figures[0].IsFilled = true;
            var mid = WxTint(TempColor((lo + hi) / 2));
            c.Children.Add(new Path { Data = area, Fill = Frozen(new LinearGradientBrush(A(mid, 0x46), A(mid, 0x00), 90)) });
            c.Children.Add(new Path { Data = line, Stroke = ink, StrokeThickness = 1.6, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round });
            for (int i = 0; i < hs.Count; i++)
            {
                double s = i == 0 ? 7 : 5;
                var dot = new Ellipse { Width = s, Height = s, Fill = Frozen(WxTint(TempColor(hs[i].Temp))), Stroke = Frozen(Color.FromRgb(0x0C, 0x0C, 0x0E)), StrokeThickness = 1.5 };
                Canvas.SetLeft(dot, pts[i].X - s / 2); Canvas.SetTop(dot, pts[i].Y - s / 2);
                c.Children.Add(dot);
                var t = WxText(deg(hs[i].Temp), 10.5, i == 0 ? WxInk : A(WxInk, 0xD0));
                t.Width = cw; t.TextAlignment = TextAlignment.Center;
                Canvas.SetLeft(t, pts[i].X - cw / 2); Canvas.SetTop(t, pts[i].Y - 17);
                c.Children.Add(t);
            }
        };
        return c;
    }

    // ───────────── finding the place ─────────────

    FrameworkElement WxFindView()
    {
        var root = new DockPanel { Margin = new Thickness(22, 6, 22, 4) };
        var st = new StackPanel();
        DockPanel.SetDock(st, Dock.Top);
        root.Children.Add(st);
        var heading = new DockPanel();
        void Cancel()
        {
            _wxAsk?.Cancel();
            _wxAsk = null;
            _wxSearching = false;
            _wxFound = null;
            _wxFindNote = "";
            EndWorkTyping(giveBack: true);
            WxRender();
        }
        if (_wx?.Place != null)
        {
            var close = new Border { Child = Glyph("\uE711", 11, Frozen(WxSoft)), Width = 26, Height = 26,
                Background = Brushes.Transparent, Cursor = Cursors.Hand, ToolTip = Loc.T("Close") };
            DockPanel.SetDock(close, Dock.Right);
            close.MouseLeftButtonUp += (_, e) => { e.Handled = true; Cancel(); };
            heading.Children.Add(close);
        }
        heading.Children.Add(WxIcon(Wx.Kind.PartlyCloudy, true, 24).Also(i => i.Margin = new Thickness(0, 0, 8, 0)));
        st.Children.Add(heading);
        heading.Children.Add(WxText(Loc.T("Weather for a place"), 16, WxInk).Also(t => { t.FontWeight = FontWeights.SemiBold; t.VerticalAlignment = VerticalAlignment.Center; t.TextTrimming = TextTrimming.CharacterEllipsis; }));
        st.Children.Add(WxText(Loc.T("Type a city: Pixo keeps it, and asks for its forecast only while this page is open"), 11, WxSoft).Also(t => { t.TextWrapping = TextWrapping.Wrap; t.Margin = new Thickness(0, 3, 0, 10); }));
        _wxBox = new TextBox
        {
            FontFamily = ThemeText, FontSize = 12, Foreground = Frozen(WxInk), CaretBrush = Frozen(Skin.Accent), SelectionBrush = Frozen(Skin.Accent),
            Background = Brushes.Transparent, BorderThickness = new Thickness(0), Padding = new Thickness(10, 0, 38, 0), VerticalContentAlignment = VerticalAlignment.Center, FocusVisualStyle = null,
        };
        var ghost = WxText(Loc.T("Type a city"), 12, WxSoft);
        ghost.IsHitTestVisible = false;
        ghost.VerticalAlignment = VerticalAlignment.Center;
        ghost.Margin = new Thickness(12, 0, 0, 1);

        _wxBox.PreviewMouseLeftButtonDown += (_, _) => { _maybeSwipe = false; BeginWorkTyping(_wxBox); };
        var box = _wxBox;
        box.TextChanged += (_, _) => ghost.Visibility = box.Text.Length > 0 ? Visibility.Collapsed : Visibility.Visible;
        _wxBox.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter) { e.Handled = true; WxSearch(box.Text); }
            else if (e.Key == Key.Escape)
            {
                e.Handled = true;
                Cancel();
            }
        };
        var search = new Border { Child = Glyph("\uE721", 13, Frozen(WxInk)), Background = Brushes.Transparent, Width = 34,
            Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Right, ToolTip = Loc.T("Search") };
        search.MouseLeftButtonDown += (_, e) => e.Handled = true;
        search.MouseLeftButtonUp += (_, e) => { e.Handled = true; WxSearch(box.Text); };
        var frame = new Border
        {
            Height = 32, Child = new Grid { Children = { _wxBox, ghost, search } }, CornerRadius = new CornerRadius(_cyber ? 0 : 9), BorderThickness = new Thickness(1),
            Background = Frozen(_cyber ? Color.FromArgb(0x90, 0x00, 0x00, 0x00) : A(WxInk, 0x0C)), BorderBrush = Frozen(_cyber ? A(CyCyan, 0x60) : WxLine), Cursor = Cursors.IBeam,
        };
        frame.MouseLeftButtonDown += (_, e) => { _maybeSwipe = false; BeginWorkTyping(box); e.Handled = true; };
        if (_cyber) NeonCorner(frame, 6, 0);
        st.Children.Add(frame);

        var list = new StackPanel { Margin = new Thickness(0, 6, 0, 0) };
        if (_wxSearching) list.Children.Add(WxText(Loc.T("Looking…"), 11, WxSoft).Also(t => t.Margin = new Thickness(2, 4, 0, 0)));
        else if (_wxFindNote.Length > 0) list.Children.Add(WxText(_wxFindNote, 11, WxSoft).Also(t => t.Margin = new Thickness(2, 4, 0, 0)));
        foreach (var p in _wxFound ?? new List<Wx.Place>())
        {
            var where = string.Join(", ", new[] { p.Region, p.Country }.Where(s => !string.IsNullOrWhiteSpace(s)));
            var line = new TextBlock { FontFamily = ThemeText, FontSize = 11.5, TextTrimming = TextTrimming.CharacterEllipsis };
            line.Inlines.Add(new System.Windows.Documents.Run(p.Name) { Foreground = Frozen(WxInk) });
            if (where.Length > 0) line.Inlines.Add(new System.Windows.Documents.Run("  " + where) { Foreground = Frozen(WxSoft) });
            var row = new Border { Child = line, ToolTip = p.Name + "  " + where, Padding = new Thickness(10, 6, 10, 6), CornerRadius = new CornerRadius(_cyber ? 0 : 7), Background = Brushes.Transparent, Cursor = Cursors.Hand };
            row.MouseEnter += (_, _) => row.Background = Frozen(A(WxInk, 0x12));
            row.MouseLeave += (_, _) => row.Background = Brushes.Transparent;
            var pick = p;
            row.MouseLeftButtonUp += (_, e) => { e.Handled = true; WxChoose(pick); };
            list.Children.Add(row);
        }
        root.Children.Add(new ScrollViewer { Content = list, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false });
        return root;
    }

    async void WxSearch(string text)
    {
        if (text.Trim().Length < 2) return;
        _wxAsk?.Cancel();
        using var cts = _wxAsk = new CancellationTokenSource();
        _wxFound = new();
        _wxSearching = true;
        _wxFindNote = "";
        string keep = text;
        WxRender();
        WxRefocus(keep);
        try
        {
            var results = await Task.Run(() => Wx.SearchAsync(text, cts.Token));
            if (_wxAsk != cts) return;
            _wxFound = results;
            if (_wxFound.Count == 0) _wxFindNote = Loc.T("No place found by that name");
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested) { return; }
        catch (Exception ex) { if (_wxAsk != cts) return; _wxFound = new(); _wxFindNote = Loc.T("No connection · try again"); AppLog.Write("weather: search: " + ex.GetBaseException().Message); }
        finally { if (_wxAsk == cts) { _wxAsk = null; _wxSearching = false; } }
        keep = _wxBox?.Text ?? keep;
        WxRender();
        WxRefocus(keep);
    }

    /// <summary>The list was drawn again: the box comes back with what you typed, still taking the keys.</summary>
    void WxRefocus(string text)
    {
        if (_wxBox == null) return;
        _wxBox.Text = text;
        _wxBox.CaretIndex = text.Length;
        if (_page == WeatherPage && _workTyping && !_launcherOpen) BeginWorkTyping(_wxBox);
    }

    void WxChoose(Wx.Place p)
    {
        if (_wx == null) return;
        EndWorkTyping(giveBack: true);
        FeelSound(Services.Sfx.Cue.Tap);
        _wxSelectedDay = null;
        _wx.Place = p;
        _wx.Last = null;
        _wxFound = null;
        SaveWeather();
        WxFetch(replace: true);
    }

    // ───────────── small pieces ─────────────

    static readonly Color WxRainC = Color.FromRgb(0x6C, 0xB4, 0xFF), WxSunC = Color.FromRgb(0xF5, 0xC4, 0x51);

    /// <summary>The sky in words ("Clear" has its own key: alone it reads "empty" in the other languages).</summary>
    static string WxSays(int code) => Wx.Describe(code).Label is var l && l == "Clear" ? Loc.T("Clear sky", l) : Loc.T(l);

    static CultureInfo WxCulture => Loc.Lang == "en" ? CultureInfo.CurrentCulture : CultureInfo.GetCultureInfo(Loc.Lang);

    static string WxHour(DateTime t) => CultureInfo.CurrentCulture.DateTimeFormat.ShortTimePattern.Contains('t') ? t.ToString("h tt", CultureInfo.CurrentCulture) : t.ToString("HH", CultureInfo.CurrentCulture);

    TextBlock WxText(string text, double size, Color c) => new() { Text = text, FontFamily = ThemeText, FontSize = size, Foreground = Frozen(c) };

    /// <summary>Cold to warm: ice blue under 0°, teal at 10°, gold at 20°, orange from 30° (°C, whatever is shown).</summary>
    internal static Color TempColor(double c)
    {
        (double T, Color C)[] stops = { (0, Color.FromRgb(0x7F, 0xB3, 0xFF)), (10, Color.FromRgb(0x5F, 0xD4, 0xC4)), (20, Color.FromRgb(0xF5, 0xC4, 0x51)), (30, Color.FromRgb(0xFF, 0x8A, 0x50)) };
        if (c <= stops[0].T) return stops[0].C;
        for (int i = 1; i < stops.Length; i++)
            if (c <= stops[i].T)
            {
                double k = (c - stops[i - 1].T) / (stops[i].T - stops[i - 1].T);
                Color a = stops[i - 1].C, b = stops[i].C;
                return Color.FromRgb((byte)(a.R + (b.R - a.R) * k), (byte)(a.G + (b.G - a.G) * k), (byte)(a.B + (b.B - a.B) * k));
            }
        return stops[^1].C;
    }

    /// <summary>The sky as a small line drawing (one stroke for all): sun, moon, cloud, rain, snow, storm, fog.</summary>
    FrameworkElement WxIcon(Wx.Kind kind, bool day, double size)
    {
        var c = new Canvas { Width = 24, Height = 24 };
        Color ink = A(WxInk, 0xD8), sun = WxTint(WxSunC), rain = WxTint(WxRainC);
        void P(string data, Color stroke, Color? fill = null) => c.Children.Add(new Path
        {
            Data = Geometry.Parse(data), Stroke = Frozen(stroke), StrokeThickness = 1.7, Fill = fill is { } f ? Frozen(f) : null,
            StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round, StrokeLineJoin = PenLineJoin.Round,
        });
        const string Cloud = "M7,18 H17 A4,4 0 0 0 17.3,10 A5.5,5.5 0 0 0 6.6,11.2 A3.4,3.4 0 0 0 7,18 Z";
        const string CloudHigh = "M7,14.5 H17 A4,4 0 0 0 17.3,6.5 A5.5,5.5 0 0 0 6.6,7.7 A3.4,3.4 0 0 0 7,14.5 Z";
        void SunAt(double x, double y, double r, double ray)
        {
            P(FormattableString.Invariant($"M{x - r},{y} A{r},{r} 0 1 0 {x + r},{y} A{r},{r} 0 1 0 {x - r},{y} Z"), sun);
            for (int i = 0; i < 8; i++)
            {
                double a = i * Math.PI / 4, c1 = Math.Cos(a), s1 = Math.Sin(a);
                P(FormattableString.Invariant($"M{x + c1 * (r + 2.2):0.##},{y + s1 * (r + 2.2):0.##} L{x + c1 * (r + 2.2 + ray):0.##},{y + s1 * (r + 2.2 + ray):0.##}"), sun);
            }
        }
        const string Moon = "M15.5,4.5 A8,8 0 1 0 19.5,15.5 A6.5,6.5 0 1 1 15.5,4.5 Z";
        switch (kind)
        {
            case Wx.Kind.Clear:
                if (day) SunAt(12, 12, 4, 2.3); else P(Moon, ink);
                break;
            case Wx.Kind.PartlyCloudy:
                if (day) SunAt(9, 8.5, 3, 1.6); else P("M10.5,3 A5.5,5.5 0 1 0 15,10.5 A4.4,4.4 0 1 1 10.5,3 Z", ink);
                P("M9,20 H18 A3.4,3.4 0 0 0 18.2,13.2 A4.6,4.6 0 0 0 9.3,14.2 A2.9,2.9 0 0 0 9,20 Z", ink, Color.FromArgb(0xF0, 0x14, 0x14, 0x16));
                break;
            case Wx.Kind.Cloudy:
                P(Cloud, ink);
                break;
            case Wx.Kind.Fog:
                P("M4,9 H20 M6,13 H18 M4,17 H20", ink);
                break;
            case Wx.Kind.Rain:
                P(CloudHigh, ink);
                P("M8.5,17.5 L7.5,20.5 M12.5,17.5 L11.5,20.5 M16.5,17.5 L15.5,20.5", rain);
                break;
            case Wx.Kind.Snow:
                P(CloudHigh, ink);
                foreach (var (x, y) in new[] { (8.5, 18.5), (12.5, 20.5), (16.5, 18.5) })
                    c.Children.Add(new Ellipse { Width = 2.2, Height = 2.2, Fill = Frozen(ink), Margin = new Thickness(x - 1.1, y - 1.1, 0, 0) });
                break;
            case Wx.Kind.Storm:
                P(CloudHigh, ink);
                P("M12.5,15.5 L10.5,19 H13.5 L11.5,22.5", sun);
                break;
        }
        return new Viewbox { Width = size, Height = size, Child = c, HorizontalAlignment = HorizontalAlignment.Center };
    }
}
