using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Search page: the notch's search and its AI chat, each one click away (the same as Alt+Space, now with a home of
/// its own, third in the row, before Calls). A switch on top picks one:
///  • Search: a big bar ("apps, files, settings, the web") and your usual apps under it, one click to open;
///  • Ask AI: a bar to ask anything, the chats you had lately (one click carries on) and ideas that fit right now.
/// Clicking the bar (or just typing while the pointer is over the notch) opens the same search or chat as always, in
/// place, so nothing about how they work changes. The switch slides, the content under it slides with it, and each
/// move has its soft sound.
/// </summary>
public partial class NotchWindow
{
    const int SearchPage = 8;

    bool _spAi;
    int _spTab; // 0 Search, 1 Ask AI, 2 Notes
    const double SegW = 396;
    readonly Border _spKeys = new() { Margin = new Thickness(0, 0, 10, 0) };
    Border? _askArrow;
    Grid? _spRoot;
    Border? _spLit, _spBar;
    TextBlock? _spBarGlyph, _spBarHint, _spSegSearch, _spSegAi, _spSegNotes;
    Grid? _spBody;
    readonly TranslateTransform _spLitShift = new(), _spBodyShift = new();

    UIElement BuildSearchPage()
    {
        _spRoot = new Grid { Width = 440, Height = 216, Background = Brushes.Transparent };
        var col = new Grid { Margin = new Thickness(22, 4, 22, 6) };
        col.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        col.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        col.RowDefinitions.Add(new RowDefinition());
        _spRoot.Children.Add(col);

        // ── the switch: Search | Ask AI, a lit capsule sliding under the one picked
        var seg = new Grid { Width = SegW, Height = 28, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 8) };
        seg.ColumnDefinitions.Add(new ColumnDefinition());
        seg.ColumnDefinitions.Add(new ColumnDefinition());
        seg.ColumnDefinitions.Add(new ColumnDefinition());
        var track = new Border { CornerRadius = new CornerRadius(15), Tag = "track" };
        Grid.SetColumnSpan(track, 3);
        seg.Children.Add(track);
        _spLit = new Border { CornerRadius = new CornerRadius(13), Margin = new Thickness(2), RenderTransform = _spLitShift };
        seg.Children.Add(_spLit);
        (UIElement half, TextBlock label) Half(string glyph, string text, int tab)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            row.Children.Add(Glyph(glyph, 11, Brushes.White).Also(g => g.Margin = new Thickness(0, 0, 6, 0)));
            var t = new TextBlock { Text = Loc.T(text), MaxWidth = 104, TextTrimming = TextTrimming.CharacterEllipsis, ToolTip = Loc.T(text), FontSize = 11.5, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
            row.Children.Add(t);
            var hit = new Border { Background = Brushes.Transparent, Child = row, Cursor = Cursors.Hand };
            Grid.SetColumn(hit, tab);
            hit.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
            // the side already picked: nothing to change (it would only fade the same things in again)
            hit.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (tab != _spTab) SearchTab(tab, animate: true); };
            return (hit, t);
        }
        var (hs, ls) = Half("", "Search", 0);
        var (ha, la) = Half("", "Ask AI", 1);
        var (hn, ln) = Half("\uE70B", "Notes", 2);
        _spSegSearch = ls; _spSegAi = la; _spSegNotes = ln;
        seg.Children.Add(hs);
        seg.Children.Add(ha);
        seg.Children.Add(hn);
        col.Children.Add(seg);

        // ── the bar: it looks like a search field; a click opens the real one (search or chat) right here
        var barRow = new Grid();
        barRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        barRow.ColumnDefinitions.Add(new ColumnDefinition());
        barRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        _spBarGlyph = Glyph("", 13, Brushes.White).Also(g => { g.Margin = new Thickness(14, 0, 10, 0); g.Opacity = 0.85; });
        barRow.Children.Add(_spBarGlyph);
        _spBarHint = new TextBlock { FontSize = 12.5, VerticalAlignment = VerticalAlignment.Center, Foreground = Frozen(Color.FromArgb(0xB8, 0xFF, 0xFF, 0xFF)), TextTrimming = TextTrimming.CharacterEllipsis };
        Grid.SetColumn(_spBarHint, 1);
        barRow.Children.Add(_spBarHint);
        Grid.SetColumn(_spKeys, 2);
        barRow.Children.Add(_spKeys);
        _askArrow = new Border
        {
            Height = 24, Width = 24, CornerRadius = new CornerRadius(12), Margin = new Thickness(0, 0, 7, 0),
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center,
            Child = Glyph("\uE72A", 11, Brushes.White).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
            Visibility = Visibility.Collapsed, IsHitTestVisible = false,
        };
        Grid.SetColumn(_askArrow, 2);
        barRow.Children.Add(_askArrow);
        _spBar = new Border
        {
            Height = 36, CornerRadius = new CornerRadius(18), BorderThickness = new Thickness(1), Child = barRow, Cursor = Cursors.IBeam,
            RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(), Margin = new Thickness(0, 0, 0, 8),
        };
        _spBar.MouseEnter += (_, _) => SearchBarHover(true);
        _spBar.MouseLeave += (_, _) => SearchBarHover(false);
        _spBar.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        _spBar.MouseLeftButtonUp += (_, e) => { e.Handled = true; SearchGo(null); };
        Grid.SetRow(_spBar, 1);
        col.Children.Add(_spBar);

        // ── what's under it: your usual apps, or your chats and ideas
        _spBody = new Grid { RenderTransform = _spBodyShift, ClipToBounds = false };
        Grid.SetRow(_spBody, 2);
        col.Children.Add(_spBody);

        _spTab = -1;
        SearchTab(_settings.SearchPageNotes ? 2 : _settings.SearchPageAi ? 1 : 0, animate: false);
        return _spRoot;
    }

    /// <summary>The page came into view: what's under the bar is read fresh (your usual apps, your latest chats).</summary>
    bool _spIndexWired;

    void OnSearchPageShown()
    {
        if (_spRoot == null) return;
        // the list of apps is read in the background the first time: the usual ones show up as soon as it's ready
        // (only when they changed: the same apps drawn again would blink under the pointer a moment after the page showed)
        if (!_spIndexWired) { _spIndexWired = true; _index.Changed += () => Dispatcher.BeginInvoke(() => { if (_page == SearchPage && _spTab == 0 && _settings.SearchFrequent && !_launcherOpen && UsualSig() != _spUsualSig) SearchFill(); }); }
        _index.Refresh();
        SearchPaint();
        if (_spTab == 0 && _spUsualLook == (Skin.Key, _accent, Loc.Lang) && UsualSig() == _spUsualSig) return;
        SearchFill();
    }

    /// <summary>Search or Ask AI: the capsule slides over, the bar and what's under it change with it.</summary>
    void SearchSide(bool ai, bool animate) => SearchTab(ai ? 1 : 0, animate);

    /// <summary>Search, Ask AI or Notes: the capsule slides over, the bar and what's under it change with it.</summary>
    void SearchTab(int tab, bool animate)
    {
        bool changed = tab != _spTab;
        if (changed && _spTab == 2) { FlushNote(); EndWorkTyping(giveBack: true); } // leaving the notes: what was typed is kept
        _spTab = tab;
        bool ai = tab == 1;
        _spAi = ai;
        if (animate && changed) FeelSound(Sfx.Cue.Pick); // the sound first, with the click (nothing below may hold it back)
        // remembered a moment later: writing the settings file isn't for the instant of the click
        if (changed && (_settings.SearchPageAi != ai || _settings.SearchPageNotes != (tab == 2))) { _settings.SearchPageAi = ai; _settings.SearchPageNotes = tab == 2; After(400, _settings.Save); }
        if (_spLit == null || _spBarHint == null || _spBarGlyph == null || _spBar == null) return;
        double third = SegW / 3.0;
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        if (animate && !ReduceMotion) _spLitShift.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(tab * third, TimeSpan.FromMilliseconds(210)) { EasingFunction = ease });
        else { _spLitShift.BeginAnimation(TranslateTransform.XProperty, null); _spLitShift.X = tab * third; }
        _spLit.Width = third - 4;
        _spLit.HorizontalAlignment = HorizontalAlignment.Left;
        if (_spSegSearch != null) _spSegSearch.Opacity = tab == 0 ? 1 : 0.6;
        if (_spSegAi != null) _spSegAi.Opacity = tab == 1 ? 1 : 0.6;
        if (_spSegNotes != null) _spSegNotes.Opacity = tab == 2 ? 1 : 0.6;
        _spBar.Visibility = tab == 2 ? Visibility.Collapsed : Visibility.Visible; // the notes have the room to themselves
        _spBarGlyph.Text = ai ? "" : "";
        SearchPaint();
        SearchFill(slideFrom: animate && changed && !ReduceMotion ? (tab > _lastSpTab ? 1 : -1) : 0);
        _lastSpTab = tab;
    }

    int _lastSpTab;

    /// <summary>Colours for the theme: the accent glows in the capsule and the bar's edge; Neon goes square and cyan.</summary>
    void SearchPaint()
    {
        if (_spLit == null || _spBar == null) return;
        if (_spSegSearch != null) _spSegSearch.ToolTip = _spSegSearch.Text = Loc.T("Search");
        if (_spSegAi != null)
        {
            _spSegAi.Text = Loc.T("Search.AskShort", "Ask AI");
            _spSegAi.ToolTip = Loc.T("Ask AI");
        }
        if (_spSegNotes != null) _spSegNotes.ToolTip = _spSegNotes.Text = Loc.T("Notes");
        if (_spBarHint != null) _spBarHint.Text = Loc.T(_spTab == 1 ? "Ask anything…" : "Apps, files, settings, the web…");
        var key = LauncherKeyTaken ? "" : LauncherKeyName;
        if (!Equals(_spKeys.Tag, key))
        {
            _spKeys.Tag = key;
            _spKeys.Child = key.Length > 0 ? Keycaps(Colors.White, key.Split('+')) : null;
        }
        var acc = BarAccent();
        _spLit.Background = _cyber ? Frozen(Color.FromArgb(0x30, acc.R, acc.G, acc.B)) : SurfaceFill(0x58);
        _spLit.BorderBrush = _cyber ? Frozen(Color.FromArgb(0x70, acc.R, acc.G, acc.B)) : Frozen(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF));
        _spLit.BorderThickness = new Thickness(1);
        _spLit.CornerRadius = SurfaceRadius(13);
        if (_spLit.Parent is Grid seg && seg.Children.OfType<Border>().FirstOrDefault(b => Equals(b.Tag, "track")) is { } track)
        {
            track.Background = Frozen(Color.FromArgb(0x24, 0x00, 0x00, 0x00));
            track.BorderBrush = Frozen(Color.FromArgb(0x1A, 0xFF, 0xFF, 0xFF));
            track.BorderThickness = new Thickness(1);
            track.CornerRadius = SurfaceRadius(15);
        }
        _spBar.Background = Frozen(_cyber ? Color.FromArgb(0xC0, 0x02, 0x06, 0x0C) : Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF));
        _spBar.BorderBrush = Frozen(Color.FromArgb(_spBar.IsMouseOver ? (byte)0x90 : (byte)0x48, acc.R, acc.G, acc.B));
        _spBar.CornerRadius = new CornerRadius(_cyber ? 0 : 12);
        bool compose = !_cyber && _spAi;
        _spBar.Height = compose ? 40 : 36;
        _spKeys.Margin = new Thickness(0, 0, compose ? 40 : 10, 0);
        if (_askArrow != null)
        {
            _askArrow.Visibility = compose ? Visibility.Visible : Visibility.Collapsed;
            _askArrow.Background = Frozen(A(SectionTint, 0x54));
        }
        if (compose)
        {
            _spBar.Background = SurfaceFill(0x36);
            _spBar.BorderBrush = Frozen(A(SectionTint, _spBar.IsMouseOver ? (byte)0xD8 : (byte)0x70));
            _spBar.CornerRadius = SurfaceRadius(15);
        }
        if (_spBarGlyph != null) _spBarGlyph.Foreground = Frozen(compose ? SectionTint : Lighten(acc, 0.35));
    }

    void SearchBarHover(bool on)
    {
        SearchPaint();
        if (ReduceMotion || _spBar?.RenderTransform is not ScaleTransform st) return;
        var a = new DoubleAnimation(on ? 1.015 : 1, TimeSpan.FromMilliseconds(220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
        st.BeginAnimation(ScaleTransform.ScaleXProperty, a);
        st.BeginAnimation(ScaleTransform.ScaleYProperty, a);
    }

    /// <summary>
    /// One of your usual apps (the Search page and the launcher): its icon and name (cut with "…" when long, in full in
    /// the tip). Resting on it, no box: the icon lifts a touch and grows, a soft shadow (Neon: a glow in its colour) rises under
    /// it, the name brightens, and a small × (take it out of your usual) shows on the icon's corner. Click opens it;
    /// right-click takes it out too.
    /// </summary>
    FrameworkElement UsualTile(LauncherIndex.Entry e, Action<LauncherIndex.Entry, FrameworkElement>? hide = null)
    {
        hide ??= HideUsual;
        var acc = BarAccent();
        var host = new Grid { Background = Brushes.Transparent, Cursor = Cursors.Hand, Margin = new Thickness(1, 0, 1, 0), Height = 60, ToolTip = e.Name };
        var icon = new Border { Width = 30, Height = 30, CornerRadius = new CornerRadius(_cyber ? 0 : 8), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 6, 0, 0), RenderTransformOrigin = new Point(0.5, 0.5) };
        IconInto(icon, e.Target);
        var glow = new System.Windows.Media.Effects.DropShadowEffect { Color = _cyber ? acc : Colors.Black, BlurRadius = _cyber ? 16 : 12, ShadowDepth = _cyber ? 0 : 2, Direction = 270, Opacity = 0 };
        var name = new TextBlock
        {
            Text = e.Name, FontSize = 10, TextTrimming = TextTrimming.CharacterEllipsis, TextAlignment = TextAlignment.Center, HorizontalAlignment = HorizontalAlignment.Stretch,
            VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(2, 42, 2, 0), Foreground = DimBrush,
        };
        var x = new Border
        {
            Width = 13, Height = 13, CornerRadius = new CornerRadius(_cyber ? 0 : 6.5), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(30, 1, 0, 0), Opacity = 0, IsHitTestVisible = false, ToolTip = Loc.T("Take it out of your usual"),
            Background = Frozen(_cyber ? Color.FromRgb(0x2A, 0x08, 0x10) : Color.FromArgb(0xE6, 0x1C, 0x1C, 0x22)),
            BorderBrush = Frozen(_cyber ? CyRed : Color.FromArgb(0x50, 0xFF, 0xFF, 0xFF)), BorderThickness = new Thickness(1),
            Child = new TextBlock { Text = "", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 6.5, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Foreground = Frozen(_cyber ? CyRed : Colors.White) },
        };
        host.Children.Add(icon);
        host.Children.Add(name);
        host.Children.Add(x);
        var lift = new TranslateTransform();
        var grow = new ScaleTransform(1, 1);
        icon.RenderTransform = new TransformGroup { Children = { grow, lift } };
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        void To(double up, double size, double shine, double badge, int ms)
        {
            var d = TimeSpan.FromMilliseconds(ReduceMotion ? 1 : ms);
            lift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(up, d) { EasingFunction = ease });
            grow.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(size, d) { EasingFunction = ease });
            grow.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(size, d) { EasingFunction = ease });
            x.BeginAnimation(OpacityProperty, new DoubleAnimation(badge, d));
            if (!ReduceMotion) glow.BeginAnimation(System.Windows.Media.Effects.DropShadowEffect.OpacityProperty, new DoubleAnimation(shine, d));
        }
        host.MouseEnter += (_, _) =>
        {
            if (!ReduceMotion) icon.Effect = glow;
            x.IsHitTestVisible = true;
            To(-2, 1.08, 0.75, 1, 170);
            name.Foreground = Brushes.White;
        };
        host.MouseLeave += (_, _) =>
        {
            x.IsHitTestVisible = false;
            To(0, 1, 0, 0, 220);
            name.Foreground = DimBrush;
        };
        host.MouseLeftButtonDown += (_, _) => { if (!ReduceMotion) { grow.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(0.94, TimeSpan.FromMilliseconds(90))); grow.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(0.94, TimeSpan.FromMilliseconds(90))); } };
        host.MouseLeftButtonUp += (_, ev) =>
        {
            ev.Handled = true;
            if (x.IsMouseOver) { hide(e, host); return; }
            To(-2, 1.08, 0.75, 1, 120);
            _index.Used(e);
            OpenTarget(e.Target);
        };
        host.MouseRightButtonUp += (_, ev) => { ev.Handled = true; hide(e, host); };
        return host;
    }

    /// <summary>Out of your usual: the tile folds away and the row closes up (the launcher's Ctrl+Z still brings it back).</summary>
    void HideUsual(LauncherIndex.Entry e, FrameworkElement tile)
    {
        if (!_settings.SearchHiddenApps.Contains(e.Target)) _settings.SearchHiddenApps.Add(e.Target);
        _settings.Save();
        _lastHidden = e;
        FeelSound(Services.Sfx.Cue.Clear);
        tile.IsHitTestVisible = false;
        var scale = new ScaleTransform(1, 1, tile.ActualWidth / 2, 20);
        tile.RenderTransform = scale;
        var shrink = new DoubleAnimation(1, 0.6, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 170)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseIn } };
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, shrink);
        scale.BeginAnimation(ScaleTransform.ScaleYProperty, shrink);
        var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 170));
        fade.Completed += (_, _) => { if (_spTab == 0) SearchFill(); };
        tile.BeginAnimation(OpacityProperty, fade);
    }

    string _spUsualSig = "";
    (string, Color, string)? _spUsualLook;

    /// <summary>Which usual apps the page would show now, in order (to know whether drawing them again changes anything).</summary>
    string UsualSig() => _settings.SearchFrequent ? string.Join("|", _index.Favourites(6, _settings.SearchHiddenApps).Take(6).Select(e => e.Target)) : "";

    /// <summary>Under the bar: your usual apps (Search), or your latest chats and ideas for right now (Ask AI).</summary>
    async void SearchFill(int slideFrom = 0)
    {
        if (_spBody == null) return;
        _spUsualLook = _spTab == 0 ? (Skin.Key, _accent, Loc.Lang) : null;
        _spBody.Children.Clear();
        var stack = new StackPanel();
        _spBody.Children.Add(stack);
        TextBlock Label(string t) => new() { Text = _cyber ? t.ToUpperInvariant() : t, FontSize = 10.5, FontWeight = FontWeights.SemiBold, Foreground = DimBrush, Height = 17, Margin = new Thickness(4, 0, 0, 0) };

        if (_spTab == 2) stack.Children.Add(NotesView()); // (NotchWindow.Notes)
        else if (!_spAi)
        {
            var usual = _settings.SearchFrequent ? _index.Favourites(6, _settings.SearchHiddenApps).ToList() : new();
            _spUsualSig = string.Join("|", usual.Take(6).Select(e => e.Target));
            if (usual.Count > 0)
            {
                stack.Children.Add(Label(Loc.T("Your usual")));
                var row = new UniformGrid { Columns = _cyber ? 6 : Math.Min(6, usual.Count), Rows = 1 };
                foreach (var e in usual.Take(6)) row.Children.Add(UsualTile(e));
                stack.Children.Add(row);
            }
            else stack.Children.Add(Hint(Loc.T("Type to find apps, files, settings and answers from the web. The apps you open most will wait here.")));
        }
        else if (!_settings.AiChat) stack.Children.Add(Hint(Loc.T("The AI chat is off: turn it on in Settings → AI chat.")));
        else
        {
            // Reading history can include large attachments. Discard results for a superseded tab.
            var chats = _settings.AiHistory ? await Task.Run(() => ChatStore.Recent(2)) : new();
            if (stack.Parent != _spBody || !_settings.AiChat) return;
            if (!_settings.AiHistory) chats.Clear();
            if (!_cyber) stack.Children.Add(AskOverview(chats));
            else
            {
                if (chats.Count > 0)
                {
                    stack.Children.Add(Label(Loc.T("Pick up where you left off")));
                    foreach (var c in chats) stack.Children.Add(ChatRowFor(c));
                }
                var ideas = WelcomeIdeas().Take(3).ToList();
                if (ideas.Count > 0)
                {
                    stack.Children.Add(Label(Loc.T("Try")).Also(l => l.Margin = new Thickness(4, chats.Count > 0 ? 2 : 0, 0, 0)));
                    var wrap = new UniformGrid { Columns = ideas.Count, Rows = 1, Margin = new Thickness(-2, 0, -2, 0) };
                    foreach (var idea in ideas) wrap.Children.Add(IdeaChip(idea));
                    stack.Children.Add(wrap);
                }
            }
        }

        // in: slides from the side it came from, each part a beat after the one above
        if (ReduceMotion || slideFrom == 0) return;
        int i = 0;
        foreach (UIElement el in stack.Children)
        {
            el.Opacity = 0;
            var begin = TimeSpan.FromMilliseconds(16 * i++);
            el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(150)) { BeginTime = begin });
        }
        _spBodyShift.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(slideFrom * 12, 0, TimeSpan.FromMilliseconds(190)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
    }

    /// <summary>While the search or the chat is open, the page under it steps back (and comes back after).</summary>
    void LaunchVeil(bool on)
    {
        var t = TimeSpan.FromMilliseconds(ReduceMotion ? 1 : on ? 160 : 280);
        var parts = new List<UIElement> { Pager, Dots };
        if (PageTitle.Parent is UIElement header) parts.Add(header);
        if (_barLit != null) parts.Add(_barLit);
        foreach (var el in parts)
            el.BeginAnimation(OpacityProperty, new DoubleAnimation(on ? 0 : 1, t) { BeginTime = on ? TimeSpan.Zero : TimeSpan.FromMilliseconds(60) });
    }

    /// <summary>From the Search page: the search's box starts where the page's bar was and settles in its place.</summary>
    void LaunchRise()
    {
        double from = _launchRiseFrom;
        _launchRiseFrom = 0;
        if (from < 4 || ReduceMotion) { _launchShift.BeginAnimation(TranslateTransform.YProperty, null); _launchShift.Y = 0; return; }
        _launchShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(from, 0, TimeSpan.FromMilliseconds(460)) { EasingFunction = new Controls.SpringEase { Damping = 0.82 } });
    }

    TextBlock Hint(string text) => new() { Text = text, FontSize = 12, Foreground = DimBrush, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, Margin = new Thickness(26, 23, 26, 0), LineHeight = 18 };

    // 122 logical pixels beneath the composer. Keep three prompts in reach even with history off.
    Grid AskOverview(IReadOnlyList<ChatStore.Info> chats)
    {
        var grid = new Grid { Height = 122 };
        var ideas = new StackPanel();
        TextBlock Head(string key) => new()
        {
            Text = Loc.T(key), Height = 19, Margin = new Thickness(3, 0, 0, 0), FontSize = 10.5,
            FontWeight = FontWeights.SemiBold, Foreground = Frozen(A(TextTone, 0xBB)), TextTrimming = TextTrimming.CharacterEllipsis,
        };
        if (chats.Count > 0)
        {
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(211) });
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            var recent = new StackPanel { Margin = new Thickness(0, 0, 12, 0) };
            recent.Children.Add(Head("Pick up where you left off"));
            foreach (var c in chats) recent.Children.Add(ChatRowFor(c));
            grid.Children.Add(recent);
            Grid.SetColumn(ideas, 1);
        }
        ideas.Children.Add(Head("Try"));
        foreach (string idea in WelcomeIdeas().Take(3)) ideas.Children.Add(IdeaChip(idea));
        grid.Children.Add(ideas);
        return grid;
    }

    /// <summary>One of your chats: its title and when; a click opens it to carry on.</summary>
    FrameworkElement ChatRowFor(ChatStore.Info c)
    {
        var row = new Grid();
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.Children.Add(Glyph("", 11, Brushes.White).Also(g => { g.Opacity = 0.7; g.Margin = new Thickness(10, 0, 8, 0); }));
        var title = new TextBlock { Text = c.Title.Length > 0 ? c.Title : Loc.T("A chat"), FontSize = 11.5, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        Grid.SetColumn(title, 1);
        row.Children.Add(title);
        var when = new TextBlock { Text = Ago(c.Updated), FontSize = 11, Foreground = DimBrush, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 10, 0) };
        Grid.SetColumn(when, 2);
        row.Children.Add(when);
        var card = new Border
        {
            Child = row, Height = 26, ToolTip = c.Title, Margin = new Thickness(0, 0, 0, 2), CornerRadius = new CornerRadius(_cyber ? 0 : 9), Cursor = Cursors.Hand,
            Background = Frozen(Color.FromArgb(0x16, 0xFF, 0xFF, 0xFF)), BorderBrush = Frozen(Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)), BorderThickness = new Thickness(1),
        };
        card.MouseEnter += (_, _) => card.Background = Frozen(Color.FromArgb(0x26, 0xFF, 0xFF, 0xFF));
        card.MouseLeave += (_, _) => card.Background = Frozen(Color.FromArgb(0x16, 0xFF, 0xFF, 0xFF));
        if (!_cyber)
        {
            var (icon, tone) = ChatTopicLook(c.Title);
            var content = new DockPanel { Margin = new Thickness(9, 0, 9, 0) };
            content.Children.Add(new Border
            {
                Child = Glyph(icon, 12, Frozen(Lighten(tone, .3))).Also(g => g.HorizontalAlignment = HorizontalAlignment.Center),
                Width = 26, Height = 26, Background = Frozen(A(tone, 0x28)), CornerRadius = SurfaceRadius(9), Margin = new Thickness(0, 0, 9, 0),
            });
            row.Children.Remove(title);
            row.Children.Remove(when);
            title.FontWeight = FontWeights.SemiBold;
            when.Margin = new Thickness(0, 1, 0, 0);
            when.FontSize = 10;
            content.Children.Add(new StackPanel { VerticalAlignment = VerticalAlignment.Center, Children = { title, when } });
            card.Child = content;
            card.Height = 48;
            card.CornerRadius = SurfaceRadius(12);
            card.Margin = new Thickness(0, 0, 0, 4);
            card.Background = SurfaceFill();
            card.MouseLeave += (_, _) => card.Background = SurfaceFill();
        }
        string id = c.Id;
        card.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        card.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            FeelSound(Sfx.Cue.Open);
            _launchFromPage = true; // opened from the page, like its bar: Esc comes back here
            OpenLauncher(null);
            if (ChatStore.Load(id) is { } s) StartSession(s);
            EnterChat(null, resume: true);
        };
        return card;
    }

    FrameworkElement IdeaChip(string idea)
    {
        var acc = _cyber ? CyCyan : _accent == Colors.White ? Color.FromRgb(0x8E, 0x8C, 0xFF) : _accent;
        var chip = new Border
        {
            CornerRadius = new CornerRadius(_cyber ? 0 : 11), Padding = new Thickness(6, 1, 6, 1), Height = 32, Margin = new Thickness(2, 0, 2, 0), Cursor = Cursors.Hand,
            Background = Frozen(Color.FromArgb(0x22, acc.R, acc.G, acc.B)), BorderBrush = Frozen(Color.FromArgb(0x48, acc.R, acc.G, acc.B)), BorderThickness = new Thickness(1),
            Child = new TextBlock { Text = Loc.T(idea), ToolTip = Loc.T(idea), FontSize = 10.5, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis, LineHeight = 13, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
        };
        if (!_cyber)
        {
            var (icon, tone) = IdeaLook(idea);
            var line = new DockPanel();
            line.Children.Add(Glyph(icon, 12, Frozen(Lighten(tone, .35))).Also(x => x.Margin = new Thickness(2, 0, 9, 0)));
            var arrow = Glyph("\uE8A7", 9, DimBrush);
            DockPanel.SetDock(arrow, Dock.Right);
            line.Children.Add(arrow);
            var prompt = (TextBlock)chip.Child;
            chip.Child = null;
            prompt.TextAlignment = TextAlignment.Left;
            prompt.FontSize = 11;
            prompt.Margin = new Thickness(0, 0, 5, 0);
            line.Children.Add(prompt);
            chip.Child = line;
            chip.Height = 34;
            chip.Margin = new Thickness(0);
            chip.Background = Brushes.Transparent;
            chip.BorderThickness = new Thickness(0, 0, 0, 1);
            chip.BorderBrush = Frozen(A(TextTone, 0x20));
            chip.CornerRadius = new CornerRadius(0);
        }
        chip.MouseEnter += (_, _) => chip.Background = Frozen(Color.FromArgb(0x3A, acc.R, acc.G, acc.B));
        chip.MouseLeave += (_, _) => chip.Background = _cyber ? Frozen(Color.FromArgb(0x22, acc.R, acc.G, acc.B)) : Brushes.Transparent;
        chip.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        chip.MouseLeftButtonUp += (_, e) => { e.Handled = true; SearchGo(Loc.T(idea), ask: true); };
        return chip;
    }

    bool _launchFromPage;
    double _launchRiseFrom;

    /// <summary>The bar was clicked (or an idea): the real search or chat opens here, in the side that's picked.</summary>
    void SearchGo(string? text, bool ask = false)
    {
        FeelSound(Sfx.Cue.Open);
        _launchFromPage = true;
        // where the page's bar is: the search's own box rises from there into its place
        _launchRiseFrom = _spBar != null && _spBar.IsVisible ? Math.Max(0, _spBar.TranslatePoint(new Point(0, 0), Expanded).Y - 8) : 0;
        if (_spAi || ask)
        {
            OpenLauncher(null);
            if (!_settings.AiChat) return;
            EnterChat(text); // an idea is asked right away; the bar opens an empty chat ready to type
        }
        else OpenLauncher(text);
    }
}
