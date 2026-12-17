using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;
using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

/// <summary>
/// The Work page, second in the control center. Three tabs:
///  • Now: what you're on (a document, a PDF, a page, code), how long today, its project, and the things worth doing
///    with it (summarize, check, explain, chart, translate…), answered right on the card; or ask anything about it;
///  • Projects: what you work on, grouped by itself from what you use together; pin, rename, set a stage, drag a
///    file or a tab from one project to another (or a file in from Explorer), reopen everything in one click, or ask
///    a question about the whole project (its documents, PDFs and pages read together);
///  • Notifs & alerts: every notification the notch caught and its own alerts, kept two weeks, by day, by app,
///    searchable; people waiting on an answer; how each app may come in (NotchWindow.NotifsPage).
/// The AI is only asked when you click; the rest is local and instant.
/// </summary>
public partial class NotchWindow
{
    const int WorkPage = 7;
    Grid? _workPage, _workBody;
    string? _workBuiltFor;
    int _workTab;
    TextBlock? _workNote;
    readonly List<(Border Hit, TextBlock Label, Border Line)> _workTabs = new();
    TextBlock? _inboxBadge, _workTitle;
    readonly List<TextBlock> _workGlyphs = new();
    CancellationTokenSource? _workAsk;
    string _inboxView = "all", _inboxApp = "", _inboxFind = ""; // (Notifs & alerts: its view, one app, a search)
    readonly HashSet<string> _inboxOpen = new();
    bool _workTyping;
    IntPtr _workTypingPrev;
    readonly Dictionary<string, (string Q, string Md, DateTime At)> _nowAnswers = new();
    string? _nowShownKey;
    bool _workAskRunning;
    bool _workCalm; // the tab is drawn again in place (after a click): no fade-ins
    TextBox? _workDraft; // a box on the page with something typed in it: nothing redraws by itself over it
    string? _workFocusFor; // the box a click just asked for ("rename:id", "ask:id"): only that one takes the keyboard
    const double RailTile = 39, RailGap = 4;
    Border? _workPill, _workPillBar;
    readonly TranslateTransform _workPillAt = new();
    Controls.NotchFace? _workFace;
    TextBlock? _workCount;
    ContentControl? _workHeadRight;

    Color WorkAcc => _cyber ? CyCyan : ChatAccent;
    Color WorkHot => _cyber ? CyYellow : Lighten(ChatAccent, 0.35);
    FontFamily WorkFont => ThemeText;
    string Cap(string s) => _cyber ? s.ToUpperInvariant() : s;

    Grid BuildWorkPage()
    {
        _workPage = new Grid { Width = PageWidth, Height = 216 };
        Deactivated += (_, _) => { if (_workTyping) EndWorkTyping(giveBack: false); }; // a click elsewhere: the keyboard is that app's again
        RebuildWorkPage();
        return _workPage;
    }

    void RebuildWorkPage()
    {
        if (_workPage == null) return;
        _workBuiltFor = Skin.Key + "|" + _accent;
        _workPage.Children.Clear();
        _workTabs.Clear();
        _workGlyphs.Clear();
        var acc = WorkAcc;
        // a slim rail on the left: four tabs, a highlight that glides to the one you're on, and Pixo resting at the bottom
        var root = new Grid { Margin = _cyber ? new Thickness(7, 2, 14, 4) : new Thickness(12, 2, 16, 4) };
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(67) });
        root.ColumnDefinitions.Add(new ColumnDefinition());

        var railGrid = new Grid();
        var rail = new StackPanel { VerticalAlignment = VerticalAlignment.Top };
        _workPill = new Border
        {
            Height = RailTile, VerticalAlignment = VerticalAlignment.Top, IsHitTestVisible = false, CornerRadius = new CornerRadius(_cyber ? 0 : 11),
            Background = _cyber ? Frozen(A(CyYellow, 0x18)) : Frozen(A(acc, 0x2E)),
            BorderBrush = Frozen(_cyber ? A(CyYellow, 0x70) : Colors.Transparent), BorderThickness = new Thickness(_cyber ? 1 : 0),
            RenderTransform = _workPillAt,
        };
        if (_cyber) NeonCorner(_workPill, 6, 0);
        else
        {
            _workPill.Background = SurfaceFill(0x49);
            _workPill.CornerRadius = SurfaceRadius(12);
            _workPill.BorderThickness = new Thickness(1);
            _workPill.BorderBrush = Frozen(A(SectionTint, 0x45));
        }
        _workPillBar = new Border { Width = 2.5, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, 9, 0, 9), CornerRadius = new CornerRadius(1.5), Background = Frozen(_cyber ? CyYellow : Lighten(acc, 0.25)) };
        _workPill.Child = _workPillBar;
        railGrid.Children.Add(_workPill);
        railGrid.Children.Add(rail);
        var railFrame = new Border
        {
            Child = railGrid, Padding = _cyber ? new Thickness(4) : new Thickness(0, 4, 6, 4), Margin = new Thickness(0, 0, 11, 0),
            Background = _cyber ? Frozen(Color.FromArgb(0xB0, 0x02, 0x08, 0x0C)) : Brushes.Transparent,
            BorderBrush = Frozen(_cyber ? A(CyCyan, 0x45) : Skin.Line), BorderThickness = _cyber ? new Thickness(1) : new Thickness(0, 0, 1, 0),
        };
        if (_cyber) NeonCorner(railFrame, 7, 7);
        // the wheel over the rail moves between its tabs (one notch, one tab)
        railFrame.PreviewMouseWheel += (_, e) =>
        {
            e.Handled = true;
            var now = DateTime.UtcNow;
            if ((now - _railWheelAt).TotalMilliseconds > 400) _railWheel = 0;
            _railWheelAt = now;
            _railWheel += e.Delta;
            if (Math.Abs(_railWheel) < 100 || (now - _railTabAt).TotalMilliseconds < 220) return;
            int to = WorkOrder[Math.Clamp(WorkPos(_workTab) + (_railWheel < 0 ? 1 : -1), 0, WorkOrder.Length - 1)];
            _railWheel = 0;
            if (to == _workTab) return;
            _railTabAt = now;
            ShowWorkTab(to);
        };
        (string Name, string Glyph)[] tabs = { ("Now", ""), ("Projects", ""), ("Notifs", G.Bell), ("Chats", "\uE8BD") };
        // in the rail's order: Now, Chats, Projects, Notifs (Chats right under Now: messages are a click away)
        for (int pos = 0; pos < WorkOrder.Length; pos++)
        {
            int i = WorkOrder[pos];
            int idx = i;
            var glyph = new TextBlock { Text = tabs[i].Glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 14.5, HorizontalAlignment = HorizontalAlignment.Center, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(1, 1) };
            var label = new TextBlock { Text = Cap(Loc.T(tabs[i].Name + " (rail tab)", tabs[i].Name)), FontFamily = WorkFont, FontSize = _cyber ? 7.5 : 10, FontWeight = _cyber ? FontWeights.SemiBold : FontWeights.Medium, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 2, 0, 0) };
            var line = new Border { Width = 0, Opacity = 0 }; // (the pill's bar shows the tab you're on now)
            var cell = new Grid();
            cell.Children.Add(new StackPanel { VerticalAlignment = VerticalAlignment.Center, Children = { glyph, new Viewbox { StretchDirection = StretchDirection.DownOnly, Child = label } } }); // (a long word shrinks to the rail)
            if (i == ChatsTab)
            {
                // new messages from people since you last looked: a count on the tab (NotchWindow.WorkChats)
                _chatsBadge = new TextBlock { FontSize = _cyber ? 8.5 : 9, FontWeight = _cyber ? FontWeights.Bold : FontWeights.SemiBold, Foreground = Frozen(_cyber ? Colors.Black : Colors.White), FontFamily = WorkFont, HorizontalAlignment = HorizontalAlignment.Center };
                cell.Children.Add(new Border
                {
                    Child = _chatsBadge, Background = Frozen(_cyber ? CyYellow : Color.FromRgb(0x30, 0x9C, 0xFF)), CornerRadius = new CornerRadius(_cyber ? 0 : 7), MinWidth = 14, Height = 14,
                    Padding = new Thickness(3, 0, 3, 0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 1, 1, 0),
                    BorderBrush = Frozen(Color.FromArgb(0xFF, 0x10, 0x10, 0x14)), BorderThickness = new Thickness(_cyber ? 0 : 1.5), Visibility = Visibility.Collapsed,
                });
            }
            if (i == 2)
            {
                _inboxBadge = new TextBlock { FontSize = _cyber ? 8.5 : 9, FontWeight = _cyber ? FontWeights.Bold : FontWeights.SemiBold, Foreground = Frozen(_cyber ? Colors.Black : Colors.White), FontFamily = WorkFont, HorizontalAlignment = HorizontalAlignment.Center };
                cell.Children.Add(new Border
                {
                    Child = _inboxBadge, Background = Frozen(_cyber ? CyYellow : Color.FromRgb(0xFF, 0x5A, 0x5F)), CornerRadius = new CornerRadius(_cyber ? 0 : 7), MinWidth = 14, Height = 14,
                    Padding = new Thickness(3, 0, 3, 0), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 1, 1, 0),
                    BorderBrush = Frozen(Color.FromArgb(0xFF, 0x10, 0x10, 0x14)), BorderThickness = new Thickness(_cyber ? 0 : 1.5),
                });
            }
            var hit = new Border { Child = cell, Height = RailTile, Margin = new Thickness(0, 0, 0, pos < WorkOrder.Length - 1 ? RailGap : 0), Cursor = Cursors.Hand, CornerRadius = new CornerRadius(_cyber ? 0 : 11), Background = Brushes.Transparent, ToolTip = i == 2 ? "Notifs & alerts" : tabs[i].Name };
            hit.MouseEnter += (_, _) =>
            {
                if (idx != _workTab) hit.Background = Frozen(_cyber ? A(CyCyan, 0x10) : Color.FromArgb(0x0E, 0xFF, 0xFF, 0xFF));
                if (!Eco && glyph.RenderTransform is ScaleTransform gs) { var k = new DoubleAnimation(1.06, TimeSpan.FromMilliseconds(220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } }; gs.BeginAnimation(ScaleTransform.ScaleXProperty, k); gs.BeginAnimation(ScaleTransform.ScaleYProperty, k); }
                _workFace?.LookAt(0, -(WorkPos(idx) - 1) * 0.6 + 0.6); // Pixo glances up at the tab you point at
            };
            hit.MouseLeave += (_, _) =>
            {
                hit.Background = Brushes.Transparent;
                if (glyph.RenderTransform is ScaleTransform gs) { var k = new DoubleAnimation(1, TimeSpan.FromMilliseconds(200)); gs.BeginAnimation(ScaleTransform.ScaleXProperty, k); gs.BeginAnimation(ScaleTransform.ScaleYProperty, k); }
            };
            hit.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
            hit.MouseLeftButtonUp += (_, e) => { e.Handled = true; ShowWorkTab(idx); };
            _workTabs.Add((hit, label, line));
            _workGlyphs.Add(glyph);
            rail.Children.Add(hit);
        }
        // Pixo, at the foot of the rail: it watches the page and feels what you do on it
        _workFace = new Controls.NotchFace(12) { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 2), Neon = _cyber, Accent = PalAccent(), Eco = Eco, Cursor = Cursors.Hand, IsHitTestVisible = true, ToolTip = "Pixo" };
        _workFace.SetOutfit(FaceOutfitNow(), animate: false);
        _workFace.MouseLeftButtonUp += (_, e) => { e.Handled = true; _workFace.Poke(); };
        _workFace.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        _workFace.Visibility = _settings.NotchFace ? Visibility.Visible : Visibility.Collapsed;
        railGrid.Children.Add(_workFace);
        root.Children.Add(railFrame);

        // the tab's title and a line for what just happened, then its content
        var side = new Grid();
        side.RowDefinitions.Add(new RowDefinition { Height = new GridLength(26) });
        side.RowDefinitions.Add(new RowDefinition());
        // the tab's title, a quiet count beside it ("3 active"), and on the right its one action and what just happened
        var head = new Grid { Margin = new Thickness(0, 0, 0, 2) };
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new ColumnDefinition());
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var titleRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _workTitle = new TextBlock { FontFamily = WorkFont, FontSize = _cyber ? 13 : 14, FontWeight = _cyber ? FontWeights.Bold : FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center, Foreground = Frozen(_cyber ? CyYellow : Colors.White) };
        titleRow.Children.Add(_workTitle);
        _workCount = new TextBlock { FontFamily = WorkFont, FontSize = 11, Typography = { NumeralAlignment = FontNumeralAlignment.Tabular }, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 1, 0, 0), Foreground = Frozen(A(TextTone, 0xB4)) };
        titleRow.Children.Add(_workCount);
        head.Children.Add(titleRow);
        _workNote = new TextBlock { FontSize = 11, FontFamily = WorkFont, Foreground = Frozen(_cyber ? CyCyan : Lighten(acc, 0.35)), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 170, Opacity = 0, Margin = new Thickness(8, 0, 8, 0) };
        Grid.SetColumn(_workNote, 1);
        head.Children.Add(_workNote);
        _workHeadRight = new ContentControl { Focusable = false, VerticalAlignment = VerticalAlignment.Center };
        Grid.SetColumn(_workHeadRight, 2);
        head.Children.Add(_workHeadRight);
        side.Children.Add(head);
        _workBody = new Grid { Margin = new Thickness(0, 2, 0, 0), ClipToBounds = true };
        Grid.SetRow(_workBody, 1);
        side.Children.Add(_workBody);
        Grid.SetColumn(side, 1);
        root.Children.Add(side);
        _workPage.Children.Add(root);
        RenderWorkTab(animate: false);
    }

    bool _workImported;
    void ImportWorkHistory()
    {
        if (_workImported) return;
        LoadTodaysToasts();
        List<(DateTime, string, string, string)> earlier;
        lock (_recentToasts) earlier = _recentToasts.ToList();
        NotifHistory.ImportOnce(earlier);
        _workImported = true;
    }

    void OnWorkShown()
    {
        ImportWorkHistory();
        // a message came in since you last looked: the page opens right on Chats
        if (_workTab != ChatsTab && !_workTyping && !WorkDrafting() && NewChats() > 0 && !_chatsFocusBox) _workTab = ChatsTab;
        // a rename left half done: the page comes back without its box (a box only takes the keyboard after a click)
        if (!_workTyping) { _renaming = null; _workFocusFor = null; }
        if (_workBuiltFor != Skin.Key + "|" + _accent) RebuildWorkPage();
        else if (!_workTyping && !WorkDrafting()) RenderWorkTab(animate: !_lateShow); // (after landing: drawn again in place, no second entrance)
        if (_cyber && _workTitle != null) CyberDecode(_workTitle);
    }

    int _railWheel;
    DateTime _railWheelAt, _railTabAt;

    void ShowWorkTab(int tab)
    {
        if (tab == _workTab) { RenderWorkTab(animate: false); return; }
        _workTab = tab;
        EndWorkTyping(giveBack: true);
        RenderWorkTab(animate: true);
        _workFace?.Play(Controls.NotchFace.Emote.Nod, .6);
        FeelSound(Sfx.Cue.Tap);
        if (_cyber) { CyberGlitch(strong: false, light: true); if (_workTitle != null) CyberDecode(_workTitle); }
    }

    /// <summary>A short line at the top right ("Reopened 5"), for a few seconds.</summary>
    void WorkSay(string text)
    {
        WorkFeel(text);
        if (_workNote == null) return;
        _workNote.Text = Cap(text);
        _workNote.BeginAnimation(OpacityProperty, null);
        var a = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromSeconds(3.2) };
        a.KeyFrames.Add(new LinearDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(Eco ? 0 : 160))));
        a.KeyFrames.Add(new LinearDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromSeconds(2.6))));
        a.KeyFrames.Add(new LinearDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.FromSeconds(3.2))));
        _workNote.BeginAnimation(OpacityProperty, a);
    }

    /// <summary>What the page just said, as Pixo feels it (pinned: hearts; removed: it eats it; done: proud...).</summary>
    void WorkFeel(string said)
    {
        string t = said.ToLowerInvariant();
        Feel? f =
            t.StartsWith("couldn't") || t.Contains("didn't") || t.Contains("not found") && !t.StartsWith("reopened") ? Feel.Oops :
            t.StartsWith("unpinned") ? Feel.Unpin : t.StartsWith("pinned") ? Feel.Pin :
            t.StartsWith("cleared") || t.StartsWith("history cleared") ? Feel.EatAll :
            t.StartsWith("removed") || t.StartsWith("deleted") || t.StartsWith("hidden") && !t.StartsWith("hidden projects") ? Feel.Eat :
            t.StartsWith("moved to") || t.StartsWith("added") || t.StartsWith("merged") ? Feel.Eat :
            t.StartsWith("muted") || t.StartsWith("back in") ? Feel.Hush :
            t.StartsWith("unmuted") ? Feel.On :
            t.StartsWith("done") || t.StartsWith("reopened") ? Feel.Done :
            t.StartsWith("renamed") || t.StartsWith("note saved") || t.StartsWith("back to work") || t.StartsWith("hidden projects are back") ? Feel.Pick :
            t.StartsWith("copied") ? Feel.Copy : null;
        if (f is { } feel) FeelIt(feel);
    }

    /// <summary>The tab's quiet count beside its title, and its one action on the right.</summary>
    void WorkHead(string count, UIElement? right = null)
    {
        if (_workCount != null) _workCount.Text = Cap(Loc.T(count));
        if (_workHeadRight != null) _workHeadRight.Content = right;
    }

    /// <summary>An empty place, said by Pixo: its face, a title, a line.</summary>
    Border WorkEmpty(Controls.NotchFace.Emote? feel, string title, string line, Controls.NotchFace.Mood mood = Controls.NotchFace.Mood.Idle)
    {
        var row = new Grid();
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        if (_settings.NotchFace)
        {
            var face = new Controls.NotchFace(24) { Neon = _cyber, Accent = PalAccent(), Eco = Eco, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 12, 0) };
            face.SetOutfit(FaceOutfitNow(), animate: false);
            face.SetMood(mood);
            if (feel is { } e) face.Loaded += (_, _) => After(250, () => { if (face.IsVisible) face.Play(e, 1.6); });
            row.Children.Add(face);
        }
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        words.Children.Add(WorkText(Cap(title), 13, _cyber ? CyYellow : Colors.White, bold: true));
        words.Children.Add(WorkText(line, 11.5, A(TextTone, 0xC4)).Also(t => t.Margin = new Thickness(0, 2, 0, 0)));
        Grid.SetColumn(words, 1);
        row.Children.Add(words);
        return WorkCard(row.Also(g => g.Margin = new Thickness(2, 8, 2, 8)));
    }

    // A notification archive can hold hundreds of rows. Build the first two
    // screens synchronously and append a small block as the user approaches it.
    double _workRestoreY;
    Action? _workMore;
    void WorkRows<T>(Panel host, IReadOnlyList<T> source, Func<T, UIElement> make)
    {
        int next = 0;
        void Append(int count)
        {
            int end = Math.Min(next + count, source.Count);
            for (; next < end; next++) host.Children.Add(make(source[next]));
            if (next == source.Count) _workMore = null;
        }
        _workMore = () => Append(8);
        Append(10 + (int)(_workRestoreY / 38));
    }

    void RenderWorkTab(bool animate)
    {
        if (_workBody == null) return;
        for (int i = 0; i < _workTabs.Count; i++)
        {
            var (hit, label, _) = _workTabs[i];
            bool on = WorkOrder[i] == _workTab;
            var tone = Frozen(on ? (_cyber ? CyYellow : Colors.White) : A(_cyber ? CyCyan : Colors.White, (byte)(_cyber ? 0x90 : 0xAD)));
            label.Foreground = tone;
            if (i < _workGlyphs.Count) _workGlyphs[i].Foreground = tone;
            hit.Background = Brushes.Transparent;
        }
        // Move the rail highlight without resizing the tab strip.
        double pillTo = WorkPos(_workTab) * (RailTile + RailGap);
        if (!animate || ReduceMotion || _workPill == null)
        {
            // a glide that ran before still holds the pill where it ended: let it go, or the pill stays on the old tab
            _workPillAt.BeginAnimation(TranslateTransform.YProperty, null);
            _workPillAt.Y = pillTo;
        }
        else
        {
            _workPillAt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(pillTo, TimeSpan.FromMilliseconds(250))
                { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }
        if (_workCount != null) _workCount.Text = "";
        if (_workHeadRight != null) _workHeadRight.Content = null;
        if (_workTitle != null)
        {
            string[] titles = { "Now", "Projects", "Notifs & alerts", "Chats" };
            _workTitle.Text = _cyber ? Loc.T(titles[_workTab]).ToUpperInvariant() + " //" : Loc.T(titles[_workTab]);
        }
        int waiting = NotifHistory.Waiting().Count;
        if (_inboxBadge?.Parent is Border b) { _inboxBadge.Text = waiting.ToString(); b.Visibility = waiting > 0 ? Visibility.Visible : Visibility.Collapsed; }
        UpdateChatsBadge();

        // the same tab drawn again after a click (pin, open, done…): it stays where you had scrolled it, and its cards
        // don't fade in again; a new tab starts at the top, with its slide-in
        double keepY = !animate && _workBody.Children.Count > 0 && _workBody.Children[0] is ScrollViewer was ? was.VerticalOffset : 0;
        _workMore = null;
        _workRestoreY = keepY;
        _workCalm = !animate;
        _workDraft = null; // the boxes are drawn anew, empty
        _workBody.Children.Clear();
        var content = _workTab switch { 0 => BuildNowTab(), 1 => BuildProjectsTab(), ChatsTab => BuildChatsTab(), _ => BuildNotifsTab() };
        if (content is FrameworkElement cfe) cfe.Margin = new Thickness(cfe.Margin.Left, cfe.Margin.Top, cfe.Margin.Right, cfe.Margin.Bottom + 18); // the last row clears the Home button under it
        var scroll = new ScrollViewer { Content = content, VerticalScrollBarVisibility = _cyber ? ScrollBarVisibility.Hidden : ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, PanningMode = PanningMode.VerticalOnly };
        if (_workMore != null)
        {
            scroll.ScrollChanged += (_, e) =>
            {
                if (ReferenceEquals(scroll.Parent, _workBody) && ReferenceEquals(e.OriginalSource, scroll) &&
                    scroll.ScrollableHeight - scroll.VerticalOffset < 160) _workMore?.Invoke();
            };
        }
        _workBody.Children.Add(scroll);
        if (keepY > 0) scroll.ScrollToVerticalOffset(keepY); // (the scroll viewer applies it once it's laid out)
        if (animate && !Eco)
        {
            if (_cyber) GlitchIn(scroll);
            else
            {
                var rise = new TranslateTransform(0, 6);
                scroll.RenderTransform = rise;
                rise.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(5, 0, TimeSpan.FromMilliseconds(170)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
                scroll.BeginAnimation(OpacityProperty, new DoubleAnimation(0.55, 1, TimeSpan.FromMilliseconds(135)) { FillBehavior = FillBehavior.Stop });
            }
        }
    }

    // ───────────────────────────── shared pieces ─────────────────────────────

    /// <summary>A card in the page's look: neon cut corner and a lit edge, or a quiet surface.</summary>
    Border WorkCard(UIElement child, bool hot = false, Thickness? margin = null)
    {
        var acc = WorkAcc;
        var idle = _cyber ? A(hot ? CyYellow : CyCyan, hot ? (byte)0x90 : (byte)0x55) : A(TextTone, 0x18);
        var lit = _cyber ? (hot ? CyYellow : A(CyCyan, 0x90)) : hot ? A(Lighten(acc, 0.3), 0x90) : Color.FromArgb(0x34, 0xFF, 0xFF, 0xFF);
        var edge = new SolidColorBrush(idle);
        var card = new Border
        {
            Child = child, Padding = new Thickness(10, 8, 10, 8), Margin = margin ?? new Thickness(0, 0, 0, 6),
            Background = _cyber ? Frozen(Color.FromArgb(0xC8, 0x04, 0x0C, 0x12)) : Frozen(A(TextTone, hot ? (byte)0x12 : (byte)0x0D)),
            BorderBrush = edge, BorderThickness = _cyber ? new Thickness(hot ? 2 : 1, 1, 1, 1) : new Thickness(1), CornerRadius = new CornerRadius(_cyber ? 0 : 13),
        };
        if (!_cyber)
        {
            card.Background = SurfaceFill(hot ? (byte)0x32 : (byte)0x17);
            card.CornerRadius = SurfaceRadius(12);
            if (hot) edge.Color = idle = A(SectionTint, 0x66);
        }
        card.MouseEnter += (_, _) => edge.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(lit, TimeSpan.FromMilliseconds(Eco ? 1 : 160)));
        card.MouseLeave += (_, _) => edge.BeginAnimation(SolidColorBrush.ColorProperty, new ColorAnimation(idle, TimeSpan.FromMilliseconds(Eco ? 1 : 260)));
        if (_cyber) NeonCorner(card, 8, 0);
        return card;
    }

    /// <summary>A small badge for what something is (DOC, XLS, PDF, WEB, CODE).</summary>
    FrameworkElement KindBadge(string kind, bool large = false)
    {
        var (text, color) = kind switch
        {
            "doc" => ("DOC", Color.FromRgb(0x5B, 0x9B, 0xFF)),
            "sheet" => ("XLS", Color.FromRgb(0x4C, 0xC3, 0x7A)),
            "slides" => ("PPT", Color.FromRgb(0xFF, 0x8A, 0x4C)),
            "pdf" => ("PDF", Color.FromRgb(0xFF, 0x5A, 0x5F)),
            "code" => ("CODE", Color.FromRgb(0xC7, 0x8B, 0xFF)),
            "tab" => ("WEB", _cyber ? CyCyan : Color.FromRgb(0x6F, 0xD6, 0xFF)),
            _ => ("APP", Color.FromRgb(0xB0, 0xB0, 0xB8)),
        };
        if (_cyber) color = kind == "tab" ? CyCyan : kind == "pdf" ? CyRed : kind == "doc" ? CyYellow : color;
        else
        {
            color = MinimalMapIf(color);
            text = text == "WEB" ? "Web" : text == "APP" ? "App" : text == "CODE" ? "Code" : text;
        }
        if (large)
        {
            var sheet = new Grid { Width = 31, Height = 34, VerticalAlignment = VerticalAlignment.Center };
            sheet.Children.Add(new Path
            {
                Data = Geometry.Parse("M7,1 H20 L29,10 V30 Q29,33 26,33 H7 Q4,33 4,30 V4 Q4,1 7,1 Z"),
                Stroke = Frozen(A(color, 0xBE)), Fill = Frozen(A(color, 0x26)), StrokeLineJoin = PenLineJoin.Round,
            });
            sheet.Children.Add(new Path { Data = Geometry.Parse("M20,1 V8 Q20,10 22,10 H29 Z"), Fill = Frozen(A(color, 0xB0)) });
            sheet.Children.Add(new Border
            {
                Background = Frozen(color), CornerRadius = new CornerRadius(_cyber ? 0 : 3), VerticalAlignment = VerticalAlignment.Bottom,
                Margin = new Thickness(0, 0, 3, 5), Height = 13, Padding = new Thickness(2, 0, 2, 1),
                Child = new Viewbox { StretchDirection = StretchDirection.DownOnly, Child = WorkText(text, 9, Luma(color) > 0.45 ? Colors.Black : Colors.White, bold: true, wrap: false) },
            });
            return sheet;
        }
        return new Border
        {
            Child = new TextBlock { Text = text, FontSize = _cyber ? 7.5 : 10, FontWeight = _cyber ? FontWeights.Bold : FontWeights.SemiBold, Foreground = Frozen(color), FontFamily = ThemeText },
            BorderBrush = Frozen(A(color, _cyber ? (byte)0x90 : (byte)0x40)), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(_cyber ? 0 : 4), Padding = new Thickness(4, 0, 4, 1),
            VerticalAlignment = VerticalAlignment.Center, Background = Frozen(A(color, _cyber ? (byte)0x18 : (byte)0x10)),
        };
    }

    /// <summary>A small action ("Summarize") or a neon tag.</summary>
    Border WorkChip(string label, Action act, string? tip = null, bool strong = false)
    {
        var acc = WorkAcc;
        var text = new TextBlock { Text = Cap(label), MaxWidth = 234, TextTrimming = TextTrimming.CharacterEllipsis, FontSize = 11, FontFamily = WorkFont, VerticalAlignment = VerticalAlignment.Center, Foreground = Frozen(strong ? (_cyber || Luma(acc) > 0.5 ? Colors.Black : Colors.White) : _cyber ? Lighten(acc, 0.3) : Color.FromArgb(0xE0, 0xFF, 0xFF, 0xFF)), FontWeight = FontWeights.SemiBold };
        var restEdge = _cyber ? A(acc, 0x55) : A(SectionTint, 0x35);
        var restFill = _cyber ? A(acc, 0x16) : A(SectionTint, 0x15);
        var chip = new Border
        {
            Child = text, Padding = new Thickness(10, 3, 10, 4), Margin = new Thickness(0, 0, 4, 4), Cursor = Cursors.Hand, CornerRadius = SurfaceRadius(10), ToolTip = tip, MinHeight = 23,
            Background = strong ? (_cyber ? Frozen(CyYellow) : Frozen(new LinearGradientBrush(Lighten(acc, 0.12), acc, 90))) : Frozen(restFill),
            BorderBrush = Frozen(strong ? A(Lighten(acc, 0.35), _cyber ? (byte)0 : (byte)0x70) : restEdge), BorderThickness = new Thickness(1),
        };
        if (!_cyber && strong) { Own(chip); Own(text); }
        chip.MouseEnter += (_, _) => { if (!strong) { chip.BorderBrush = Frozen(_cyber ? CyYellow : A(Lighten(acc, 0.3), 0xC0)); chip.Background = Frozen(A(acc, 0x26)); } };
        chip.MouseLeave += (_, _) => { if (!strong) { chip.BorderBrush = Frozen(restEdge); chip.Background = Frozen(restFill); } };
        chip.PreviewMouseLeftButtonDown += (_, e) => { _maybeSwipe = false; };
        chip.MouseLeftButtonUp += (_, e) => { e.Handled = true; try { act(); } catch { WorkSay("Couldn't do that"); } };
        return chip;
    }

    TextBlock WorkText(string text, double size = 11, Color? color = null, bool bold = false, bool wrap = true) => new()
    {
        Text = text, FontSize = size, FontFamily = WorkFont, Foreground = Frozen(color ?? TextTone), FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal,
        TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis,
    };

    static string Spent(int seconds) => seconds >= 3600 ? $"{seconds / 3600} h {seconds % 3600 / 60:00}" : seconds >= 60 ? $"{seconds / 60} min" : "<1 min";

    /// <summary>A time the way the notch's clock writes it (2:13 PM or 14:13, as Windows is set).</summary>
    static string ClockHm(DateTime at) => at.ToShortTimeString();

    static string WorkAgo(DateTime at)
    {
        var d = DateTime.Now - at;
        return d.TotalMinutes < 1 ? Loc.T("now") : d.TotalMinutes < 60 ? string.Format(Loc.T("{0} min ago"), (int)d.TotalMinutes) : d.TotalHours < 24 && at.Date == DateTime.Today ? ClockHm(at) : at.Date == DateTime.Today.AddDays(-1) ? string.Format(Loc.T("yesterday {0}"), ClockHm(at)) : at.ToString("ddd d MMM", WxCulture);
    }

    // ───────────────────────────── typing on the page ─────────────────────────────

    /// <summary>The notch takes the keyboard for a box on the page (and gives it back after).</summary>
    void BeginWorkTyping(Control box)
    {
        if (!_workTyping)
        {
            var fg = GetForegroundWindow();
            _workTypingPrev = fg != _hwnd ? fg : IntPtr.Zero;
            _workTyping = true;
            UpdateTypeToSearch(false); // the keys go to the box, never to a new search
            SetActivatable(true);
            TakeForeground();
            Activate();
        }
        box.Focus();
        Keyboard.Focus(box);
    }

    void EndWorkTyping(bool giveBack)
    {
        if (!_workTyping) return;
        _workTyping = false;
        if (!_launcherOpen) SetActivatable(false);
        if (giveBack && _workTypingPrev != IntPtr.Zero && IsWindow(_workTypingPrev)) SetForegroundWindow(_workTypingPrev);
        _workTypingPrev = IntPtr.Zero;
    }

    /// <summary>A one-line box to type in (a question, a name, a note): Enter sends, Esc leaves.</summary>
    TextBox WorkBox(string hint, Action<string> done, string start = "", Action? escaped = null)
    {
        var acc = WorkAcc;
        var box = new TextBox
        {
            Text = start, FontSize = 11.5, FontFamily = WorkFont, Foreground = Frozen(TextTone), CaretBrush = Frozen(_cyber ? CyYellow : Colors.White), Background = Frozen(_cyber ? Color.FromArgb(0x90, 0x00, 0x00, 0x00) : Color.FromArgb(0x30, 0x00, 0x00, 0x00)),
            BorderBrush = Frozen(A(acc, 0x60)), BorderThickness = new Thickness(_cyber ? 0 : 1, _cyber ? 0 : 1, _cyber ? 0 : 1, 1), Padding = new Thickness(9, 5, 9, 6), FocusVisualStyle = null, Tag = hint,
            SelectionBrush = Frozen(acc),
        };
        // rounded like the cards around it (Neon keeps its underline)
        if (!_cyber) box.Resources.Add(typeof(Border), new Style(typeof(Border)) { Setters = { new Setter(Border.CornerRadiusProperty, new CornerRadius(8)) } });
        if (!_cyber)
        {
            box.Background = Frozen(Color.FromArgb(0x52, 0, 0, 0));
            box.BorderBrush = Frozen(A(TextTone, 0x35));
            box.GotKeyboardFocus += (_, _) => box.BorderBrush = Frozen(A(SectionTint, 0xCB));
            box.LostKeyboardFocus += (_, _) => box.BorderBrush = Frozen(A(TextTone, 0x35));
        }
        var ghost = new TextBlock { Text = hint, TextTrimming = TextTrimming.CharacterEllipsis, FontSize = 11.5, FontFamily = WorkFont, Foreground = Frozen(A(TextTone, _page == WorkPage ? (byte)0xAA : (byte)0x70)), IsHitTestVisible = false, Margin = new Thickness(11, 6, 9, 0) };
        box.PreviewMouseLeftButtonDown += (_, _) => { _maybeSwipe = false; BeginWorkTyping(box); };
        box.TextChanged += (_, _) =>
        {
            ghost.Visibility = box.Text.Length > 0 ? Visibility.Collapsed : Visibility.Visible;
            // something typed (not just what it started with) holds the page still until it's sent or cleared
            if (box.Text.Trim().Length > 0 && box.Text != start) _workDraft = box;
            else if (ReferenceEquals(_workDraft, box)) _workDraft = null;
        };
        void Submit()
        {
            string t = box.Text.Trim();
            if (t.Length == 0) return;
            EndWorkTyping(giveBack: true);
            done(t);
        }
        box.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter) { e.Handled = true; if (!e.IsRepeat) Submit(); }
            else if (e.Key == Key.Escape) { e.Handled = true; EndWorkTyping(giveBack: true); escaped?.Invoke(); }
        };
        var send = Keycaps(TextTone, "Enter").Also(k => { k.HorizontalAlignment = HorizontalAlignment.Right; k.Margin = new Thickness(0, 0, 8, 0); });
        send.IsHitTestVisible = true;
        send.Cursor = Cursors.Hand;
        send.Background = Brushes.Transparent;
        send.MouseLeftButtonDown += (_, e) => { e.Handled = true; _maybeSwipe = false; send.CaptureMouse(); };
        send.MouseLeftButtonUp += (_, e) =>
        {
            if (!send.IsMouseCaptured) return;
            e.Handled = true;
            send.ReleaseMouseCapture();
            if (send.IsMouseOver) Submit();
        };
        box.TextChanged += (_, _) => send.Visibility = box.Text.Trim().Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        send.Visibility = box.Text.Trim().Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        box.Loaded += (_, _) =>
        {
            if (box.Parent is not Grid g || g.Children.Contains(ghost)) return;
            g.Children.Add(ghost);
            g.Children.Add(send);
            ghost.Visibility = box.Text.Length > 0 ? Visibility.Collapsed : Visibility.Visible;
            box.Padding = new Thickness(9, 5, 56, 6); // (the text stops before the keycap)
        };
        return box;
    }

    /// <summary>A shortcut as small keycaps, the Tools page's look ("Alt", "Space" → two caps), in the page's ink.</summary>
    StackPanel Keycaps(Color ink, params string[] keys)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, IsHitTestVisible = false };
        var style = (Style)FindResource("Keycap");
        foreach (var k in keys)
            row.Children.Add(new Border
            {
                Style = style, BorderBrush = Frozen(A(ink, 0x24)), Background = Frozen(A(ink, 0x0D)),
                Child = new TextBlock { Text = k, FontSize = 9, Foreground = Frozen(A(ink, 0xB3)), VerticalAlignment = VerticalAlignment.Center },
            });
        return row;
    }

    Grid BoxHost(TextBox box) { var g = new Grid(); g.Children.Add(box); return g; }

    /// <summary>Something typed in a box on this tab, not sent yet (a redraw would lose it).</summary>
    bool WorkDrafting() => _workDraft != null && _workBody != null && _workDraft.IsDescendantOf(_workBody);

    // ───────────────────────────── the AI, on a card ─────────────────────────────

    /// <summary>
    /// A question answered right on the card (streamed in), from the text it's about. The answer stays there, and
    /// goes to the chat with one click to carry on.
    /// </summary>
    /// <summary>An answer on a card: what was asked, the answer, and Copy · Continue in chat · Clear.</summary>
    Border AnswerBlock(string asked, string md, Action? cleared, bool live = false)
    {
        var acc = WorkAcc;
        var inner = new StackPanel();
        var head = new Grid { Margin = new Thickness(0, 0, 0, 4) };
        head.Children.Add(WorkText((_cyber ? "> " : "") + (asked.Length > 70 ? asked[..70] + "…" : asked), 11, _cyber ? CyYellow : Lighten(acc, 0.35), bold: true, wrap: false).Also(t => t.Margin = new Thickness(0, 0, 22, 0)));
        var x = new TextBlock { Text = "", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 9, Foreground = Frozen(A(TextTone, 0x80)), Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, ToolTip = "Clear this answer", Padding = new Thickness(4, 2, 2, 2), Background = Brushes.Transparent };
        head.Children.Add(x);
        inner.Children.Add(head);
        var box = MessageBox();
        box.FontSize = 11.5;
        if (md.Length > 0) RenderMarkdown(box, md);
        box.Tag = "body";
        inner.Children.Add(box);
        var block = new Border
        {
            Child = inner, Tag = "answer", Margin = new Thickness(0, 6, 0, 0), Padding = new Thickness(8, 5, 8, 6), CornerRadius = new CornerRadius(_cyber ? 0 : 8),
            Background = Frozen(_cyber ? Color.FromArgb(0x80, 0x00, 0x00, 0x00) : Color.FromArgb(0x22, 0x00, 0x00, 0x00)),
            BorderBrush = Frozen(A(acc, _cyber ? (byte)0x60 : (byte)0x30)), BorderThickness = new Thickness(_cyber ? 2 : 1, _cyber ? 0 : 1, _cyber ? 0 : 1, _cyber ? 0 : 1),
        };
        // only the answer still being written stops its question: clearing an old one leaves another card's question running
        var mine = live ? _workAsk : null;
        void Clear()
        {
            if (mine != null) { block.Tag = "cleared"; mine.Cancel(); }
            cleared?.Invoke();
            if (block.Parent is Panel p) p.Children.Remove(block);
        }
        x.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        x.MouseLeftButtonUp += (_, e) => { e.Handled = true; Clear(); };
        if (!live && md.Length > 0) inner.Children.Add(AnswerButtons(asked, md, Clear));
        return block;
    }

    FrameworkElement AnswerButtons(string asked, string md, Action clear) =>
        SmallButtons(("Copy", () => { CopyText(md, "Copied"); WorkSay("Copied"); }),
            ("Continue in chat", () => ContinueInChat(asked, md)),
            ("Clear", clear));

    async void AskOnCard(StackPanel host, string asked, string question, Func<CancellationToken, Task<string>> context, Action<string>? keep = null, Action? cleared = null)
    {
        _workAsk?.Cancel();
        var cts = _workAsk = new CancellationTokenSource();
        cts.CancelAfter(TimeSpan.FromSeconds(45)); // never a card that thinks forever
        foreach (var old in host.Children.OfType<FrameworkElement>().Where(c => Equals(c.Tag, "answer")).ToList()) host.Children.Remove(old);
        var wrapBorder = AnswerBlock(asked, "", cleared, live: true);
        var inner = (StackPanel)wrapBorder.Child;
        var box = (System.Windows.Controls.RichTextBox)inner.Children.OfType<FrameworkElement>().First(c => Equals(c.Tag, "body"));
        var thinking = WorkText(_cyber ? "PROCESSING…" : "Thinking…", 11, A(WorkAcc, 0xC0));
        thinking.FontStyle = FontStyles.Normal;
        inner.Children.Insert(1, thinking);
        var wrap = inner;
        host.Children.Add(wrapBorder);
        FollowWork(wrapBorder);
        if (!Eco) thinking.BeginAnimation(OpacityProperty, Capped(new DoubleAnimation(0.45, 1, TimeSpan.FromMilliseconds(600)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever }, 20));

        string answer;
        _workAskRunning = true;
        _workFace?.SetMood(Controls.NotchFace.Mood.Thinking);
        try
        {
            PrepareAi();
            if (!OpenRouter.HasKey || OpenRouter.LoadKey() is not { } key) answer = "Connect the AI first: open the chat (Alt+Space, then Tab) and add a free key.";
            else
            {
                string ctx = await context(cts.Token);
                var msgs = new JsonArray
                {
                    new JsonObject { ["role"] = "system", ["content"] = $"You help the user with what they're working on, answering in a small panel. The question is about the thing described below (a document, a page, a message…), never about this panel or the app it's in; if its text couldn't be read, answer from what you know about it by its name and say so in a few words. Today is {DateTime.Now:dddd d MMMM yyyy}. {SoundHuman} Be useful and short: a few lines or a short list, no preamble. {ChartRule}\n\nWHAT IT'S ABOUT:\n{(ctx.Length > 24000 ? ctx[..24000] + "\n…(cut)" : ctx)}" },
                    new JsonObject { ["role"] = "user", ["content"] = question },
                };
                var live = new StringBuilder();
                var tick = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(140) };
                tick.Tick += (_, _) => { string s; lock (live) s = live.ToString(); if (s.Length > 0) { thinking.Visibility = Visibility.Collapsed; RenderMarkdown(box, s, streaming: true); } };
                tick.Start();
                try
                {
                    OpenRouter.ChatRequest.Value = false; // its own instructions, whoever answers (Google or Groq)
                    var turn = await OpenRouter.Stream(key, ChatModel, msgs, null, d => { lock (live) live.Append(d); }, null, cts.Token, 0.4, "low");
                    answer = turn.Error is { Length: > 0 } err && turn.Text.Trim().Length == 0 ? "Couldn't answer: " + err : turn.Text.Trim();
                }
                finally { tick.Stop(); }
            }
        }
        catch (OperationCanceledException)
        {
            _workAskRunning = false;
            if (_workAsk != cts) return; // another question took over
            answer = "No answer in time (the AI service may be busy). Try again in a moment.";
        }
        catch (Exception ex) { answer = "Couldn't answer: " + ex.Message; }
        _workAskRunning = false;
        if (_workAsk != cts) return; // another question took over this card
        _workFace?.SetMood(Controls.NotchFace.Mood.Idle);
        if (Equals(wrapBorder.Tag, "cleared")) return; // you cleared it while it was written: nothing comes back, nothing is kept
        bool failed = answer.StartsWith("Couldn't") || answer.StartsWith("No answer") || answer.StartsWith("Connect the AI");
        _workFace?.Play(failed ? Controls.NotchFace.Emote.Sad : Controls.NotchFace.Emote.Proud, 1.3);
        FeelSound(failed ? Sfx.Cue.Oops : Sfx.Cue.Done);
        thinking.BeginAnimation(OpacityProperty, null);
        thinking.Visibility = Visibility.Collapsed;
        RenderMarkdown(box, answer);
        keep?.Invoke(answer);
        wrap.Children.Add(AnswerButtons(asked, answer, () => { cleared?.Invoke(); if (wrapBorder.Parent is Panel p) p.Children.Remove(wrapBorder); }));
        FollowWork(wrapBorder);
    }

    /// <summary>The page scrolls to show something that just appeared on it (an answer, a menu).</summary>
    void FollowWork(FrameworkElement el) => Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { try { el.BringIntoView(); } catch { } });

    /// <summary>The AI engine set up (the service you picked, its models, a warm connection): the chat, and the Work page's cards.</summary>
    void PrepareAi()
    {
        OpenRouter.Warm(); // the first answer doesn't wait for the handshake
        OpenRouter.CompactSystem ??= CompactSystemPrompt; // Groq's short instructions
        WebTools.Rank ??= url => TrustOf(url, _chatLastUser); // research reads the trusted pages first
        OpenRouter.Choose(_settings.AiProvider);
        _ = OpenRouter.IsGemini ? OpenRouter.GeminiModels() : (Task)OpenRouter.Models();
    }

    /// <summary>
    /// The chat, opened on a new conversation that already holds this question and its answer: you just go on talking
    /// (nothing is pasted, nothing is sent until you write).
    /// </summary>
    void ContinueInChat(string asked, string answer)
    {
        EndWorkTyping(giveBack: false);
        OpenLauncher(null);
        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () =>
        {
            var s = NewSession();
            s.Title = TitleOf(asked);
            s.Messages.Add(new JsonObject { ["role"] = "user", ["content"] = asked, ["shown"] = asked, ["at"] = DateTime.Now.ToString("o") });
            s.Messages.Add(new JsonObject { ["role"] = "assistant", ["content"] = answer });
            s.Updated = DateTime.Now;
            StartSession(s);
            _session = s;
            EnterChat(null, resume: true);
        });
    }

    /// <summary>The AI chat, opened on a question (it answers there, with its tools).</summary>
    void OpenChatWith(string text)
    {
        EndWorkTyping(giveBack: false);
        OpenLauncher(null);
        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => EnterChat(text));
    }

    // ───────────────────────────── Now ─────────────────────────────

    /// <summary>What Now is about: the thing, and whether it's the window in front or what you worked on just before.</summary>
    sealed record NowSubject(string Kind, string Name, string Key, string App, IntPtr Hwnd, bool InFront, WorkLog.Item? Item, string FrontApp);

    /// <summary>
    /// What you're working on: the document, PDF, code or page in front; any browser page in front (a video too); and
    /// when a chat, the AI, music or another app is in front, the last thing you worked on (within 3 hours), so its
    /// buttons are still one click away. Null when there's nothing at all.
    /// </summary>
    NowSubject? PickNow()
    {
        var hwnd = BehindNotch();
        string app = "", title = "", exe = "";
        if (hwnd != IntPtr.Zero)
        {
            GetWindowThreadProcessId(hwnd, out uint pid);
            exe = Interop.Native.ProcessPathById(pid) ?? "";
            app = AppNameSoon(pid);
            if (app.Length == 0) app = System.IO.Path.GetFileNameWithoutExtension(exe);
            title = Interop.Native.WindowTitle(hwnd);
        }
        if (hwnd != IntPtr.Zero && WorkLog.Parse(exe, title) is { } w)
            return new NowSubject(w.Kind, w.Name, w.Key, app, hwnd, true, WorkLog.ItemOf(w.Key), app);
        if (hwnd != IntPtr.Zero && WorkLog.TabTitle(exe, title) is { } page)
            return new NowSubject("tab", page, "tab:" + page.ToLowerInvariant(), app, hwnd, true, null, app);
        var last = WorkLog.Recent(1).FirstOrDefault(i => DateTime.Now - i.Last < TimeSpan.FromHours(3));
        if (last != null) return new NowSubject(last.Kind, last.Name, last.Key, last.App, IntPtr.Zero, false, last, app);
        if (hwnd != IntPtr.Zero) return new NowSubject("app", title.Length > 0 ? title : app, "app:" + app + "|" + title, app, hwnd, true, null, app);
        return null;
    }

    static readonly Dictionary<string, (string Label, string Prompt)[]> NowActions = new()
    {
        ["doc"] = new[] { ("Summarize", "Summarize this document in a few short points."), ("Check writing", "Check this document's spelling, grammar and clarity: list the fixes worth making (quote, then the fix)."), ("What's next", "What's missing or worth improving in this document? Short, concrete steps.") },
        ["sheet"] = new[] { ("Explain", "Explain what this spreadsheet shows, and the key numbers."), ("Chart it", "Make a chart of the main numbers in this spreadsheet."), ("Find issues", "Look for mistakes or odd values in this spreadsheet.") },
        ["slides"] = new[] { ("Summarize", "Summarize this presentation slide by slide, one line each."), ("Improve", "How could this presentation be clearer? Concrete fixes.") },
        ["pdf"] = new[] { ("Summarize", "Summarize this PDF in a few short points."), ("Key numbers", "List the key numbers, dates and names in this PDF."), ("Explain simply", "Explain this PDF simply, as to a friend.") },
        ["tab"] = new[] { ("Key points", "Give the key points of this page."), ("Translate", "Translate the main text of this page to English (to French if it's already English), short."), ("Is it reliable?", "Is this page a reliable source? Who's behind it, and anything to double-check.") },
        ["code"] = new[] { ("Explain", "Explain what this code does, simply."), ("Find bugs", "Look for bugs or risky spots in this code, with the fix for each.") },
        ["app"] = new[] { ("What's this?", "Explain what's on this window and what I can do here.") },
    };

    UIElement BuildNowTab()
    {
        var stack = new StackPanel();
        var subject = PickNow();
        if (subject == null || subject.Name.Length == 0)
        {
            _nowShownKey = null;
            stack.Children.Add(WorkEmpty(null, Loc.T("Nothing open right now"), Loc.T("Open a document, a PDF or a page: it shows up here, with what's worth doing with it.")));
            stack.Children.Add(RecentStrip());
            return stack;
        }
        string kind = subject.Kind, name = subject.Name, app = subject.App;
        WorkHead(subject.InFront ? "live" : "last worked on");
        var item = subject.Item;
        var project = item != null ? WorkLog.Projects().FirstOrDefault(p => p.Items.Any(i => i.Key == item.Key)) : null;

        var body = new StackPanel();
        // what it is: kind, name, app · time today · its project
        var top = new Grid();
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        top.ColumnDefinitions.Add(new ColumnDefinition());
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var badge = KindBadge(kind, large: true);
        top.Children.Add(badge);
        var identity = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(9, 0, 6, 0) };
        var nameText = WorkText(name, 14, _cyber ? CyYellow : Colors.White, bold: true, wrap: false);
        nameText.ToolTip = name;
        identity.Children.Add(nameText);
        Grid.SetColumn(identity, 1);
        top.Children.Add(identity);
        // live: a dot that lights up (once, then holds still) while you're on it
        var live = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var dot = new Ellipse { Width = 6, Height = 6, Fill = Frozen(_cyber ? CyCyan : Color.FromRgb(0x4C, 0xD9, 0x64)), VerticalAlignment = VerticalAlignment.Center };
        if (!Eco) dot.BeginAnimation(OpacityProperty, Capped(new DoubleAnimation(0.35, 1, TimeSpan.FromMilliseconds(900)), 20));
        if (subject.InFront) live.Children.Add(dot); // not in front: what you worked on last, no live dot
        live.Children.Add(WorkText(Cap(subject.InFront ? (_cyber ? "LIVE" : Loc.T("Now")) : Loc.T("Last worked on")), 10, A(TextTone, 0xA0), wrap: false).Also(t => t.Margin = new Thickness(4, 0, 0, 0)));
        Grid.SetColumn(live, 2);
        top.Children.Add(live);
        body.Children.Add(top);

        var meta = new List<string> { kind == "app" && name == app ? Loc.T("The app in front") : app };
        if (item != null && item.Seconds > 0) meta.Add(string.Format(Loc.T("{0} on it"), Spent(item.Seconds)));
        if (!subject.InFront && item != null) meta.Add(WorkAgo(item.Last));
        var sub = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 1, 0, 0) };
        var detail = WorkText(string.Join(" · ", meta), 10.5, A(TextTone, 0xB8), wrap: false);
        sub.Children.Add(detail);
        if (project != null)
        {
            detail.MaxWidth = 112;
            detail.ToolTip = detail.Text;
            var link = WorkText("  ·  " + Cap("in " + project.Name), 10, WorkHot, wrap: false);
            link.Cursor = Cursors.Hand;
            link.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
            link.MouseLeftButtonUp += (_, e) => { e.Handled = true; ShowWorkTab(1); };
            link.MaxWidth = 110;
            link.ToolTip = project.Name;
            sub.Children.Add(link);
        }
        identity.Children.Add(sub);

        // what's worth doing with it, answered here
        var actions = NowActions.GetValueOrDefault(kind) ?? NowActions["app"];
        var acts = new WrapPanel { Margin = new Thickness(0, 8, 0, 1) };
        string ctxKey = subject.Key;
        _nowShownKey = ctxKey;
        Func<CancellationToken, Task<string>> context = ct => NowContext(subject, ct);
        // under the card: Recent, or (while an answer is there) one short line for it, so the answer has the room
        var recentHost = new ContentControl { Focusable = false };
        void ShowRecent(bool folded) => recentHost.Content = folded && !_recentOpen ? RecentFolded(() => { _recentOpen = true; ShowRecent(true); }) : RecentStrip();
        void Answered() => _recentOpen = false;
        void Cleared() { _nowAnswers.Remove(ctxKey); _recentOpen = false; ShowRecent(false); }
        void Ask(string asked, string prompt)
        {
            _recentOpen = false;
            ShowRecent(true);
            AskOnCard(body, asked, prompt, context, a => { _nowAnswers[ctxKey] = (asked, a, DateTime.Now); Answered(); }, Cleared);
        }
        foreach (var (label, prompt) in actions)
        {
            var chip = WorkChip(Loc.T(label), () => Ask(Loc.T(label), prompt), prompt);
            if (actions.Length == 3 && !_cyber)
            {
                // A balanced row at the default width. Longer translations can still wrap to a second row.
                chip.MinWidth = 103;
                if (chip.Child is TextBlock caption) caption.TextAlignment = TextAlignment.Center;
            }
            acts.Children.Add(chip);
        }
        body.Children.Add(acts);
        var ask = WorkBox(_cyber ? "ASK ABOUT IT…" : Loc.T("Ask anything about it…"), q => Ask(q, q));
        if (!_cyber)
        {
            ask.Background = Frozen(A(Colors.Black, 0x62));
            ask.BorderBrush = Frozen(A(TextTone, 0x34));
            ask.GotKeyboardFocus += (_, _) => ask.BorderBrush = Frozen(WorkHot);
            ask.LostKeyboardFocus += (_, _) => ask.BorderBrush = Frozen(A(TextTone, 0x34));
        }
        body.Children.Add(BoxHost(ask));
        // the last answer about it, still here (until you clear it)
        bool hasAnswer = _nowAnswers.TryGetValue(ctxKey, out var kept) && DateTime.Now - kept.At < TimeSpan.FromHours(6);
        if (hasAnswer) body.Children.Add(AnswerBlock(kept.Q, kept.Md, Cleared));
        stack.Children.Add(WorkCard(body, hot: true));
        ShowRecent(hasAnswer);
        stack.Children.Add(recentHost);
        return stack;
    }

    /// <summary>The text of what you're on: the file itself when it can be found, else what the window shows.</summary>
    async Task<string> NowContext(NowSubject s, CancellationToken ct)
    {
        // what it is, by name, always first: even when its text can't be read, the answer is about the right thing
        string kindName = s.Kind switch { "doc" => "a document", "sheet" => "a spreadsheet", "slides" => "a presentation", "pdf" => "a PDF", "code" => "a code file", "tab" => "a page in the browser", _ => "an app's window" };
        string about = $"THE USER IS ASKING ABOUT: “{s.Name}”, {kindName}, in {s.App}{(s.Item?.Url is { } u ? " (" + u + ")" : "")}.\n";
        return about + await NowText(s, ct);
    }

    async Task<string> NowText(NowSubject s, CancellationToken ct)
    {
        var item = s.Item;
        if (item != null && item.Kind is "doc" or "sheet" or "slides" or "pdf" && await Task.Run(() => FindItemFile(item)) is { } path)
        {
            string text = await Task.Run(() => ReadAnyText(path));
            if (!text.StartsWith("Error") && text.Trim().Length > 40) return $"{item.Name} ({path}):\n{text}";
        }
        if (s.InFront) return await ReadHere("page", ct);
        // not in front any more: a page is read from its address (found in the browser's history)
        if (item != null)
        {
            await FindUrls(new[] { item });
            if (item.Url != null)
                try { using var lim = CancellationTokenSource.CreateLinkedTokenSource(ct); lim.CancelAfter(8000); var (_, body) = await WebTools.Read(item.Url, 20000, lim.Token); if (!WebTools.Blocked(body)) return $"{item.Name} ({item.Url}):\n{body}"; } catch { }
        }
        return $"{s.Name} (only its name is known: it isn't open any more, and it couldn't be read. Answer from the name if you can, and say so).";
    }

    /// <summary>Under it: the last things you worked on, to jump back to.</summary>
    bool _recentOpen;

    /// <summary>Recent folded to one line ("Recent · 6 · Show") while an answer takes the room.</summary>
    UIElement RecentFolded(Action open)
    {
        int n = WorkLog.Recent(8).Count;
        var row = new Grid { Margin = new Thickness(2, 0, 0, 2) };
        row.Children.Add(WorkText(Cap(n > 0 ? string.Format(Loc.T("Recent · {0}"), n) : Loc.T("Recent")), 10, A(TextTone, 0x70), bold: true, wrap: false).Also(t => t.VerticalAlignment = VerticalAlignment.Center));
        if (n > 0) row.Children.Add(SmallButtons(("Show", open)).Also(b => b.Margin = new Thickness(0)));
        return row;
    }

    UIElement RecentStrip()
    {
        var recent = WorkLog.Recent(8);
        var panel = new StackPanel { Margin = new Thickness(0, 2, 0, 0) };
        // the line over it: what it is, and what you can do with it (clear, hide, pause noting)
        var head = new Grid { Margin = new Thickness(2, 0, 0, 4) };
        string what = _settings.WorkPaused ? Loc.T("Recent · paused") : _settings.WorkRecentHidden ? string.Format(Loc.T("Recent · {0} hidden"), recent.Count) : Loc.T("Recent");
        head.Children.Add(WorkText(Cap(what), 11.5, _settings.WorkPaused ? WorkHot : A(TextTone, 0xE0), bold: true, wrap: false).Also(t => t.VerticalAlignment = VerticalAlignment.Center));
        var tools = new List<(string, Action)>();
        if (!_settings.WorkRecentHidden && recent.Count > 0)
            tools.Add((_confirmDelete == "recent" ? "Sure? Clear" : "Clear", () =>
            {
                if (_confirmDelete != "recent") { AskToConfirm("recent"); return; }
                if (ConfirmTooSoon) return;
                _confirmDelete = null;
                WorkLog.ClearRecent();
                SaveWorkSoon();
                WorkSay("Recent cleared");
                RenderWorkTab(animate: false);
            }));
        if (recent.Count > 0 || _settings.WorkRecentHidden)
            tools.Add((_settings.WorkRecentHidden ? "Show" : "Hide", () => { _settings.WorkRecentHidden = !_settings.WorkRecentHidden; _settings.Save(); RenderWorkTab(animate: false); }));
        tools.Add((_settings.WorkPaused ? "Resume" : "Pause", () =>
        {
            _settings.WorkPaused = !_settings.WorkPaused;
            _settings.Save();
            WorkSay(_settings.WorkPaused ? "Paused: what you work on isn't noted" : "Noting what you work on again");
            RenderWorkTab(animate: false);
        }));
        head.Children.Add(SmallButtons(tools.ToArray()).Also(b => { b.Margin = new Thickness(0); ((FrameworkElement)b).ToolTip = "Clear restarts Recent (nothing is deleted). Hide folds it away. Pause stops noting what you work on."; }));
        panel.Children.Add(head);
        if (_settings.WorkRecentHidden) return panel;
        if (recent.Count == 0)
        {
            panel.Children.Add(WorkText(Loc.T(_settings.WorkPaused ? "Paused: documents, PDFs and pages you open aren't noted until you resume." : "The documents, PDFs and pages you work on show up here."), 11, A(TextTone, 0x80)).Also(t => t.Margin = new Thickness(2, 0, 0, 2)));
            return panel;
        }
        var row = new WrapPanel();
        foreach (var it in recent) row.Children.Add(ItemChip(it, null));
        panel.Children.Add(row);
        return panel;
    }

    // ───────────────────────────── finding things again ─────────────────────────────

    /// <summary>A document's real file (searched by name among the files on the PC), remembered once found.</summary>
    string? FindItemFile(WorkLog.Item it)
    {
        if (it.Path is { } known && System.IO.File.Exists(known)) return known;
        if (it.Kind is "tab" or "code" && it.Key.StartsWith("tab:")) return null;
        try
        {
            string name = it.Name;
            var hits = _fileIndex.Find(System.IO.Path.GetFileNameWithoutExtension(name), null, 30);
            var best = hits.Where(h => !h.Folder && (h.Name.Equals(name, StringComparison.OrdinalIgnoreCase)
                    || System.IO.Path.GetFileNameWithoutExtension(h.Name).Equals(System.IO.Path.GetFileNameWithoutExtension(name), StringComparison.OrdinalIgnoreCase)
                       && System.IO.Path.GetExtension(h.Name).StartsWith(System.IO.Path.GetExtension(name)[..Math.Min(4, System.IO.Path.GetExtension(name).Length)], StringComparison.OrdinalIgnoreCase)))
                .OrderByDescending(h => h.Modified).FirstOrDefault();
            if (best == null || !System.IO.File.Exists(best.Path)) return null;
            WorkLog.Located(it.Key, best.Path, null);
            return best.Path;
        }
        catch { return null; }
    }

    /// <summary>The addresses of tabs seen by their title (read from the browsers' history once, then remembered).</summary>
    async Task FindUrls(IEnumerable<WorkLog.Item> items)
    {
        var tabs = items.Where(i => i.Url == null && (i.Kind == "tab" || i.Key.StartsWith("gdoc:") || i.Key.StartsWith("pdf:") && i.Path == null)).ToList();
        if (tabs.Count == 0) return;
        var titles = tabs.SelectMany(t => new[] { t.Name, t.Name + " - Google Docs", t.Name + " - Google Sheets", t.Name + " - Google Slides" }).ToList();
        var found = await Task.Run(() => BrowserHistory.UrlsFor(titles));
        foreach (var t in tabs)
            foreach (var title in new[] { t.Name, t.Name + " - Google Docs", t.Name + " - Google Sheets", t.Name + " - Google Slides" })
                if (found.TryGetValue(title, out var url)) { t.Url = url; WorkLog.Located(t.Key, null, url); break; }
    }

    async Task<bool> OpenItem(WorkLog.Item it)
    {
        if (await Task.Run(() => FindItemFile(it)) is { } path) { OpenLink(path); return true; }
        await FindUrls(new[] { it });
        if (it.Url != null) { OpenLink(it.Url); return true; }
        return false;
    }

    /// <summary>A file or tab of a project: click opens it, drag moves it to another project, right-click takes it out.</summary>
    Border ItemChip(WorkLog.Item it, WorkLog.Project? project)
    {
        string name = it.Name.Length > 30 ? it.Name[..28] + "…" : it.Name;
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        row.Children.Add(KindBadge(it.Kind));
        row.Children.Add(WorkText(name, 11, A(TextTone, 0xE0), wrap: false).Also(t => t.Margin = new Thickness(4, 0, 0, 0)));
        var x = IconButton("\uE711", project != null ? "Take it out of " + project.Name : "Forget it (out of Recent)", () =>
        {
            if (project != null) { WorkLog.Remove(it.Key, WorkLog.Keep(project)); WorkSay("Taken out of " + project.Name); }
            else { WorkLog.ForgetItem(it.Key); WorkSay("Forgotten: " + name); }
            SaveWorkSoon();
            RenderWorkTab(animate: false);
        }, 7.5);
        x.Margin = new Thickness(3, 0, -4, 0);
        x.Visibility = Visibility.Hidden;
        row.Children.Add(x);
        var chip = new Border
        {
            Child = row, Padding = new Thickness(5, 2, 8, 3), Margin = new Thickness(0, 0, 4, 4), Cursor = Cursors.Hand, CornerRadius = new CornerRadius(_cyber ? 0 : 7),
            Background = Frozen(_cyber ? Color.FromArgb(0x60, 0x00, 0x00, 0x00) : A(TextTone, 0x0D)), BorderBrush = Frozen(A(WorkAcc, 0x30)), BorderThickness = new Thickness(1),
            ToolTip = $"{it.Name} · {WorkAgo(it.Last)}", // short: the × and a click say the rest
        };
        chip.MouseEnter += (_, _) => { chip.BorderBrush = Frozen(_cyber ? CyYellow : WorkAcc); x.Visibility = Visibility.Visible; };
        chip.MouseLeave += (_, _) => { chip.BorderBrush = Frozen(A(WorkAcc, 0x30)); x.Visibility = Visibility.Hidden; };
        Point down = default;
        bool pressed = false;
        chip.PreviewMouseLeftButtonDown += (_, e) => { _maybeSwipe = false; pressed = true; down = e.GetPosition(chip); };
        chip.MouseMove += (_, e) =>
        {
            if (!pressed || e.LeftButton != MouseButtonState.Pressed) return;
            var p = e.GetPosition(chip);
            if (Math.Abs(p.X - down.X) < 6 && Math.Abs(p.Y - down.Y) < 6) return;
            pressed = false;
            _dragOut = true;
            chip.Opacity = 0.45;
            try { DragDrop.DoDragDrop(chip, new DataObject("dn-work-item", it.Key), DragDropEffects.Move); }
            finally { _dragOut = false; chip.Opacity = 1; }
        };
        chip.MouseLeftButtonUp += async (_, e) =>
        {
            if (!pressed) return;
            pressed = false;
            e.Handled = true;
            WorkSay(await OpenItem(it) ? "Opened " + name : "Couldn't find it on the PC");
        };
        chip.MouseRightButtonUp += (_, e) =>
        {
            if (project == null)
            {
                // in Recent: forgotten (it comes back only if you use it again)
                e.Handled = true;
                WorkLog.ForgetItem(it.Key);
                SaveWorkSoon();
                WorkSay("Forgotten: " + name);
                RenderWorkTab(animate: false);
                return;
            }
            e.Handled = true;
            WorkLog.Remove(it.Key, WorkLog.Keep(project));
            SaveWorkSoon();
            WorkSay("Taken out of " + project.Name);
            RenderWorkTab(animate: false);
        };
        return chip;
    }

    // ───────────────────────────── Projects ─────────────────────────────

    static readonly string[] Stages = { "Working", "Review", "Done" };
    string? _renaming, _askingIn, _merging, _confirmDelete;
    bool _showFinished;

    UIElement BuildProjectsTab()
    {
        var stack = new StackPanel();
        var projects = WorkLog.Projects();
        var active = projects.Where(p => p.Stage < 2).ToList();
        var finished = projects.Where(p => p.Stage == 2).ToList();
        int hidden = WorkLog.HiddenCount();
        _insideWas = _insideFaded; // the project that was open last time: it doesn't fade in again
        _insideFaded = null;

        var add = WorkChip("+ New", () =>
        {
            var m = WorkLog.NewProject("New project");
            SaveWorkSoon();
            _renaming = m.Id;
            _workFocusFor = "rename:" + m.Id;
            _openProject = m.Id;
            RenderWorkTab(animate: false);
            _workFace?.Play(Controls.NotchFace.Emote.Excited, 1.0);
            FeelSound(Sfx.Cue.Pick);
        }, "A new, empty project: drag files or tabs into it");
        add.Margin = new Thickness(0);
        WorkHead(active.Count == 0 ? "none active" : string.Format(Loc.T("{0} active"), active.Count), add);

        if (projects.Count == 0)
        {
            var empty = WorkEmpty(Controls.NotchFace.Emote.Wave, "Your projects build themselves",
                "The documents, PDFs and pages you use together become a project here. Or drag a file from Explorer onto this card.");
            MakeDropTarget(empty, null);
            stack.Children.Add(empty);
        }
        int i = 0;
        foreach (var p in active.Take(14)) stack.Children.Add(Arriving(ProjectRow(p), i++));
        if (finished.Count > 0)
        {
            stack.Children.Add(SectionToggle((_showFinished ? "\uE70D" : "\uE76C"), $"Done · {finished.Count}", () => { _showFinished = !_showFinished; RenderWorkTab(animate: false); }));
            if (_showFinished) foreach (var p in finished.Take(14)) stack.Children.Add(ProjectRow(p));
        }
        if (hidden > 0)
            stack.Children.Add(SectionToggle("\uE7A7", $"Bring back {hidden} removed", () => { WorkLog.UnhideAll(); SaveWorkSoon(); WorkSay("Removed projects are back"); RenderWorkTab(animate: false); }, quiet: true));
        return stack;
    }

    /// <summary>A quiet line that opens a section ("Done · 3") or does one small thing.</summary>
    FrameworkElement SectionToggle(string glyph, string text, Action act, bool quiet = false)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(4, quiet ? 2 : 6, 0, 4), Cursor = Cursors.Hand, Background = Brushes.Transparent, HorizontalAlignment = HorizontalAlignment.Left };
        var tone = A(TextTone, quiet ? (byte)0x70 : (byte)0xA0);
        var g = new TextBlock { Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 8.5, Foreground = Frozen(tone), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 6, 0) };
        var t = WorkText(Cap(text), 10, tone, bold: !quiet, wrap: false);
        if (!_cyber)
        {
            row.MinHeight = 22;
            row.Margin = new Thickness(2, 0, 13, 0);
            g.Foreground = Frozen(SectionTint);
        }
        row.Children.Add(g);
        row.Children.Add(t);
        row.MouseEnter += (_, _) => { g.Foreground = t.Foreground = Frozen(_cyber ? CyYellow : Colors.White); };
        row.MouseLeave += (_, _) => { g.Foreground = t.Foreground = Frozen(tone); };
        row.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        row.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Sfx.Cue.Tap); act(); };
        return row;
    }

    string? _openProject;
    string? _insideFaded, _insideWas; // the open project whose inside already faded in (this drawing, the one before)

    /// <summary>
    /// A project, as one quiet row: a ring (filled ✓ once done), its name, how much is in it and how long you spent.
    /// Hovered, its three controls show: pin, done, delete (asks once). A click opens it: its files and pages, and
    /// one line of actions (Open all · Ask · Rename · Merge). One project open at a time.
    /// </summary>
    Border ProjectRow(WorkLog.Project p)
    {
        bool done = p.Stage == 2, found = p.Kept == null;
        string id = p.Kept?.Id ?? p.Id;
        bool open = _openProject == id || _renaming == id;
        var acc = WorkAcc;
        var icon = (FontFamily)FindResource("IconFont");
        var body = new StackPanel();

        var head = new Grid { Background = Brushes.Transparent, Cursor = Cursors.Hand };
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(22) });
        head.ColumnDefinitions.Add(new ColumnDefinition());
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(16) });

        // the ring: a click marks it done (and back)
        var ring = new Border
        {
            Width = 15, Height = 15, CornerRadius = new CornerRadius(_cyber ? 0 : 7.5), BorderThickness = new Thickness(1.4), VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Left,
            BorderBrush = Frozen(done ? acc : A(TextTone, 0x70)), Background = done ? Frozen(acc) : Brushes.Transparent, Cursor = Cursors.Hand,
            ToolTip = done ? "Reopen it" : "Mark it done",
            Child = new TextBlock { Text = "\uE73E", FontFamily = icon, FontSize = 8, Foreground = done ? Frozen(_cyber ? Colors.Black : Colors.White) : Frozen(A(TextTone, 0x00)), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
            RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(1, 1),
        };
        var check = (TextBlock)ring.Child;
        ring.MouseEnter += (_, _) => { if (!done) { ring.BorderBrush = Frozen(acc); check.Foreground = Frozen(A(acc, 0xC0)); } };
        ring.MouseLeave += (_, _) => { if (!done) { ring.BorderBrush = Frozen(A(TextTone, 0x70)); check.Foreground = Frozen(A(TextTone, 0x00)); } };
        ring.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        bool ticked = false; // a double-click is one tick: the second would put it straight back
        ring.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            if (ticked) return;
            ticked = true;
            HideTip();
            if (!done)
            {
                // it fills and pops, then the row goes to Done
                ring.Background = Frozen(acc);
                ring.BorderBrush = Frozen(acc);
                check.Foreground = Frozen(_cyber ? Colors.Black : Colors.White);
                if (!Eco)
                {
                    var pop = new DoubleAnimation(0.8, 1, TimeSpan.FromMilliseconds(380)) { EasingFunction = new Controls.SpringEase { Damping = 0.5 } };
                    ((ScaleTransform)ring.RenderTransform).BeginAnimation(ScaleTransform.ScaleXProperty, pop);
                    ((ScaleTransform)ring.RenderTransform).BeginAnimation(ScaleTransform.ScaleYProperty, pop);
                }
                FeelIt(Feel.Done);
            }
            else FeelSound(Sfx.Cue.Tap);
            After(done || Eco ? 1 : 420, () =>
            {
                var m = WorkLog.Keep(p);
                m.Stage = m.Stage == 2 ? 0 : 2;
                if (_openProject == id) _openProject = null;
                SaveWorkSoon();
                WorkSay(m.Stage == 2 ? "Done: " + m.Name : "Back to work: " + m.Name);
                if (_cyber && m.Stage == 2) CyberGlitch(strong: false, tint: CyCyan);
                RenderWorkTab(animate: false);
            });
        };
        if (!_cyber)
        {
            // The folder tab keeps the completion target visible when the row is closed.
            head.ColumnDefinitions[0].Width = new GridLength(36);
            ring.Width = ring.Height = 28;
            ring.CornerRadius = SurfaceRadius(9);
            var folder = done ? SectionTint : p.Pinned ? Color.FromRgb(255, 191, 94) : SectionTint;
            ring.Background = Frozen(A(folder, 0x22));
            ring.BorderThickness = new Thickness(1);
            ring.BorderBrush = Frozen(A(folder, 0x35));
            check.Text = done ? "\uE73E" : open ? "\uE838" : "\uE8B7";
            check.FontSize = 13;
            check.Foreground = Frozen(folder);
            ring.MouseEnter += (_, _) => { if (!done) { check.Text = "\uE73E"; check.Foreground = Frozen(SectionTint); } };
            ring.MouseLeave += (_, _) => { if (!done && !ticked) { check.Text = open ? "\uE838" : "\uE8B7"; check.Foreground = Frozen(folder); ring.BorderBrush = Frozen(A(folder, 0x35)); } };
        }
        head.Children.Add(ring);

        // name and what's in it
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 6, 0) };
        if (_renaming == id)
        {
            var box = WorkBox("Name", name => { var m = WorkLog.Keep(p); m.Name = name; _renaming = null; SaveWorkSoon(); WorkSay("Renamed"); RenderWorkTab(animate: false); }, p.Name,
                escaped: () => { _renaming = null; RenderWorkTab(animate: false); }); // Esc leaves the rename, the name stays as it was
            words.Children.Add(BoxHost(box));
            // the keyboard only right after the click that asked for it, never on a redraw (it would leave the app you type in)
            if (_workFocusFor == "rename:" + id)
            {
                _workFocusFor = null;
                Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { if (box.IsVisible) { BeginWorkTyping(box); box.SelectAll(); } });
            }
        }
        else
        {
            var name = WorkText(p.Name, 13, done ? A(TextTone, 0x90) : (_cyber ? CyYellow : Colors.White), bold: !done, wrap: false);
            name.TextTrimming = TextTrimming.CharacterEllipsis;
            if (done) name.TextDecorations = TextDecorations.Strikethrough;
            words.Children.Add(name);
            var meta = new List<string>();
            meta.Add(p.Items.Count == 0 ? "Empty" : p.Items.Count == 1 ? "1 item" : $"{p.Items.Count} items");
            if (p.Seconds > 0) meta.Add(Spent(p.Seconds));
            if (found) meta.Add("suggested");
            if (p.Pinned) meta.Add("pinned");
            words.Children.Add(WorkText(string.Join(" · ", meta), 11, A(TextTone, 0xB0), wrap: false).Also(t => t.Margin = new Thickness(0, 1, 0, 0)));
        }
        Grid.SetColumn(words, 1);
        head.Children.Add(words);

        // pin · delete (asks once): shown on hover, and while it's open
        var tools = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Opacity = open || _confirmDelete == id ? 1 : 0 };
        if (!done)
            tools.Children.Add(IconButton(p.Pinned ? "\uE77A" : "\uE718", p.Pinned ? "Unpin" : found ? "Keep it (pin to the top)" : "Pin to the top", () =>
            {
                var m = WorkLog.Keep(p); m.Pinned = !m.Pinned; SaveWorkSoon(); FeelIt(m.Pinned ? Feel.Pin : Feel.Unpin); WorkSay(m.Pinned ? "Pinned" : "Unpinned"); RenderWorkTab(animate: false);
            }, 11, p.Pinned ? WorkHot : null));
        if (_confirmDelete == id)
        {
            var sure = new Border
            {
                Child = WorkText(Cap("Delete?"), 10, Colors.White, bold: true, wrap: false), Background = Frozen(Color.FromRgb(0xE5, 0x48, 0x4D)), CornerRadius = new CornerRadius(_cyber ? 0 : 9),
                Padding = new Thickness(8, 2, 8, 3), Margin = new Thickness(4, 0, 0, 0), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center,
                ToolTip = "Your files and pages aren't touched: only the project goes",
            };
            sure.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
            sure.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                if (ConfirmTooSoon) return;
                WorkLog.Hide(p);
                _confirmDelete = null;
                if (_openProject == id) _openProject = null;
                SaveWorkSoon();
                FeelIt(Feel.Eat);
                WorkSay("Deleted (your files stay where they are)");
                RenderWorkTab(animate: false);
            };
            tools.Children.Add(sure);
        }
        else
            tools.Children.Add(IconButton("\uE74D", "Delete the project (your files stay)", () => AskToConfirm(id), 11));
        Grid.SetColumn(tools, 2);
        head.Children.Add(tools);
        var chevron = new TextBlock { Text = open ? "\uE70E" : "\uE70D", FontFamily = icon, FontSize = 8.5, Foreground = Frozen(A(TextTone, 0x70)), VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Right };
        Grid.SetColumn(chevron, 3);
        head.Children.Add(chevron);
        head.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        head.MouseLeftButtonUp += (_, e) =>
        {
            if (e.Handled || _renaming == id) return;
            e.Handled = true;
            _openProject = open ? null : id;
            _askingIn = _merging = null;
            FeelSound(Sfx.Cue.Tap);
            RenderWorkTab(animate: false);
        };
        words.MouseLeftButtonDown += (_, e) => { if (e.ClickCount == 2 && !done && _renaming != id) { e.Handled = true; _renaming = WorkLog.Keep(p).Id; _workFocusFor = "rename:" + _renaming; _openProject = _renaming; SaveWorkSoon(); RenderWorkTab(animate: false); } };
        body.Children.Add(head);

        if (open && _renaming != id) body.Children.Add(ProjectInside(p, id, body));

        var card = WorkCard(body, hot: p.Pinned && !done, margin: new Thickness(0, 0, 0, 4));
        card.Padding = new Thickness(10, 5, 10, 5);
        if (!_cyber)
        {
            card.Padding = new Thickness(9, 7, 9, 7);
            card.Background = open ? SurfaceFill(0x36) : SurfaceFill(0x17);
            if (open) card.BorderBrush = Frozen(A(SectionTint, 0x61));
        }
        if (done) card.Opacity = 0.75;
        card.MouseEnter += (_, _) => tools.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(Eco ? 1 : 120)));
        card.MouseLeave += (_, _) => { if (!open && _confirmDelete != id) tools.BeginAnimation(OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(Eco ? 1 : 180))); };
        MakeDropTarget(card, p);
        return card;
    }

    /// <summary>An open project: its note, its files and pages, one line of actions, and what was asked about it.</summary>
    FrameworkElement ProjectInside(WorkLog.Project p, string id, StackPanel card)
    {
        var inside = new StackPanel { Margin = _cyber ? new Thickness(22, 6, 0, 1) : new Thickness(0, 7, 0, 0) };
        if (!_cyber) inside.Children.Add(new Border { Height = 1, Background = Frozen(A(TextTone, 0x20)), Margin = new Thickness(0, 0, 0, 6) });
        if (!_cyber && p.Kept != null) inside.Children.Add(ProjectNote(p.Kept));
        else if (p.Kept?.Note is { Length: > 0 } note)
            inside.Children.Add(WorkText("✎ " + note, 11, A(TextTone, 0xB8)).Also(t => t.Margin = new Thickness(0, 0, 0, 4)));
        var items = new WrapPanel();
        int shown = 0;
        void MoreItems()
        {
            if (items.Children.Count > shown) items.Children.RemoveAt(shown);
            int end = Math.Min(shown + 8, p.Items.Count);
            for (; shown < end; shown++) items.Children.Add(ItemChip(p.Items[shown], p));
            if (shown < p.Items.Count)
                items.Children.Add(WorkChip($"+{p.Items.Count - shown} more", MoreItems));
        }
        MoreItems();
        if (p.Items.Count == 0) items.Children.Add(WorkText("Drop files here from Explorer, or drag a chip in from another project", 11, A(TextTone, 0x80)).Also(t => t.Margin = new Thickness(0, 0, 0, 4)));
        inside.Children.Add(items);

        // one line of actions, as quiet text buttons
        var acts = new WrapPanel { Margin = new Thickness(0, 4, 0, 0) };
        void Act(string glyph, string label, string tip, Action a) => acts.Children.Add(TextAction(glyph, label, tip, a));
        if (p.Items.Count > 0) Act("\uE8A7", "Open all", "Open every file and page of it again", async () => await ReopenAll(p));
        if (p.Items.Count > 0) Act("\uE8BD", _askingIn == id ? "Close" : "Ask", "Ask about the whole project: its files and pages read together", () => { _askingIn = _askingIn == id ? null : id; _workFocusFor = _askingIn != null ? "ask:" + id : null; RenderWorkTab(animate: false); });
        Act("\uE8AC", "Rename", "Give it a name", () => { _renaming = WorkLog.Keep(p).Id; _workFocusFor = "rename:" + _renaming; _openProject = _renaming; SaveWorkSoon(); RenderWorkTab(animate: false); });
        var others = WorkLog.Projects().Where(o => (o.Kept?.Id ?? o.Id) != id && o.Stage < 2).ToList();
        if (others.Count > 0) Act("\uE71B", _merging == id ? "Cancel" : "Merge", "Put it into another project", () => { _merging = _merging == id ? null : id; RenderWorkTab(animate: false); });
        inside.Children.Add(acts);

        if (_merging == id)
        {
            var into = new WrapPanel { Margin = new Thickness(0, 4, 0, 0) };
            into.Children.Add(WorkText(Cap("Into"), 11, A(TextTone, 0x90), wrap: false).Also(t => t.Margin = new Thickness(0, 3, 6, 0)));
            foreach (var o in others)
                into.Children.Add(WorkChip(o.Name, () => { WorkLog.Merge(WorkLog.Keep(o), WorkLog.Keep(p)); _merging = null; _openProject = WorkLog.Keep(o).Id; SaveWorkSoon(); FeelIt(Feel.Eat); WorkSay("Merged into " + o.Name); RenderWorkTab(animate: false); }));
            inside.Children.Add(into);
        }
        if (_askingIn == id)
        {
            var box = WorkBox(_cyber ? "ASK THE WHOLE PROJECT…" : "Ask the whole project… (where does it stand? what's missing?)", q => AskOnCard(inside, q, q, ct => ProjectContext(p, ct), a => KeepAnswer(p, q, a), () => ClearAnswer(p)));
            inside.Children.Add(BoxHost(box).Also(g => g.Margin = new Thickness(0, 4, 0, 0)));
            // the keyboard only right after the click on Ask, never on a redraw (it would leave the app you type in)
            if (_workFocusFor == "ask:" + id)
            {
                _workFocusFor = null;
                Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { if (box.IsVisible) BeginWorkTyping(box); });
            }
        }
        if (p.Kept is { LastAnswer.Length: > 0 } k) inside.Children.Add(AnswerBlock(k.LastAsk, k.LastAnswer, () => ClearAnswer(p)));
        // it opens under its row (once: drawn again in place, it's simply there)
        bool opening = !_workCalm || _insideWas != id;
        _insideFaded = id;
        if (!Eco && opening)
        {
            inside.Opacity = 0;
            inside.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180)));
            var shift = new TranslateTransform(0, -4);
            inside.RenderTransform = shift;
            shift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-4, 0, TimeSpan.FromMilliseconds(300)) { EasingFunction = new Controls.SpringEase { Damping = 0.8 } });
        }
        return inside;
    }

    // Keep the existing project note local to its project. The editor survives redraws by
    // saving through the same deferred write used by pin, rename and merge.
    FrameworkElement ProjectNote(WorkLog.Meta project)
    {
        var host = new Grid { Margin = new Thickness(0, 0, 0, 6) };
        void Read()
        {
            host.Children.Clear();
            var row = new DockPanel { Background = Brushes.Transparent, Cursor = Cursors.IBeam };
            row.Children.Add(Glyph("\uE70F", 10, Frozen(SectionTint)).Also(t => t.Margin = new Thickness(2, 0, 8, 0)));
            bool blank = string.IsNullOrWhiteSpace(project.Note);
            row.Children.Add(WorkText(blank ? Loc.T("Add a note") : project.Note, 11.5, A(TextTone, blank ? (byte)0xAA : (byte)0xE8)));
            row.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
            row.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                host.Children.Clear();
                var original = project.Note;
                var box = WorkBox(Loc.T("Add a note"), _ => Read(), original, escaped: () =>
                {
                    project.Note = original;
                    SaveWorkSoon();
                    Read();
                });
                box.TextChanged += (_, _) => { project.Note = box.Text; SaveWorkSoon(); };
                box.PreviewKeyDown += (_, key) =>
                {
                    if (key.Key != Key.Enter) return;
                    key.Handled = true;
                    EndWorkTyping(giveBack: true);
                    Read();
                };
                host.Children.Add(BoxHost(box));
                Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => { if (box.IsVisible) { BeginWorkTyping(box); box.CaretIndex = box.Text.Length; } });
            };
            host.Children.Add(row);
        }
        Read();
        return host;
    }

    /// <summary>A quiet action in a line of them: a small icon and a word, lit on hover.</summary>
    FrameworkElement TextAction(string glyph, string label, string tip, Action act)
    {
        var tone = A(TextTone, 0xB0);
        var hot = _cyber ? CyYellow : Lighten(WorkAcc, 0.35);
        var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 2, 14, 2), Cursor = Cursors.Hand, Background = Brushes.Transparent, ToolTip = tip };
        var g = new TextBlock { Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 10, Foreground = Frozen(tone), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 5, 0) };
        var t = WorkText(Cap(label), 11, tone, bold: true, wrap: false);
        if (!_cyber)
        {
            row.MinHeight = 22;
            row.Margin = new Thickness(2, 0, 13, 0);
            g.Foreground = Frozen(SectionTint);
        }
        row.Children.Add(g);
        row.Children.Add(t);
        row.MouseEnter += (_, _) => { g.Foreground = t.Foreground = Frozen(hot); };
        row.MouseLeave += (_, _) => { g.Foreground = t.Foreground = Frozen(tone); };
        row.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        row.MouseLeftButtonUp += (_, e) => { e.Handled = true; HideTip(); FeelSound(Sfx.Cue.Tap); act(); };
        return row;
    }

    /// <summary>A card coming in: a quick flicker in Neon, a soft rise elsewhere (none on a light PC).</summary>
    T Arriving<T>(T el, int order) where T : UIElement
    {
        if (ReduceMotion || order > 8 || _workCalm) return el; // drawn again in place after a click: the cards are simply there
        if (_cyber)
        {
            el.Opacity = 0;
            var on = new DoubleAnimationUsingKeyFrames { BeginTime = TimeSpan.FromMilliseconds(45 * order), Duration = TimeSpan.FromMilliseconds(170) };
            on.KeyFrames.Add(new DiscreteDoubleKeyFrame(0.8, KeyTime.FromTimeSpan(TimeSpan.Zero)));
            on.KeyFrames.Add(new DiscreteDoubleKeyFrame(0.3, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(50))));
            on.KeyFrames.Add(new LinearDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(170))));
            el.BeginAnimation(OpacityProperty, on);
        }
        else
        {
            el.Opacity = 0;
            el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(220)) { BeginTime = TimeSpan.FromMilliseconds(40 * order) });
        }
        return el;
    }

    /// <summary>A small round icon button (⋯, ×, pin) with a hover.</summary>
    TextBlock IconButton(string glyph, string tip, Action act, double size = 11, Color? color = null)
    {
        var c = color ?? A(TextTone, 0x90);
        var b = new TextBlock
        {
            Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = size, Foreground = Frozen(c), Cursor = Cursors.Hand, ToolTip = tip,
            Padding = new Thickness(6, 4, 6, 4), MinWidth = 22, TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Background = Brushes.Transparent,
        };
        b.MouseEnter += (_, _) => b.Foreground = Frozen(_cyber ? CyYellow : Colors.White);
        b.MouseLeave += (_, _) => b.Foreground = Frozen(c);
        b.PreviewMouseLeftButtonDown += (_, _) => _maybeSwipe = false;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; HideTip(); act(); };
        return b;
    }

    void ClearAnswer(WorkLog.Project p)
    {
        if (p.Kept == null) return;
        FeelIt(Feel.Eat);
        p.Kept.LastAnswer = "";
        p.Kept.LastAsk = "";
        SaveWorkSoon();
    }

    /// <summary>A button that deletes asks once: it turns into "Sure?…" for 4 seconds.</summary>
    void AskToConfirm(string what)
    {
        _confirmDelete = what;
        _confirmAt = DateTime.UtcNow;
        int tab = _workTab;
        RenderWorkTab(animate: false);
        // it goes back to the plain button only where it was asked, on screen, and never over something being typed
        After(4000, () =>
        {
            if (_confirmDelete != what) return;
            _confirmDelete = null;
            if (_page == WorkPage && _mode == Mode.Expanded && _workTab == tab && !WorkDrafting()) RenderWorkTab(animate: false);
        });
    }

    DateTime _confirmAt;

    /// <summary>
    /// The "Sure?" button lands where the first one was: a click on it within a double-click's time is the same
    /// double-click, not the yes (so a double-click never deletes).
    /// </summary>
    bool ConfirmTooSoon => (DateTime.UtcNow - _confirmAt).TotalMilliseconds < System.Windows.Forms.SystemInformation.DoubleClickTime;

    void KeepAnswer(WorkLog.Project p, string asked, string answer)
    {
        var m = WorkLog.Keep(p);
        m.LastAsk = asked.Length > 80 ? asked[..80] + "…" : asked;
        m.LastAnswer = answer.Length > 3000 ? answer[..3000] : answer;
        SaveWorkSoon();
    }

    /// <summary>A project's files and pages, read together (the first part of each), for a question about all of it.</summary>
    async Task<string> ProjectContext(WorkLog.Project p, CancellationToken ct)
    {
        await FindUrls(p.Items);
        var sb = new StringBuilder($"THE USER IS ASKING ABOUT THEIR PROJECT “{p.Name}”: {p.Items.Count} items.\n");
        if (p.Kept?.Note is { Length: > 0 } note) sb.AppendLine("The user's note: " + note);
        int files = 0, pages = 0;
        foreach (var it in p.Items.OrderBy(i => i.Kind == "tab").ThenByDescending(i => i.Seconds))
        {
            if (ct.IsCancellationRequested) break;
            string text = "";
            if (it.Kind != "tab" && files < 5 && await Task.Run(() => FindItemFile(it)) is { } path)
            {
                text = await Task.Run(() => ReadAnyText(path));
                if (text.StartsWith("Error") || text.StartsWith("This is not")) text = "";
                files++;
            }
            else if (it.Url != null && pages < 4)
            {
                try { using var lim = CancellationTokenSource.CreateLinkedTokenSource(ct); lim.CancelAfter(5000); var (_, body) = await WebTools.Read(it.Url, 5000, lim.Token); if (!WebTools.Blocked(body)) text = body; } catch { }
                pages++;
            }
            sb.AppendLine().AppendLine($"── {it.Name} ({it.Kind}{(it.Url != null ? ", " + it.Url : "")}{(it.Path != null ? ", " + it.Path : "")})");
            sb.AppendLine(text.Length > 0 ? (text.Length > 5000 ? text[..5000] + "…" : text) : "(only its name is known)");
        }
        return sb.ToString();
    }

    async Task ReopenAll(WorkLog.Project p)
    {
        WorkSay("Opening…");
        await FindUrls(p.Items);
        int opened = 0, missing = 0;
        foreach (var it in p.Items.Take(14))
        {
            if (await OpenItem(it)) { opened++; await Task.Delay(220); } else missing++;
        }
        WorkSay(opened == 0 ? "Couldn't find them on the PC" : $"Reopened {opened}{(missing > 0 ? $" · {missing} not found" : "")}");
    }

    /// <summary>A project card takes a dragged file or tab (from another project, or files from Explorer).</summary>
    void MakeDropTarget(Border card, WorkLog.Project? p)
    {
        card.AllowDrop = true;
        var idle = card.BorderBrush;
        bool Wanted(DragEventArgs e) => e.Data.GetDataPresent("dn-work-item") || e.Data.GetDataPresent(DataFormats.FileDrop);
        card.DragEnter += (_, e) => { if (!Wanted(e)) return; card.BorderBrush = Frozen(_cyber ? CyYellow : WorkAcc); e.Effects = e.Data.GetDataPresent("dn-work-item") ? DragDropEffects.Move : DragDropEffects.Link; e.Handled = true; };
        card.DragOver += (_, e) => { if (!Wanted(e)) return; e.Effects = e.Data.GetDataPresent("dn-work-item") ? DragDropEffects.Move : DragDropEffects.Link; e.Handled = true; };
        card.DragLeave += (_, _) => card.BorderBrush = idle;
        card.Drop += (_, e) =>
        {
            card.BorderBrush = idle;
            if (!Wanted(e)) return;
            e.Handled = true;
            var target = p != null ? WorkLog.Keep(p) : WorkLog.NewProject("New project");
            if (e.Data.GetData("dn-work-item") is string key) { WorkLog.Move(key, target); WorkSay("Moved to " + target.Name); }
            else if (e.Data.GetData(DataFormats.FileDrop) is string[] files)
            {
                foreach (var f in files.Where(System.IO.File.Exists).Take(20)) WorkLog.Move(WorkLog.AddFile(f).Key, target);
                WorkSay($"Added {files.Length} to {target.Name}");
            }
            SaveWorkSoon();
            if (_cyber) CyberGlitch(strong: false, light: true);
            RenderWorkTab(animate: false);
        };
    }

    int _workSaveV;
    async void SaveWorkSoon()
    {
        int v = ++_workSaveV;
        await Task.Delay(600);
        if (v == _workSaveV) await Task.Run(WorkLog.Save);
    }

    // ───────────────────────────── learning what you work on ─────────────────────────────

    readonly Dictionary<uint, string> _exeOf = new();

    /// <summary>Every 5 s (with the app time): the window in front, as work, if it is.</summary>
    void TrackWork(IntPtr fg, uint pid, string app)
    {
        if (_settings.WorkPaused) return; // paused on the Work page: nothing is noted
        try
        {
            if (!_exeOf.TryGetValue(pid, out var exe)) { if (_exeOf.Count > 300) _exeOf.Clear(); _exeOf[pid] = exe = Interop.Native.ProcessPathById(pid) ?? ""; }
            if (exe.Length == 0) return;
            string title = Interop.Native.WindowTitle(fg);
            var it = WorkLog.Seen(exe, app, title, 5, DateTime.Now);
            // Now follows what you're on, but never redraws under an answer being written or a question being typed
            // (nor over one typed and left there: a click elsewhere ends the typing, not the question)
            if (_mode == Mode.Expanded && _page == WorkPage && _workTab == 0 && !_workTyping && !_workAskRunning && !WorkDrafting() && PickNow()?.Key != _nowShownKey) RenderWorkTab(animate: true);
        }
        catch { }
    }
}

static class WorkUiExtensions
{
    /// <summary>Sets something up on an element and hands it back (for one-line building).</summary>
    public static T Also<T>(this T el, Action<T> set) { set(el); return el; }
}
