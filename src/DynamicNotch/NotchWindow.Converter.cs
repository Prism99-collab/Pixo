using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Converter page: Units (length, weight, temperature, volume, speed, area, data, time) or Currency (daily rates,
/// Services/Fx). One card with two lines, the amount you have over what it makes, and a swap between them; type in
/// either line and the other follows, and the wheel over a number steps it (Shift: by ten). A click on a line's unit
/// opens the list right on the page (currencies can be searched). Under the card: what one unit is worth in the other,
/// and for currencies how fresh the rates are. The last choices are kept in converter.json.
/// </summary>
public partial class NotchWindow
{
    const int ConverterPage = 10;

    sealed class CvState
    {
        public string Mode { get; set; } = "units";
        public string Cat { get; set; } = "Length";
        public Dictionary<string, string[]> Pairs { get; set; } = new();
        public string[] Cur { get; set; } = { "EUR", "USD" };
        public string Value { get; set; } = "100";
    }

    static readonly string[] CvFirstCurrencies = { "EUR", "USD", "GBP", "MAD", "JPY", "CHF", "CAD", "AUD", "CNY", "INR", "AED", "SAR", "TRY" };
    static string CvFile => Path.Combine(Settings.Folder, "converter.json");

    CvState? _cv;
    Grid? _cvPage, _cvBody, _cvSheet;
    TextBox? _cvLeft, _cvRight;
    TextBlock? _cvNote, _cvFresh;
    System.Windows.Shapes.Ellipse? _cvFreshDot;
    string? _cvBuiltFor;
    bool _cvWriting, _cvSpin;
    DispatcherTimer? _cvSave;
    Fx.Rates? _cvRates;
    bool _cvAsking;

    Color CvInk => Skin.Lit;
    Color CvSoft => Skin.Label;
    Color CvLine => Skin.Line;
    Color CvAcc => _cyber ? CyYellow : Skin.Accent;
    bool CvMoney => _cv?.Mode == "currency";
    FontFamily CvIcons => (FontFamily)FindResource("IconFont");

    Grid BuildConverterPage()
    {
        _cvPage = new Grid { Width = PageWidth, Height = 216 };
        RebuildConverterPage();
        // new rates (the background keeps them a day fresh at most) show at once
        Fx.Updated += r => Dispatcher.BeginInvoke(() => { _cvRates = r; if (CvMoney) CvConvert(fromLeft: true); });
        Fx.KeepFresh();
        _ = Task.Run(() => Fx.NameOf("EUR")); // (the currencies' names, read once off the screen's thread)
        return _cvPage;
    }

    void OnConverterShown()
    {
        if (_cvBuiltFor != Skin.Key + "|" + _accent) RebuildConverterPage();
        if (CvMoney) CvAskRates();
    }

    CvState CvLoad()
    {
        try
        {
            if (File.Exists(CvFile) && JsonSerializer.Deserialize<CvState>(File.ReadAllText(CvFile)) is { } s)
            {
                // whatever the file says, the page gets choices it can build with
                if (s.Mode is not ("units" or "currency")) s.Mode = "units";
                if (Converter.Find(s.Cat) == null) s.Cat = "Length";
                s.Pairs ??= new();
                if (s.Cur is not { Length: 2 } || s.Cur.Any(c => c is not { Length: 3 })) s.Cur = new[] { "EUR", "USD" };
                s.Value ??= "100";
                return s;
            }
        }
        catch (Exception ex) { AppLog.Write("converter: choices unreadable: " + ex.Message); }
        return new CvState();
    }

    /// <summary>The choices are written a second after the last change (not on every key).</summary>
    void CvSaveSoon()
    {
        _cvSave ??= new DispatcherTimer(DispatcherPriority.Background, Dispatcher) { Interval = TimeSpan.FromSeconds(1) };
        _cvSave.Tick -= CvSaveNow;
        _cvSave.Tick += CvSaveNow;
        _cvSave.Stop();
        _cvSave.Start();
    }

    void CvSaveNow(object? sender, EventArgs e)
    {
        _cvSave?.Stop();
        try { WeatherService.SafeWrite(CvFile, JsonSerializer.Serialize(_cv)); } catch (Exception ex) { AppLog.Write("converter: not saved: " + ex.Message); }
    }

    /// <summary>The two units in use: the category's pair (yours, or its usual one), or the two currencies.</summary>
    string[] CvPair()
    {
        var s = _cv!;
        if (CvMoney) return s.Cur;
        var cat = Converter.Find(s.Cat) ?? Converter.Categories[0];
        if (!s.Pairs.TryGetValue(cat.Key, out var p) || p.Length != 2 || Converter.Find(cat.Key, p[0]) == null || Converter.Find(cat.Key, p[1]) == null)
            s.Pairs[cat.Key] = p = new[] { cat.From, cat.To };
        return p;
    }

    string CvName(string unit) => CvMoney ? unit : Loc.T(Converter.Find(_cv!.Cat, unit)?.Name ?? unit);

    /// <summary>The currencies offered first: the one of this PC's region, then the common ones.</summary>
    static IEnumerable<string> CvQuickCurrencies()
    {
        string? home = null;
        try { home = System.Globalization.RegionInfo.CurrentRegion.ISOCurrencySymbol; } catch { }
        return (home is { Length: 3 } ? new[] { home } : Array.Empty<string>()).Concat(CvFirstCurrencies).Distinct();
    }

    void RebuildConverterPage()
    {
        if (_cvPage == null) return;
        _cv ??= CvLoad();
        if (Converter.Find(_cv.Cat) == null) _cv.Cat = "Length";
        _cvBuiltFor = Skin.Key + "|" + _accent;
        _cvPage.Children.Clear();
        _cvSheet = null;
        var root = new Grid { Margin = new Thickness(14, 2, 14, 6) };
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(28) });
        root.RowDefinitions.Add(new RowDefinition());
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(18) });
        var pair = CvPair();

        // the head: Units · Currency, then the categories (or the usual currencies), sliding sideways under the wheel
        var head = new Grid();
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new ColumnDefinition());
        var chips = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        FrameworkElement? picked = null;
        if (!CvMoney)
        {
            foreach (var c in Converter.Categories)
            {
                var key = c.Key;
                var chip = CvChip(Cap(Loc.T(key)), key == _cv.Cat, () => { _cv.Cat = key; CvSaveSoon(); RebuildConverterPage(); }, framed: false);
                if (key == _cv.Cat) picked = chip;
                chips.Children.Add(chip);
            }
        }
        else
        {
            // a click puts that currency on the lower line (the one it's converted to)
            foreach (var code in CvQuickCurrencies().Where(k => _cvRates == null || _cvRates.PerEur.ContainsKey(k)))
            {
                string k = code;
                var chip = CvChip(k, k == pair[1], () => CvPick(1, k), framed: false);
                chip.ToolTip = Fx.NameOf(k) is { Length: > 0 } n ? n : null;
                if (k == pair[1]) picked = chip;
                chips.Children.Add(chip);
            }
        }
        var strip = new ScrollViewer { Content = chips, HorizontalScrollBarVisibility = ScrollBarVisibility.Hidden, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, Margin = new Thickness(10, 0, 0, 0), ClipToBounds = true };
        // the row fades at its right edge: more wait there (the wheel brings them)
        var fade = new LinearGradientBrush { StartPoint = new Point(0, 0.5), EndPoint = new Point(1, 0.5) };
        fade.GradientStops.Add(new GradientStop(Colors.Black, 0.86));
        fade.GradientStops.Add(new GradientStop(Colors.Transparent, 1));
        strip.OpacityMask = fade;
        strip.Loaded += (_, _) => picked?.BringIntoView(); // (the one you're on stays in view, even at the far end)
        strip.ScrollChanged += (_, _) => fade.GradientStops[0].Offset = strip.HorizontalOffset >= strip.ScrollableWidth - 1 ? 0.999 : 0.86;
        strip.PreviewMouseWheel += (_, e) => { e.Handled = true; strip.ScrollToHorizontalOffset(strip.HorizontalOffset - e.Delta / 3.0); };
        Grid.SetColumn(strip, 1);
        head.Children.Add(strip);
        var seg = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var (mode, label) in new[] { ("units", "Units"), ("currency", "Currency") })
            seg.Children.Add(CvChip(Cap(Loc.T(label)), _cv.Mode == mode, () =>
            {
                if (_cv.Mode == mode) return;
                _cv.Mode = mode;
                CvSaveSoon();
                RebuildConverterPage();
                if (CvMoney) CvAskRates();
            }, framed: false));
        head.Children.Add(new Border
        {
            Child = seg, Padding = new Thickness(2), CornerRadius = new CornerRadius(_cyber ? 0 : 9), VerticalAlignment = VerticalAlignment.Center,
            Background = Frozen(A(CvInk, 0x0A)), BorderBrush = Frozen(CvLine), BorderThickness = new Thickness(1),
        });
        root.Children.Add(head);

        // the card: the amount you have, a hairline with the swap on it, what it makes
        _cvBody = new Grid();
        _cvBody.RowDefinitions.Add(new RowDefinition());
        _cvBody.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1) });
        _cvBody.RowDefinitions.Add(new RowDefinition());
        _cvLeft = null;
        _cvRight = null;
        var top = CvRow(0, pair[0], out _cvLeft);
        var bottom = CvRow(1, pair[1], out _cvRight);
        Grid.SetRow(bottom, 2);
        _cvBody.Children.Add(top);
        _cvBody.Children.Add(bottom);

        var rule = new Grid { Margin = new Thickness(16, 0, 16, 0) };
        rule.ColumnDefinitions.Add(new ColumnDefinition());
        rule.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
        rule.ColumnDefinitions.Add(new ColumnDefinition());
        var lineBrush = Frozen(CvLine);
        rule.Children.Add(new Border { Background = lineBrush });
        rule.Children.Add(new Border { Background = lineBrush }.Also(b => Grid.SetColumn(b, 2)));
        Grid.SetRow(rule, 1);
        _cvBody.Children.Add(rule);

        var spin = new RotateTransform();
        var swapGlyph = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 12, Foreground = Frozen(CvSoft), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = spin };
        var swap = new Border
        {
            Width = 30, Height = 30, CornerRadius = new CornerRadius(_cyber ? 0 : 15), Child = swapGlyph, Cursor = Cursors.Hand, ToolTip = Loc.T("Swap"),
            Background = Frozen(A(CvInk, 0x0A)), BorderBrush = Frozen(CvLine), BorderThickness = new Thickness(1), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
        };
        swap.MouseEnter += (_, _) => { swapGlyph.Foreground = Frozen(CvInk); swap.Background = Frozen(A(CvInk, 0x16)); };
        swap.MouseLeave += (_, _) => { swapGlyph.Foreground = Frozen(CvSoft); swap.Background = Frozen(A(CvInk, 0x0A)); };
        swap.MouseLeftButtonDown += (_, e) => e.Handled = true;
        swap.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            FeelSound(Services.Sfx.Cue.Tap);
            var p = CvPair();
            (p[0], p[1]) = (p[1], p[0]);
            _cv.Value = _cvRight?.Text ?? _cv.Value; // (the number you saw below is now on top)
            _cvSpin = true;
            CvSaveSoon();
            RebuildConverterPage();
        };
        Grid.SetRowSpan(swap, 3);
        _cvBody.Children.Add(swap);
        if (_cvSpin)
        {
            _cvSpin = false;
            if (!Eco) spin.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(-180, 0, TimeSpan.FromMilliseconds(320)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }

        var card = new Border
        {
            Child = _cvBody, Margin = new Thickness(0, 8, 0, 6), CornerRadius = new CornerRadius(_cyber ? 0 : 14),
            Background = Frozen(_cyber ? Color.FromArgb(0x90, 0x00, 0x00, 0x00) : A(CvInk, 0x07)), BorderBrush = Frozen(_cyber ? A(CyCyan, 0x50) : CvLine), BorderThickness = new Thickness(1),
        };
        if (_cyber) NeonCorner(card, 7, 0);
        Grid.SetRow(card, 1);
        root.Children.Add(card);

        // under the card: one unit in the other, and (currencies) how fresh the rates are, and whose
        var foot = new Grid { Margin = new Thickness(4, 0, 2, 0) };
        foot.ColumnDefinitions.Add(new ColumnDefinition());
        foot.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        _cvNote = new TextBlock { FontFamily = ThemeText, FontSize = 10.5, Foreground = Frozen(CvSoft), VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
        Typography.SetNumeralAlignment(_cvNote, FontNumeralAlignment.Tabular);
        foot.Children.Add(_cvNote);
        _cvFresh = null;
        _cvFreshDot = null;
        if (CvMoney)
        {
            _cvFreshDot = new System.Windows.Shapes.Ellipse { Width = 5, Height = 5, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 6, 0) };
            _cvFresh = new TextBlock { FontFamily = ThemeText, FontSize = 10.5, Foreground = Frozen(CvSoft), VerticalAlignment = VerticalAlignment.Center };
            var fresh = new StackPanel { Orientation = Orientation.Horizontal, Background = Brushes.Transparent, Cursor = Cursors.Hand, Margin = new Thickness(10, 0, 0, 0), ToolTip = Loc.T("Rates refresh every day · a click opens their source"), Children = { _cvFreshDot, _cvFresh } };
            fresh.MouseEnter += (_, _) => _cvFresh.Foreground = Frozen(CvInk);
            fresh.MouseLeave += (_, _) => _cvFresh.Foreground = Frozen(CvSoft);
            fresh.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                string url = _cvRates?.Source == "ecb" ? "https://www.frankfurter.app" : Fx.SourcePage;
                try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(url) { UseShellExecute = true }); } catch { }
            };
            Grid.SetColumn(fresh, 1);
            foot.Children.Add(fresh);
        }
        Grid.SetRow(foot, 2);
        root.Children.Add(foot);
        _cvPage.Children.Add(root);

        _cvLeft.Text = _cv.Value;
        CvConvert(fromLeft: true);
    }

    /// <summary>A small choice: a category, a currency, or one side of Units · Currency.</summary>
    Border CvChip(string text, bool on, Action pick, bool framed = true)
    {
        var t = new TextBlock { Text = text, FontFamily = ThemeText, FontSize = _cyber ? 9 : 11, FontWeight = on ? FontWeights.Medium : FontWeights.Normal, Foreground = Frozen(on ? CvInk : CvSoft) };
        var b = new Border
        {
            Child = t, Padding = new Thickness(10, 3, 10, 4), Margin = new Thickness(0, 0, framed ? 4 : 2, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 7), Cursor = Cursors.Hand,
            Background = on ? Frozen(A(CvInk, 0x16)) : Brushes.Transparent,
            BorderBrush = on && framed ? Frozen(CvLine) : Brushes.Transparent, BorderThickness = new Thickness(framed ? 1 : 0),
        };
        if (!on)
        {
            b.MouseEnter += (_, _) => t.Foreground = Frozen(CvInk);
            b.MouseLeave += (_, _) => t.Foreground = Frozen(CvSoft);
        }
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (on) return; FeelSound(Services.Sfx.Cue.Tap); pick(); };
        return b;
    }

    /// <summary>One line of the card: the number (type in it, or roll the wheel over it) and its unit (a click opens
    /// the list). The lower line also has a copy button.</summary>
    Grid CvRow(int side, string unit, out TextBox box)
    {
        var line = new Grid { Margin = new Thickness(16, 0, 10, 0), Background = Brushes.Transparent, Cursor = Cursors.IBeam };
        line.ColumnDefinitions.Add(new ColumnDefinition());
        line.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        line.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var value = new TextBox
        {
            FontFamily = ThemeText, FontSize = 26, FontWeight = side == 1 ? FontWeights.Medium : FontWeights.Normal, Foreground = Frozen(side == 1 ? CvInk : A(CvInk, 0xD8)),
            CaretBrush = Frozen(CvAcc), SelectionBrush = Frozen(CvAcc),
            Background = Brushes.Transparent, BorderThickness = new Thickness(0), Padding = new Thickness(0), FocusVisualStyle = null, VerticalAlignment = VerticalAlignment.Center,
            MaxLength = 24,
        };
        Typography.SetNumeralAlignment(value, FontNumeralAlignment.Tabular);
        value.PreviewMouseLeftButtonDown += (_, _) => { _maybeSwipe = false; BeginWorkTyping(value); };
        value.TextChanged += (_, _) => { if (!_cvWriting) CvConvert(fromLeft: side == 0); };
        value.PreviewKeyDown += (_, e) =>
        {
            if (e.Key is Key.Escape or Key.Enter) { e.Handled = true; EndWorkTyping(giveBack: true); }
        };
        // the wheel steps the number: by one, by ten with Shift
        value.PreviewMouseWheel += (_, e) =>
        {
            e.Handled = true;
            if (!Converter.TryParse(value.Text, out var v)) v = 0;
            double step = (Keyboard.Modifiers & ModifierKeys.Shift) != 0 ? 10 : 1;
            v = Math.Round(v + (e.Delta > 0 ? step : -step), 6);
            if (v < 0 && (CvMoney || _cv?.Cat != "Temperature")) v = 0; // (only temperatures go below zero)
            value.Text = CvMoney ? CvMoneyText(v) : Converter.Format(v);
            value.CaretIndex = value.Text.Length;
        };
        line.Children.Add(value);
        box = value;
        line.MouseLeftButtonDown += (_, e) => { _maybeSwipe = false; BeginWorkTyping(value); value.CaretIndex = value.Text.Length; e.Handled = true; };

        if (side == 1)
        {
            var copyGlyph = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 12, Foreground = Frozen(CvSoft), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var copy = new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(_cyber ? 0 : 14), Child = copyGlyph, Cursor = Cursors.Hand, Background = Brushes.Transparent, ToolTip = Loc.T("Copy the result"), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 0, 4, 0) };
            copy.MouseEnter += (_, _) => copy.Background = Frozen(A(CvInk, 0x12));
            copy.MouseLeave += (_, _) => copy.Background = Brushes.Transparent;
            copy.MouseLeftButtonDown += (_, e) => e.Handled = true;
            copy.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                if (string.IsNullOrEmpty(value.Text)) return;
                try { Clipboard.SetText(value.Text); } catch { return; }
                FeelSound(Services.Sfx.Cue.Tap);
                copyGlyph.Text = "";
                copyGlyph.Foreground = Frozen(CvAcc);
                copy.ToolTip = Loc.T("Copied");
                After(1200, () => { copyGlyph.Text = ""; copyGlyph.Foreground = Frozen(CvSoft); copy.ToolTip = Loc.T("Copy the result"); });
            };
            Grid.SetColumn(copy, 1);
            line.Children.Add(copy);
        }

        // the unit: for a currency its code and its name, for a unit its name
        var label = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        if (CvMoney)
        {
            label.Children.Add(new TextBlock { Text = unit, FontFamily = ThemeText, FontSize = 12, FontWeight = FontWeights.Medium, Foreground = Frozen(CvInk), VerticalAlignment = VerticalAlignment.Center });
            if (Fx.NameOf(unit) is { Length: > 0 } nm)
                label.Children.Add(new TextBlock { Text = nm, FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(CvSoft), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(7, 0, 0, 0), MaxWidth = 112, TextTrimming = TextTrimming.CharacterEllipsis });
        }
        else label.Children.Add(new TextBlock { Text = CvName(unit), FontFamily = ThemeText, FontSize = 12, Foreground = Frozen(CvInk), VerticalAlignment = VerticalAlignment.Center, MaxWidth = 150, TextTrimming = TextTrimming.CharacterEllipsis });
        label.Children.Add(new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 8, Foreground = Frozen(CvSoft), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 1, 0, 0) });
        var picker = new Border
        {
            Child = label, Height = 30, Padding = new Thickness(11, 0, 10, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 9), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center,
            Background = Frozen(A(CvInk, 0x0C)), BorderBrush = Frozen(CvLine), BorderThickness = new Thickness(1), ToolTip = CvMoney ? null : Deg(unit),
        };
        picker.MouseEnter += (_, _) => picker.Background = Frozen(A(CvInk, 0x16));
        picker.MouseLeave += (_, _) => picker.Background = Frozen(A(CvInk, 0x0C));
        picker.MouseLeftButtonDown += (_, e) => e.Handled = true;
        picker.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); CvOpenSheet(side); };
        Grid.SetColumn(picker, 2);
        line.Children.Add(picker);
        return line;
    }

    /// <summary>Converts from the line you typed in to the other one, and says what one unit is worth.</summary>
    void CvConvert(bool fromLeft)
    {
        if (_cvLeft == null || _cvRight == null || _cv == null) return;
        var src = fromLeft ? _cvLeft : _cvRight;
        var dst = fromLeft ? _cvRight : _cvLeft;
        var p = CvPair();
        string a = fromLeft ? p[0] : p[1], b = fromLeft ? p[1] : p[0];
        string result = "";
        if (Converter.TryParse(src.Text, out var v))
        {
            double? r = CvMoney ? (_cvRates is { } rates ? Fx.Convert(rates, a, b, v) : null) : Converter.Convert(_cv.Cat, a, b, v);
            if (r is double d && double.IsFinite(d)) result = CvMoney ? CvMoneyText(d) : Converter.Format(d);
            _cv.Value = fromLeft ? src.Text : result;
            CvSaveSoon();
        }
        _cvWriting = true;
        dst.Text = result;
        _cvWriting = false;
        CvShowNote();
    }

    /// <summary>Money as people write it: two decimals at most, thousands apart ("12,480.5"); tiny amounts keep their digits.</summary>
    static string CvMoneyText(double d) => Math.Abs(d) >= 1 ? Math.Round(d, 2).ToString("#,0.##", System.Globalization.CultureInfo.InvariantCulture) : Converter.Format(d);

    void CvShowNote()
    {
        if (_cvNote == null || _cv == null) return;
        var p = CvPair();
        if (CvMoney)
        {
            if (_cvRates is not { } r)
            {
                _cvNote.Text = Loc.T(_cvAsking ? "Getting today's rates…" : "No rates yet: they need the internet once");
                if (_cvFresh != null) _cvFresh.Text = "";
                if (_cvFreshDot != null) _cvFreshDot.Fill = null;
                return;
            }
            var one = Fx.Convert(r, p[0], p[1], 1);
            _cvNote.Text = one is double o ? $"1 {p[0]} = {Converter.Format(o)} {p[1]}" : "";
            if (_cvFresh != null && _cvFreshDot != null)
            {
                // (the ECB publishes on working days only: its Friday rates are still the latest on a Monday morning)
                bool dated = DateTime.TryParseExact(r.Date, "yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture, System.Globalization.DateTimeStyles.None, out var day);
                bool today = dated && day >= DateTime.UtcNow.Date.AddDays(r.Source == "ecb" ? -4 : -1);
                string when = dated && day == DateTime.UtcNow.Date ? Loc.T("Today") : CvDate(r.Date);
                _cvFresh.Text = when + " · " + (r.Source == "ecb" ? "ECB" : "ExchangeRate-API");
                // green: today's (or yesterday's, before today's is out); amber: older, the internet hasn't been reached since
                _cvFreshDot.Fill = Frozen(today ? Color.FromRgb(0x4C, 0xC3, 0x8A) : Color.FromRgb(0xF0, 0xB2, 0x4A));
            }
            return;
        }
        var unit = Converter.Convert(_cv.Cat, p[0], p[1], 1);
        _cvNote.Text = $"1 {Deg(p[0])} = {Converter.Format(unit)} {Deg(p[1])}";
    }

    static string CvDate(string iso) => DateTime.TryParse(iso, System.Globalization.CultureInfo.InvariantCulture, System.Globalization.DateTimeStyles.None, out var d) ? d.ToString("d MMM", CvCulture()) : iso;

    static System.Globalization.CultureInfo CvCulture()
    {
        try { return System.Globalization.CultureInfo.GetCultureInfo(Loc.Lang == "en" ? "en-GB" : Loc.Lang); }
        catch { return System.Globalization.CultureInfo.InvariantCulture; }
    }

    /// <summary>The rates, asked off the screen's thread; the saved ones show at once meanwhile.</summary>
    async void CvAskRates()
    {
        _cvRates ??= Fx.Known;
        if (_cvAsking) return;
        _cvAsking = _cvRates == null;
        CvShowNote();
        var r = await Fx.GetAsync();
        _cvAsking = false;
        if (r != null && !ReferenceEquals(r, _cvRates))
        {
            bool had = _cvRates != null;
            _cvRates = r;
            if (CvMoney && !had) { RebuildConverterPage(); return; } // (the usual currencies' row now knows which have rates)
        }
        if (CvMoney) CvConvert(fromLeft: true); else CvShowNote();
    }

    /// <summary>Puts a unit (or currency) on one line; the other line, if it had it, takes this line's old one.</summary>
    void CvPick(int side, string key)
    {
        var p = CvPair();
        if (key == p[1 - side]) p[1 - side] = p[side];
        p[side] = key;
        CvSaveSoon();
        EndWorkTyping(giveBack: false);
        RebuildConverterPage();
    }

    // ───────────── the list of units (or currencies), on the page ─────────────

    void CvOpenSheet(int side)
    {
        if (_cvBody?.Parent is not Border { Parent: Grid root } || _cv == null) return;
        if (_cvSheet != null) { root.Children.Remove(_cvSheet); _cvSheet = null; }
        var p = CvPair();
        var wrap = new WrapPanel();
        void Fill(string find)
        {
            wrap.Children.Clear();
            if (CvMoney)
            {
                var codes = CvQuickCurrencies().Concat((_cvRates?.PerEur.Keys ?? Enumerable.Empty<string>()).OrderBy(k => k, StringComparer.Ordinal)).Distinct()
                    .Where(k => _cvRates?.PerEur.ContainsKey(k) ?? CvFirstCurrencies.Contains(k));
                if (find.Length > 0) codes = codes.Where(k => k.Contains(find, StringComparison.OrdinalIgnoreCase) || Fx.NameOf(k).Contains(find, StringComparison.OrdinalIgnoreCase));
                foreach (var code in codes) wrap.Children.Add(CvCurrencyItem(code, code == p[side], () => CvPick(side, code)));
                if (wrap.Children.Count == 0) wrap.Children.Add(new TextBlock { Text = "—", FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(CvSoft), Margin = new Thickness(4, 6, 0, 0) });
            }
            else
                foreach (var u in Converter.Find(_cv!.Cat)?.Units ?? Array.Empty<Converter.Unit>())
                {
                    string k = u.Key;
                    wrap.Children.Add(CvChip(Loc.T(u.Name), k == p[side], () => CvPick(side, k)).Also(c => c.Margin = new Thickness(0, 0, 4, 4)));
                }
        }
        Fill("");

        var sheet = new Grid();
        void Close() { root.Children.Remove(sheet); if (ReferenceEquals(_cvSheet, sheet)) _cvSheet = null; EndWorkTyping(giveBack: true); }
        var close = new Border { Width = 24, Height = 24, CornerRadius = new CornerRadius(_cyber ? 0 : 12), Cursor = Cursors.Hand, Background = Brushes.Transparent, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, ToolTip = Loc.T("Close"),
            Child = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 9, Foreground = Frozen(CvSoft), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center } };
        close.MouseEnter += (_, _) => close.Background = Frozen(A(CvInk, 0x12));
        close.MouseLeave += (_, _) => close.Background = Brushes.Transparent;
        close.MouseLeftButtonDown += (_, e) => e.Handled = true;
        close.MouseLeftButtonUp += (_, e) => { e.Handled = true; Close(); };
        var head = new Grid { Margin = new Thickness(0, 0, 0, 8) };
        head.ColumnDefinitions.Add(new ColumnDefinition());
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.Children.Add(new TextBlock { Text = Cap(Loc.T(CvMoney ? "Pick a currency" : "Pick a unit")), FontFamily = ThemeText, FontSize = _cyber ? 9 : 11.5, FontWeight = FontWeights.Medium, Foreground = Frozen(CvInk), VerticalAlignment = VerticalAlignment.Center });
        if (CvMoney)
        {
            // currencies: about 160, so a search (by code or name)
            var find = new TextBox
            {
                Width = 150, Height = 24, FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(CvInk), CaretBrush = Frozen(CvAcc), SelectionBrush = Frozen(CvAcc), FocusVisualStyle = null,
                Background = Brushes.Transparent, BorderThickness = new Thickness(0), Padding = new Thickness(22, 0, 6, 0), VerticalContentAlignment = VerticalAlignment.Center, MaxLength = 24,
            };
            var ghost = new TextBlock { Text = Loc.T("Search"), FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(A(CvSoft, 0xB0)), IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(23, 0, 0, 1) };
            var lens = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 10, Foreground = Frozen(CvSoft), IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 1, 0, 0) };
            var findBox = new Border
            {
                CornerRadius = new CornerRadius(_cyber ? 0 : 8), Background = Frozen(A(CvInk, 0x0C)), BorderBrush = Frozen(CvLine), BorderThickness = new Thickness(1), Margin = new Thickness(8, 0, 6, 0),
                Child = new Grid { Children = { find, ghost, lens } },
            };
            find.TextChanged += (_, _) => { ghost.Visibility = find.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed; Fill(find.Text.Trim()); };
            find.PreviewMouseLeftButtonDown += (_, _) => { _maybeSwipe = false; BeginWorkTyping(find); };
            find.PreviewKeyDown += (_, e) =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Close(); }
                else if (e.Key == Key.Enter && wrap.Children.Count > 0 && wrap.Children[0] is FrameworkElement { Tag: string first }) { e.Handled = true; CvPick(side, first); }
            };
            Grid.SetColumn(findBox, 1);
            head.Children.Add(findBox);
            Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { if (find.IsLoaded) BeginWorkTyping(find); });
        }
        Grid.SetColumn(close, 2);
        head.Children.Add(close);
        var list = new ScrollViewer { Content = wrap, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, PanningMode = PanningMode.VerticalOnly };
        list.Loaded += (_, _) => wrap.Children.OfType<FrameworkElement>().FirstOrDefault(c => c.Tag is string t && t == p[side])?.BringIntoView();
        var body = new DockPanel();
        DockPanel.SetDock(head, Dock.Top);
        body.Children.Add(head);
        body.Children.Add(list);
        sheet.Children.Add(new Border
        {
            Child = body, Padding = new Thickness(12, 8, 8, 8), CornerRadius = new CornerRadius(_cyber ? 0 : 14),
            Background = Skin.Panel, BorderBrush = Frozen(CvLine), BorderThickness = new Thickness(1),
        });
        Grid.SetRow(sheet, 1);
        Grid.SetRowSpan(sheet, 2);
        Panel.SetZIndex(sheet, 10);
        root.Children.Add(sheet);
        _cvSheet = sheet;
        if (!Eco)
        {
            sheet.Opacity = 0;
            sheet.RenderTransform = new TranslateTransform(0, 6);
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            sheet.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(160)) { EasingFunction = ease });
            sheet.RenderTransform.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(200)) { EasingFunction = ease });
        }
    }

    /// <summary>A currency in the list: its code, its name beside it.</summary>
    Border CvCurrencyItem(string code, bool on, Action pick)
    {
        var name = Fx.NameOf(code);
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        row.Children.Add(new TextBlock { Text = code, FontFamily = ThemeText, FontSize = 11, FontWeight = FontWeights.Medium, Foreground = Frozen(CvInk), Width = 30 });
        if (name.Length > 0) row.Children.Add(new TextBlock { Text = name, FontFamily = ThemeText, FontSize = 10.5, Foreground = Frozen(CvSoft), MaxWidth = 84, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(4, 0, 0, 0) });
        var b = new Border
        {
            Child = row, Width = 126, Height = 26, Padding = new Thickness(8, 0, 6, 0), Margin = new Thickness(0, 0, 4, 4), CornerRadius = new CornerRadius(_cyber ? 0 : 7), Cursor = Cursors.Hand, Tag = code,
            Background = on ? Frozen(A(CvInk, 0x16)) : Brushes.Transparent, BorderBrush = on ? Frozen(CvLine) : Brushes.Transparent, BorderThickness = new Thickness(1),
            ToolTip = name.Length > 0 ? name : null,
        };
        if (!on)
        {
            b.MouseEnter += (_, _) => b.Background = Frozen(A(CvInk, 0x0E));
            b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
        }
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); pick(); };
        return b;
    }

    /// <summary>"C" → "°C", "F" → "°F" (kelvins have no degree).</summary>
    static string Deg(string unit) => unit is "C" or "F" ? "°" + unit : unit;
}
