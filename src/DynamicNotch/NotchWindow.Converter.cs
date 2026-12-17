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
/// Services/Fx). From and To share the same unit picker. Other results follow the input as you type. The wheel over the number
/// steps it (Shift: by ten). A click on the wanted unit's name opens the full list on the page (currencies can be
/// searched). Under it: what one unit is worth in the other, and for currencies how fresh the rates are. The last
/// choices are kept in converter.json.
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
    TextBox? _cvLeft;
    TextBlock? _cvHero;
    StackPanel? _cvList;
    string _cvOut = "";
    TextBlock? _cvNote, _cvFresh;
    System.Windows.Shapes.Ellipse? _cvFreshDot;
    string? _cvBuiltFor;
    bool _cvWriting, _cvSpin;
    Action? _cvRefreshSheet;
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
        Fx.Updated += r => Dispatcher.BeginInvoke(() => { _cvRates = r; if (CvMoney) { CvConvert(); _cvRefreshSheet?.Invoke(); } });
        Fx.KeepFresh();
        _ = Task.Run(() => Fx.NameOf("EUR")); // (the currencies' names, read once off the screen's thread)
        return _cvPage;
    }

    void OnConverterShown()
    {
        if (_cvBuiltFor != Skin.Key + "|" + _accent + "|" + Loc.Lang) RebuildConverterPage();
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
        if (!s.Pairs.TryGetValue(cat.Key, out var p) || p is not { Length: 2 } || Converter.Find(cat.Key, p[0]) == null || Converter.Find(cat.Key, p[1]) == null)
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
        _cvBuiltFor = Skin.Key + "|" + _accent + "|" + Loc.Lang;
        _cvPage.Children.Clear();
        _cvSheet = null;
        _cvRefreshSheet = null;
        var root = new Grid { Margin = _cyber ? new Thickness(20, 2, 20, 6) : PageInset(4, 6) };
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(28) });
        root.RowDefinitions.Add(new RowDefinition());
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(18) });
        var pair = CvPair();

        // the head: Units · Currency, then (units) the categories, sliding sideways under the wheel
        var head = new Grid();
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new ColumnDefinition());
        if (!_cyber && !CvMoney)
        {
            var category = CvMenu(Loc.T("Category") + "  ·  " + Loc.T(_cv.Cat), () => CvOpenSheet(-1));
            category.Width = 171;
            category.HorizontalAlignment = HorizontalAlignment.Right;
            Grid.SetColumn(category, 1);
            head.Children.Add(category);
        }
        else if (!CvMoney)
        {
            var chips = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            FrameworkElement? picked = null;
            foreach (var c in Converter.Categories)
            {
                var key = c.Key;
                var chip = CvChip(Cap(Loc.T(key)), key == _cv.Cat, () => { _cv.Cat = key; CvSaveSoon(); RebuildConverterPage(); }, framed: false);
                if (key == _cv.Cat) picked = chip;
                chips.Children.Add(chip);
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
        }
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
        if (!_cyber)
        {
            foreach (Border tab in seg.Children)
            {
                tab.MinWidth = 78;
                ((TextBlock)tab.Child).HorizontalAlignment = HorizontalAlignment.Center;
            }
        }
        root.Children.Add(head);

        // the body: on the left one big number and the unit it is in (chips); on the right what it makes,
        // the unit you want first and big, every other one under it, all following as you type
        _cvBody = new Grid { Margin = new Thickness(0, 8, 0, 6) };
        _cvBody.ColumnDefinitions.Add(new ColumnDefinition { Width = _cyber ? new GridLength(180) : new GridLength(1, GridUnitType.Star) });
        _cvBody.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(_cyber ? 12 : 40) });
        _cvBody.ColumnDefinitions.Add(new ColumnDefinition());

        var input = new TextBox
        {
            FontFamily = ThemeText, FontSize = 26, Foreground = Frozen(CvInk), CaretBrush = Frozen(CvAcc), SelectionBrush = Frozen(CvAcc),
            Background = Brushes.Transparent, BorderThickness = new Thickness(0), Padding = new Thickness(0), FocusVisualStyle = null,
            MaxLength = 24, Margin = new Thickness(10, 8, 10, 7),
        };
        Typography.SetNumeralAlignment(input, FontNumeralAlignment.Tabular);
        input.PreviewMouseLeftButtonDown += (_, e) =>
        {
            bool first = !input.IsKeyboardFocusWithin;
            _maybeSwipe = false;
            BeginWorkTyping(input);
            if (!_cyber && first) { input.SelectAll(); e.Handled = true; }
        };
        input.TextChanged += (_, _) => { if (!_cvWriting) CvConvert(); };
        input.PreviewKeyDown += (_, e) => { if (e.Key is Key.Escape or Key.Enter) { e.Handled = true; EndWorkTyping(giveBack: true); } };
        // the wheel steps the number: by one, by ten with Shift
        input.PreviewMouseWheel += (_, e) =>
        {
            e.Handled = true;
            if (!Converter.TryParse(input.Text, out var v)) v = 0;
            double step = (Keyboard.Modifiers & ModifierKeys.Shift) != 0 ? 10 : 1;
            v = Math.Round(v + (e.Delta > 0 ? step : -step), 6);
            if (v < 0 && (CvMoney || _cv?.Cat != "Temperature")) v = 0; // (only temperatures go below zero)
            input.Text = CvMoney ? Converter.Money(v, group: false) : Converter.Format(v);
            input.CaretIndex = input.Text.Length;
        };
        _cvLeft = input;

        _cvHero = new TextBlock { Height = 36, FontFamily = ThemeText, FontSize = 25, FontWeight = FontWeights.SemiBold, Foreground = Frozen(CvInk), TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        Typography.SetNumeralAlignment(_cvHero, FontNumeralAlignment.Tabular);

        var copyGlyph = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 12, Foreground = Frozen(CvSoft), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        var copy = CvRound(copyGlyph, Loc.T("Copy the result"));
        copy.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            if (string.IsNullOrEmpty(_cvOut)) return;
            try { Clipboard.SetText(_cvOut); } catch { return; }
            FeelSound(Services.Sfx.Cue.Tap);
            copyGlyph.Text = "";
            copyGlyph.Foreground = Frozen(CvAcc);
            copy.ToolTip = Loc.T("Copied");
            After(1200, () => { copyGlyph.Text = ""; copyGlyph.Foreground = Frozen(CvSoft); copy.ToolTip = Loc.T("Copy the result"); });
        };

        var spin = new RotateTransform();
        var swapGlyph = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 12, Foreground = Frozen(CvSoft), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = spin };
        var swap = CvRound(swapGlyph, Loc.T("Swap"));
        swap.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            FeelSound(Services.Sfx.Cue.Tap);
            var p = CvPair();
            (p[0], p[1]) = (p[1], p[0]);
            if (!string.IsNullOrEmpty(_cvOut)) _cv.Value = _cvOut.Replace(",", ""); // (the number you saw on the right is now the one you have)
            if (!_cyber && _workTyping) EndWorkTyping(giveBack: true);
            _cvSpin = true;
            CvSaveSoon();
            RebuildConverterPage();
        };
        if (_cvSpin)
        {
            _cvSpin = false;
            if (!ReduceMotion) spin.BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(-180, 0, TimeSpan.FromMilliseconds(320)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }
        // every other unit: a click makes it the one you want
        _cvList = new StackPanel();
        IEnumerable<string> others = CvMoney
            ? CvQuickCurrencies().Where(k => _cvRates == null ? CvFirstCurrencies.Contains(k) : _cvRates.PerEur.ContainsKey(k))
            : (Converter.Find(_cv.Cat)?.Units ?? Array.Empty<Converter.Unit>()).Select(u => u.Key);
        foreach (var key in others.Where(k => k != pair[0] && k != pair[1]))
            _cvList.Children.Add(CvResultRow(key));
        if (_cyber) CvClassicFields(input, pair, copy, swap);
        else CvFields(input, pair, copy, swap);

        // (the body sits in a plain frame: the unit list opens over it)
        var frame = new Border { Child = _cvBody };
        Grid.SetRow(frame, 1);
        root.Children.Add(frame);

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

        _cvWriting = true;
        input.Text = _cv.Value;
        _cvWriting = false;
        CvConvert();
    }

    Border CvMenu(string title, Action open)
    {
        var row = new DockPanel();
        var arrow = Glyph("\uE70D", 9, Frozen(SectionTint));
        DockPanel.SetDock(arrow, Dock.Right);
        row.Children.Add(arrow);
        row.Children.Add(new Viewbox
        {
            StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left,
            Child = new TextBlock { Text = title, FontFamily = ThemeText, FontSize = 11.5, FontWeight = FontWeights.SemiBold,
                Foreground = Frozen(CvInk), Margin = new Thickness(0, 0, 5, 0) },
        });
        var menu = new Border { Height = 28, Padding = new Thickness(10, 0, 10, 0), Background = Frozen(A(TextTone, 0x11)),
            CornerRadius = SurfaceRadius(9), Cursor = Cursors.Hand, Child = row, ToolTip = title };
        menu.MouseEnter += (_, _) => menu.Background = Frozen(A(SectionTint, 0x36));
        menu.MouseLeave += (_, _) => menu.Background = Frozen(A(TextTone, 0x11));
        menu.PreviewMouseLeftButtonDown += (_, e) => { e.Handled = true; _maybeSwipe = false; };
        menu.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); open(); };
        return menu;
    }

    void CvFields(TextBox input, string[] pair, Border copy, Border swap)
    {
        if (_cvBody == null || _cvHero == null) return;
        var body = _cvBody;
        body.RowDefinitions.Add(new RowDefinition());
        body.RowDefinitions.Add(new RowDefinition { Height = new GridLength(34) });
        Border Field(int side, UIElement number)
        {
            bool from = side == 0;
            var key = pair[side];
            string symbol = CvMoney ? key : CvSym(key);
            string full = CvMoney ? Fx.NameOf(key) : CvName(key);
            var unit = CvMenu(full.Length > 0 && full != symbol ? $"{symbol}  ·  {full}" : symbol, () => CvOpenSheet(side));
            var panel = new Grid();
            panel.RowDefinitions.Add(new RowDefinition { Height = new GridLength(25) });
            panel.RowDefinitions.Add(new RowDefinition());
            panel.RowDefinitions.Add(new RowDefinition { Height = new GridLength(30) });
            var label = new TextBlock { Text = Loc.T(from ? "From" : "To"), VerticalAlignment = VerticalAlignment.Center,
                FontFamily = ThemeText, FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = Frozen(from ? CvSoft : SectionTint), Margin = new Thickness(5, 0, 26, 0) };
            panel.Children.Add(label);
            var tool = from ? CvRound(Glyph("\uE70F", 11, Frozen(CvSoft)).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center), Loc.T("From")) : copy;
            tool.HorizontalAlignment = HorizontalAlignment.Right;
            tool.Height = 24;
            if (from) tool.MouseLeftButtonUp += (_, e) => { e.Handled = true; BeginWorkTyping(input); input.SelectAll(); };
            panel.Children.Add(tool);
            Grid.SetRow(number, 1);
            panel.Children.Add(number);
            Grid.SetRow(unit, 2);
            panel.Children.Add(unit);
            var field = new Border { Child = panel, Padding = new Thickness(8, 4, 8, 7), CornerRadius = SurfaceRadius(14),
                Background = SurfaceFill(from ? (byte)0x19 : (byte)0x34), BorderBrush = Frozen(A(SectionTint, from ? (byte)0x30 : (byte)0x60)), BorderThickness = new Thickness(1) };
            Grid.SetColumn(field, side * 2);
            body.Children.Add(field);
            return field;
        }
        input.Margin = new Thickness(2, 0, 1, 0);
        input.VerticalContentAlignment = VerticalAlignment.Center;
        input.FontWeight = FontWeights.SemiBold;
        input.ToolTip = Loc.T("Enter an amount");
        System.Windows.Automation.AutomationProperties.SetName(input, Loc.T("From") + " " + CvName(pair[0]));
        var left = Field(0, input);
        var edge = left.BorderBrush;
        input.GotKeyboardFocus += (_, _) => left.BorderBrush = Frozen(SectionTint);
        input.LostKeyboardFocus += (_, _) => left.BorderBrush = edge;
        _cvHero.Height = double.NaN;
        _cvHero.Margin = new Thickness(5, 0, 0, 0);
        _cvHero.Foreground = Frozen(SectionTint);
        Field(1, new Viewbox { Child = _cvHero, StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left });
        ((TextBlock)swap.Child).Text = "\uE8AB";
        swap.Margin = new Thickness(0);
        swap.Background = Frozen(A(SectionTint, 0x20));
        swap.MouseLeave += (_, _) => swap.Background = Frozen(A(SectionTint, 0x20));
        Grid.SetColumn(swap, 1);
        body.Children.Add(swap);
        var more = CvMenu(Loc.T("Other results"), () => CvOpenSheet(2));
        more.VerticalAlignment = VerticalAlignment.Bottom;
        Grid.SetRow(more, 1);
        Grid.SetColumnSpan(more, 3);
        body.Children.Add(more);
    }

    // Neon has its own chip strip, result table and cut-corner controls.
    void CvClassicFields(TextBox input, string[] pair, Border copy, Border swap)
    {
        if (_cvBody == null || _cv == null || _cvHero == null) return;
        // the units it can be in, as chips (currencies: the usual ones, and More for the rest)
        var from = new WrapPanel { Margin = new Thickness(10, 0, 6, 0) };
        if (CvMoney)
        {
            var codes = new[] { pair[0] }.Concat(CvQuickCurrencies().Where(k => _cvRates == null || _cvRates.PerEur.ContainsKey(k))).Distinct().Take(10);
            foreach (var code in codes)
            {
                string k = code;
                from.Children.Add(CvUnitChip(k, k == pair[0], Fx.NameOf(k) is { Length: > 0 } n ? n : null, () => CvPick(0, k)));
            }
            from.Children.Add(CvUnitChip(Loc.T("More"), false, null, () => CvOpenSheet(0)));
        }
        else
            foreach (var u in Converter.Find(_cv.Cat)?.Units ?? Array.Empty<Converter.Unit>())
            {
                string k = u.Key;
                from.Children.Add(CvUnitChip(CvSym(k), k == pair[0], Loc.T(u.Name), () => CvPick(0, k)));
            }
        var fromScroll = new ScrollViewer { Content = from, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, PanningMode = PanningMode.VerticalOnly };
        var left = new DockPanel();
        DockPanel.SetDock(input, Dock.Top);
        left.Children.Add(input);
        left.Children.Add(fromScroll);
        var card = new Border
        {
            Child = left, CornerRadius = new CornerRadius(_cyber ? 0 : 14), Cursor = Cursors.IBeam,
            Background = Frozen(_cyber ? Color.FromArgb(0x90, 0x00, 0x00, 0x00) : A(CvInk, 0x0E)), BorderBrush = Frozen(_cyber ? A(CyCyan, 0x50) : CvLine), BorderThickness = new Thickness(1),
        };
        card.MouseLeftButtonDown += (_, e) => { _maybeSwipe = false; BeginWorkTyping(input); input.CaretIndex = input.Text.Length; e.Handled = true; };
        var edge = card.BorderBrush;
        input.GotKeyboardFocus += (_, _) => card.BorderBrush = Frozen(A(CvAcc, 0xAA));
        input.LostKeyboardFocus += (_, _) => card.BorderBrush = edge;
        if (_cyber) NeonCorner(card, 7, 0);
        _cvBody.Children.Add(card);

        // the right side: the unit you want (a click on its name opens the full list), copy and swap beside it
        var right = new DockPanel();
        var hero = new Grid { Margin = new Thickness(4, 1, 0, 4) };
        hero.ColumnDefinitions.Add(new ColumnDefinition());
        hero.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        hero.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        hero.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        hero.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        var unitName = new TextBlock { Text = CvMoney ? pair[1] + (Fx.NameOf(pair[1]) is { Length: > 0 } nm ? " · " + nm : "") : CvName(pair[1]), FontFamily = ThemeText, FontSize = 10.5, Foreground = Frozen(CvSoft), TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        var chevron = new TextBlock { Text = "", FontFamily = CvIcons, FontSize = 7, Foreground = Frozen(CvSoft), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 1, 0, 0) };
        DockPanel.SetDock(chevron, Dock.Right);
        var pick = new DockPanel { Height = 20, Background = Brushes.Transparent, Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Left, ToolTip = Loc.T(CvMoney ? "Pick a currency" : "Pick a unit"), Children = { chevron, unitName } };
        pick.MouseEnter += (_, _) => unitName.Foreground = Frozen(CvInk);
        pick.MouseLeave += (_, _) => unitName.Foreground = Frozen(CvSoft);
        pick.MouseLeftButtonDown += (_, e) => e.Handled = true;
        pick.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); CvOpenSheet(1); };
        Grid.SetColumnSpan(pick, 3);
        hero.Children.Add(pick);
        Grid.SetRow(_cvHero, 1);
        hero.Children.Add(_cvHero);
        Grid.SetRow(copy, 1);
        Grid.SetColumn(copy, 1);
        hero.Children.Add(copy);
        Grid.SetRow(swap, 1);
        Grid.SetColumn(swap, 2);
        hero.Children.Add(swap);
        DockPanel.SetDock(hero, Dock.Top);
        right.Children.Add(hero);
        var rule = new Border { Height = 1, Background = Frozen(CvLine), Margin = new Thickness(2, 0, 0, 2) };
        DockPanel.SetDock(rule, Dock.Top);
        right.Children.Add(rule);

        right.Children.Add(new ScrollViewer { Content = _cvList, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, PanningMode = PanningMode.VerticalOnly });
        Grid.SetColumn(right, 2);
        _cvBody.Children.Add(right);
    }

    /// <summary>A small round button beside the result (copy, swap).</summary>
    Border CvRound(TextBlock glyph, string tip)
    {
        var b = new Border
        {
            Width = 28, Height = 28, CornerRadius = new CornerRadius(_cyber ? 0 : 14), Child = glyph, Cursor = Cursors.Hand, ToolTip = tip,
            Background = Brushes.Transparent, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(2, 0, 0, 0),
        };
        b.MouseEnter += (_, _) => { glyph.Foreground = Frozen(CvInk); b.Background = Frozen(A(CvInk, 0x12)); };
        b.MouseLeave += (_, _) => { if (glyph.Text != "") glyph.Foreground = Frozen(CvSoft); b.Background = Brushes.Transparent; };
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        return b;
    }

    /// <summary>A unit to convert from: its short sign ("km", "°C", "MAD"), the full name on hover.</summary>
    Border CvUnitChip(string text, bool on, string? tip, Action pick)
    {
        var t = new TextBlock { Text = text, FontFamily = ThemeText, FontSize = 11, FontWeight = on ? FontWeights.Medium : FontWeights.Normal, Foreground = Frozen(on ? CvInk : CvSoft) };
        var b = new Border
        {
            Child = t, Padding = new Thickness(8, 1, 8, 2), Margin = new Thickness(0, 0, 4, 4), CornerRadius = new CornerRadius(_cyber ? 0 : 6), Cursor = Cursors.Hand, ToolTip = tip,
            Background = on ? Frozen(A(CvAcc, 0x26)) : Frozen(A(CvInk, 0x06)), BorderBrush = Frozen(on ? A(CvAcc, 0x70) : A(CvInk, 0x10)), BorderThickness = new Thickness(1),
        };
        if (!on)
        {
            b.MouseEnter += (_, _) => { t.Foreground = Frozen(CvInk); b.Background = Frozen(A(CvInk, 0x10)); };
            b.MouseLeave += (_, _) => { t.Foreground = Frozen(CvSoft); b.Background = Frozen(A(CvInk, 0x06)); };
        }
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (on) return; FeelSound(Services.Sfx.Cue.Tap); pick(); };
        return b;
    }

    /// <summary>One more unit on the right: its name, then the amount in it (a click makes it the main one).</summary>
    Border CvResultRow(string key)
    {
        var row = new Grid();
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var name = new TextBlock { Text = CvMoney ? key : CvName(key), FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(CvSoft), TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center, ToolTip = CvMoney && Fx.NameOf(key) is { Length: > 0 } n ? n : null };
        var value = new TextBlock { MaxWidth = 122, TextTrimming = TextTrimming.CharacterEllipsis, FontFamily = ThemeText, FontSize = 12, Foreground = Frozen(CvInk), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 0) };
        Typography.SetNumeralAlignment(value, FontNumeralAlignment.Tabular);
        var sign = new Run(CvMoney ? "" : " " + CvSym(key)) { Foreground = Frozen(CvSoft), FontSize = 10.5 };
        value.Inlines.Add(new Run());
        value.Inlines.Add(sign);
        Grid.SetColumn(value, 1);
        row.Children.Add(name);
        row.Children.Add(value);
        var b = new Border { Child = row, Height = 28, Padding = new Thickness(6, 0, 6, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 6), Background = Brushes.Transparent, Cursor = Cursors.Hand, Tag = (key, (Run)value.Inlines.FirstInline) };
        b.MouseEnter += (_, _) => { b.Background = Frozen(A(CvInk, 0x0A)); name.Foreground = Frozen(CvInk); };
        b.MouseLeave += (_, _) => { b.Background = Brushes.Transparent; name.Foreground = Frozen(CvSoft); };
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); CvPick(1, key); };
        return b;
    }

    /// <summary>A unit's short sign as people write it ("m3" → "m³", "kmh" → "km/h").</summary>
    string CvSym(string key) => key switch
    {
        "C" or "F" => "°" + key,
        "ms" when _cv?.Cat == "Speed" => "m/s",
        "kmh" => "km/h", "fts" => "ft/s", "floz" => "fl oz", "galuk" => "gal UK",
        _ when key.EndsWith('2') && key.Length > 1 => key[..^1] + "²",
        _ when key.EndsWith('3') && key.Length > 1 => key[..^1] + "³",
        _ => key,
    };

    /// <summary>The amount in a unit, as text ("" when it can't be worked out, e.g. no rates yet).</summary>
    string CvTo(string a, string b, double v)
    {
        double? r = CvMoney ? (_cvRates is { } rates ? Fx.Convert(rates, a, b, v) : null) : Converter.Convert(_cv!.Cat, a, b, v);
        return r is double d && double.IsFinite(d) ? (CvMoney ? Converter.Money(d) : Converter.Format(d)) : "";
    }

    /// <summary>Works the typed number out in every unit on the page, and says what one unit is worth.</summary>
    void CvConvert()
    {
        if (_cvLeft == null || _cv == null) return;
        var p = CvPair();
        bool ok = Converter.TryParse(_cvLeft.Text, out var v);
        if (ok && _cv.Value != _cvLeft.Text) { _cv.Value = _cvLeft.Text; CvSaveSoon(); }
        _cvLeft.FontSize = _cvLeft.Text.Length switch { > 15 => 14, > 11 => 18, > 9 => 22, _ => 26 };
        _cvOut = ok ? CvTo(p[0], p[1], v) : "";
        if (_cvHero != null)
        {
            _cvHero.FontSize = _cvOut.Length switch { > 14 => 13, > 11 => 16, > 9 => 20, _ => 25 };
            _cvHero.Text = _cvOut.Length > 0 ? _cvOut : "—";
            _cvHero.ToolTip = _cvOut.Length > 0 ? _cvOut : null; // (a long number is cut: the whole of it on hover)
        }
        if (_cvList != null)
            foreach (var row in _cvList.Children.OfType<FrameworkElement>())
                if (row.Tag is ValueTuple<string, Run> t)
                {
                    string text = ok ? CvTo(p[0], t.Item1, v) : "";
                    if (t.Item2.Text == text) continue;
                    t.Item2.Text = text;
                    row.ToolTip = text.Length > 0 ? text + " " + CvName(t.Item1) : null;
                }
        CvShowNote();
        if (!_cyber && !ok && _cvNote != null) _cvNote.Text = Loc.T("Enter an amount");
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
        _cvNote.Text = _cyber ? $"1 {Deg(p[0])} = {Converter.Format(unit)} {Deg(p[1])}"
            : $"1 {CvSym(p[0])} = {Converter.Format(unit)} {CvSym(p[1])}";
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
            if (CvMoney && !had && _cvSheet == null && _cvLeft?.IsKeyboardFocusWithin != true) { RebuildConverterPage(); return; } // (the usual currencies' row now knows which have rates)
        }
        if (CvMoney) CvConvert(); else CvShowNote();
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
        if (!_cyber && _workTyping) EndWorkTyping(giveBack: true);
        _cvRefreshSheet = null;
        if (_cvSheet is { } previous)
        {
            root.Children.Remove(previous);
            _cvSheet = null;
            if (!_cyber && Equals(previous.Tag, side)) return;
        }
        bool category = side < 0, results = side == 2;
        var p = CvPair();
        var sheet = new Grid { Tag = side };
        var wrap = new WrapPanel();
        var items = new Dictionary<string, Border>();
        int generation = 0;
        async void Fill(string find)
        {
            int current = ++generation;
            wrap.Children.Clear();
            if (category)
            {
                foreach (var cat in Converter.Categories)
                {
                    var chip = CvChip(Loc.T(cat.Key), cat.Key == _cv.Cat, () => { _cv.Cat = cat.Key; CvSaveSoon(); RebuildConverterPage(); });
                    chip.Width = 178;
                    chip.Height = 27;
                    chip.Margin = new Thickness(0, 0, 5, 4);
                    if (_cv.Cat == cat.Key) chip.AddHandler(MouseLeftButtonUpEvent, new MouseButtonEventHandler((_, _) => Close()), true);
                    wrap.Children.Add(chip);
                }
            }
            else if (results)
            {
                if (_cvList == null) return;
                if (_cvList.Parent is Panel old) old.Children.Remove(_cvList);
                _cvList.Width = 360;
                wrap.Children.Add(_cvList);
            }
            else if (CvMoney)
            {
                var codes = CvQuickCurrencies().Concat((_cvRates?.PerEur.Keys ?? Enumerable.Empty<string>()).OrderBy(k => k, StringComparer.Ordinal)).Distinct()
                    .Where(k => _cvRates?.PerEur.ContainsKey(k) ?? CvFirstCurrencies.Contains(k));
                if (find.Length > 0) codes = codes.Where(k => k.Contains(find, StringComparison.OrdinalIgnoreCase) || Fx.NameOf(k).Contains(find, StringComparison.OrdinalIgnoreCase));
                foreach (var code in codes)
                {
                    if (!items.TryGetValue(code, out var item))
                        items[code] = item = CvCurrencyItem(code, code == p[side], () => CvPick(side, code));
                    wrap.Children.Add(item);
                    if (code == p[side] && current == 1 && wrap.IsLoaded) item.BringIntoView();
                    if (wrap.Children.Count % 18 == 0)
                    {
                        await Dispatcher.Yield(DispatcherPriority.Background);
                        if (current != generation || !ReferenceEquals(_cvSheet, sheet)) return;
                    }
                }
                if (wrap.Children.Count == 0) wrap.Children.Add(new TextBlock { Text = "—", FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(CvSoft), Margin = new Thickness(4, 6, 0, 0) });
            }
            else
                foreach (var u in Converter.Find(_cv!.Cat)?.Units ?? Array.Empty<Converter.Unit>())
                {
                    string k = u.Key;
                    var chip = CvChip(_cyber ? Loc.T(u.Name) : $"{CvSym(k)}   ·   {Loc.T(u.Name)}", k == p[side], () => CvPick(side, k));
                    chip.Margin = new Thickness(0, 0, 4, 4);
                    if (!_cyber)
                    {
                        chip.Width = 178;
                        chip.Height = 27;
                        chip.Tag = k;
                        chip.ToolTip = Loc.T(u.Name);
                        ((TextBlock)chip.Child).TextTrimming = TextTrimming.CharacterEllipsis;
                        if (k == p[side]) chip.AddHandler(MouseLeftButtonUpEvent, new MouseButtonEventHandler((_, _) => Close()), true);
                    }
                    wrap.Children.Add(chip);
                }
        }

        void Close() { _cvRefreshSheet = null; root.Children.Remove(sheet); if (ReferenceEquals(_cvSheet, sheet)) _cvSheet = null; EndWorkTyping(giveBack: true); }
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
        string heading = category ? Loc.T("Category") : results ? Loc.T("Other results") : _cyber
            ? Cap(Loc.T(CvMoney ? "Pick a currency" : "Pick a unit")) : Loc.T(side == 0 ? "From" : "To") + "  ·  " + Loc.T(CvMoney ? "Currency" : _cv.Cat);
        head.Children.Add(new TextBlock { Text = heading, TextTrimming = TextTrimming.CharacterEllipsis, FontFamily = ThemeText, FontSize = _cyber ? 9 : 11.5, FontWeight = FontWeights.Medium, Foreground = Frozen(CvInk), VerticalAlignment = VerticalAlignment.Center });
        if (CvMoney && !results)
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
            _cvRefreshSheet = () => Fill(find.Text.Trim());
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
        var list = new ScrollViewer { Content = wrap, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, PanningMode = PanningMode.VerticalOnly };
        if (!results && !category) list.Loaded += (_, _) => wrap.Children.OfType<FrameworkElement>().FirstOrDefault(c => c.Tag is string t && t == p[side])?.BringIntoView();
        var body = new DockPanel();
        DockPanel.SetDock(head, Dock.Top);
        body.Children.Add(head);
        body.Children.Add(list);
        sheet.Children.Add(new Border
        {
            Child = body, Padding = new Thickness(12, 8, 8, 8), CornerRadius = new CornerRadius(_cyber ? 0 : 14),
            Background = _cyber ? Skin.Panel : VGrad((Mix(Color.FromRgb(15,15,19), SectionTint,.10),0), (Color.FromRgb(16,16,19),1)),
            BorderBrush = Frozen(CvLine), BorderThickness = new Thickness(1),
        });
        Grid.SetRow(sheet, 1);
        Grid.SetRowSpan(sheet, 2);
        Panel.SetZIndex(sheet, 10);
        root.Children.Add(sheet);
        _cvSheet = sheet;
        Fill("");
        if (!ReduceMotion)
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
        if (name.Length > 0) row.Children.Add(new TextBlock { Text = name, FontFamily = ThemeText, FontSize = 11, Foreground = Frozen(CvSoft), MaxWidth = 125, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(4, 0, 0, 0) });
        var b = new Border
        {
            Child = row, Width = 180, Height = 30, Padding = new Thickness(8, 0, 6, 0), Margin = new Thickness(0, 0, 4, 4), CornerRadius = new CornerRadius(_cyber ? 0 : 7), Cursor = Cursors.Hand, Tag = code,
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
