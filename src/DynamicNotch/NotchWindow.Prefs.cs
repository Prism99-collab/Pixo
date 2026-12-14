using System.Windows;
using System.Windows.Media;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// What the Preferences window may do to the notch: everything goes through the same paths the notch's own
/// switches use, so both always agree (and both refresh when either changes something).
/// Also: which optional pages are shown, and the language of the notch's own labels.
/// </summary>
public partial class NotchWindow
{
    internal Settings PrefSettings => _settings;

    /// <summary>A switch flipped in Preferences: saved, and the notch catches up.</summary>
    internal void PrefChanged()
    {
        PhPaintAddress(); // (the Phone page's address shown or hidden)
        RefreshToggles(); // (the Wi-Fi name shown or hidden)
        _settings.Save();
        OnSettingsChanged();
        SyncSmartPage();
        _notificationSound.Choice = _settings.AlertSound;
        ApplySounds();
        if (_devices.HubEnabled != _settings.DeviceHub) { _devices.HubEnabled = _settings.DeviceHub; _devices.Refresh(); OnDevicesChanged(); }
    }

    /// <summary>Preferences → Alerts: the sound you just picked, played once.</summary>
    internal void PrefPlayAlert(string key) => _notificationSound.Play(key);

    internal void PrefSetFps(bool on) => SetFpsInGames(on);

    // the search
    /// <summary>A search setting changed: the shortcut, the magnifier and type-to-search follow at once.</summary>
    internal void PrefSearchChanged()
    {
        _settings.Save();
        RegisterLauncherKey();
        PaintSearchButton();
        if (!_settings.SearchTypeToOpen) UpdateTypeToSearch(false);
        EnsureFileIndex();
    }
    internal bool PrefSearchKeyTaken => LauncherKeyTaken;

    /// <summary>A Calls setting changed: the call's buttons follow at once.</summary>
    internal void PrefCallsChanged()
    {
        _settings.Save();
        if (_call != null) { BuildCallButtons(); UpdateCallsPage(); }
    }
    internal int PrefHiddenApps => _settings.SearchHiddenApps.Count;
    internal void PrefShowHiddenApps() { _settings.SearchHiddenApps.Clear(); _settings.Save(); }
    internal int PrefRecentSearches => _index.Recent.Count;
    internal void PrefForgetSearches() => _index.ForgetRecent();
    internal void PrefForgetLearned() => _index.ForgetLearned();

    internal void PrefSetBreaks(bool on) { _settings.SmartBreaks = on; _activeSince = null; PrefChanged(); }

    internal void PrefSetMeeting(bool on)
    {
        _settings.MeetingMode = on;
        if (!on && _inMeeting) EndMeetingMode();
        PrefChanged();
    }

    // colours (0 accent, 1 glow, 2 edge, 3 clock)
    internal string? PrefColor(int i) => GetPaint((Paint)i);
    internal Color PrefShownColor(int i) => Hex(GetPaint((Paint)i)) ?? DefaultFor((Paint)i);
    internal static int PrefPaintCount => PaintCount;
    internal static string PrefPaintName(int i) => PaintNames[i];
    internal static string PrefPaintHint(int i) => PaintHints[i];
    internal void PrefSetColor(int i, string? hex, bool save)
    {
        if (i == (int)Paint.Panel && Hex(hex) is { } pc)
        {
            // the body stays dark, whatever was picked: text on it must stay readable
            var (h, s, v) = Controls.ColorWheel.ToHsv(pc);
            if (v > 0.38) hex = ToHex(Controls.ColorWheel.Hsv(h, s, 0.38));
        }
        SetPaint((Paint)i, hex);
        if (save) { _settings.Save(); ApplyCustomColors(); }
        else ApplyCustomColorsSoon(); // dragging: once per frame, not once per mouse move
        if (_studioBuilt) SelectPaint(_paint);
    }
    internal static int PresetCount => Presets.Length;
    internal static string PresetName(int i) => Presets[i].Name;
    internal static Color[]? PresetColors(int i) => Presets[i].A == null ? null : new[] { Hex(Presets[i].A)!.Value, Hex(Presets[i].G)!.Value, Hex(Presets[i].E)!.Value };
    internal void PrefPreset(int i) => ApplyPreset(Presets[i]);
    internal void PrefShuffle() => Shuffle();

    // ───────────── optional pages ─────────────


    bool PageHidden(int page) => (page is > 0 and < 5 || page == CallsPage || page == WorkPage || page == SearchPage || page == TerminalPage || page == ConverterPage || page == WeatherPage || page == AiUsagePage || page == MusicPage || page == DownloadsPage || page == PhonePage || page == ToolboxPage) && _settings.HiddenPages.Contains(page);

    /// <summary>The pages after Home, in your order (Preferences → Pages).</summary>
    internal IReadOnlyList<int> PrefPageOrder => PageOrder.Skip(1).ToList();

    /// <summary>Moves a page one place earlier (-1) or later (+1); Home stays first.</summary>
    internal void PrefMovePage(int page, int dir)
    {
        var order = PageOrder.Skip(1).ToList();
        int i = order.IndexOf(page), j = i + dir;
        if (i < 0 || j < 0 || j >= order.Count) return;
        (order[i], order[j]) = (order[j], order[i]);
        _settings.PageOrder = order;
        _settings.Save();
        OrderPages();
        UpdateDots(animate: false);
    }

    internal static string PageName(int page) => page < PageNames.Length ? PageNames[page] : "";

    /// <summary>Where a page sits among the ones shown (the strip skips hidden pages).</summary>
    int PagePos(int page)
    {
        int pos = 0;
        foreach (int i in PageOrder)
        {
            if (i == page) return pos;
            if (!PageHidden(i)) pos++;
        }
        return pos;
    }

    int PageAtPos(int pos)
    {
        int p = 0;
        foreach (int i in PageOrder)
        {
            if (PageHidden(i)) continue;
            if (p == pos) return i;
            p++;
        }
        return PageOrder[^1];
    }

    int VisiblePageCount
    {
        get
        {
            int count = 0;
            foreach (int page in PageOrder) if (!PageHidden(page)) count++;
            return count;
        }
    }

    /// <summary>The next shown page in a direction (or the same one at the ends).</summary>
    int StepPage(int dir) => PageAtPos(Math.Clamp(PagePos(_page) + dir, 0, VisiblePageCount - 1));

    internal void PrefSetPage(int page, bool shown)
    {
        _settings.HiddenPages.Remove(page);
        if (!shown) _settings.HiddenPages.Add(page);
        _settings.Save();
        ApplyPageVisibility();
    }

    void ApplyPageVisibility()
    {
        for (int i = 0; i < PageNames.Length; i++)
        {
            var vis = PageHidden(i) ? Visibility.Collapsed : Visibility.Visible;
            if (((UIElement?)_pageCells[i] ?? _pageEls[i]) is { } slot) slot.Visibility = vis; // (the slot: a page switched off takes no room)
            if (i < _dots.Count && _dots[i].Parent is UIElement hit) hit.Visibility = vis;
        }
        // the page bar's icons share its width (28 px each at most): with many pages none falls past the rounded corners
        int shown = Enumerable.Range(0, PageNames.Length).Count(i => !PageHidden(i));
        _dotW = Math.Clamp(Math.Floor(376.0 / Math.Max(1, shown)), 20, 28);
        foreach (var icon in _dots) icon.Width = _dotW;
        CyberArtPages();
        GoToPage(PageHidden(_page) ? 0 : _page, instant: true);
    }

    // ───────────── language ─────────────

    readonly List<(System.Windows.Controls.TextBlock Text, string En)> _locTexts = new();

    /// <summary>A label of the notch that follows the language.</summary>
    System.Windows.Controls.TextBlock Localized(System.Windows.Controls.TextBlock tb, string en)
    {
        _locTexts.Add((tb, en));
        tb.Text = Loc.T(en);
        return tb;
    }

    readonly Dictionary<Controls.QuickToggle, string> _tileEn = new();

    /// <summary>A page's name for the header: a short form where the language's full one is long.</summary>
    static string HeaderName(int page) => Loc.T("title:" + PageNames[page], PageNames[page]);

    /// <summary>
    /// The header's page name gets the room between the clock and date on the left and the icons on the right (it is
    /// centred, with the little face just left of it): longer than that, it is cut short instead of running over the date.
    /// </summary>
    void FitPageTitle()
    {
        if (ClockText.Parent is not FrameworkElement left || PageTitle.Parent is not FrameworkElement line || line.ActualWidth <= 0) return;
        double mid = line.ActualWidth / 2;
        double room = Math.Min(mid - left.ActualWidth - 6 - 26, line.ActualWidth - BatteryPanel.ActualWidth - 6 - mid);
        double max = Math.Max(40, Math.Floor(room * 2));
        if (Math.Abs(PageTitle.MaxWidth - max) > 0.5) PageTitle.MaxWidth = max;
    }

    /// <summary>The Tools page's tiles in the language (their English kept, so a switch back works).</summary>
    void LocTiles()
    {
        foreach (var q in ActionsGrid.Children.OfType<Controls.QuickToggle>())
        {
            if (q == AwakeTile) { AwakeTile.Label = Loc.T(_keepAwake ? "Awake" : "Keep awake"); AwakeSub.Text = Loc.T(_keepAwake ? "Screen stays on" : "Off"); continue; } // (as SetKeepAwake names it)
            _tileEn.TryAdd(q, q.Label);
            if (_tileEn[q].Length > 0) q.Label = Loc.T(_tileEn[q]);
        }
        RecentTab.Content = Loc.T("Recent");
        ShelfTab.Content = ShelfTabText;
        // the timer's tabs: their own keys ("Focus" alone reads "Concentration", too long for the tab), each as wide as its word
        foreach (var (tab, key, en) in new[] { (FocusTab, "Focus (timer tab)", "Focus"), (BreakTab, "Break", "Break") })
        {
            string word = Loc.T(key, en);
            tab.Content = word;
            var ft = new System.Windows.Media.FormattedText(word, System.Globalization.CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
                new System.Windows.Media.Typeface(FontFamily, FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal), tab.FontSize, System.Windows.Media.Brushes.White, 1.0);
            tab.Width = Math.Max(40, Math.Ceiling(ft.Width) + 12);
        }
    }

    internal void PrefRelabel()
    {
        LocTiles();
        foreach (var (tb, en) in _locTexts) tb.Text = Loc.T(en);
        foreach (var (b, i) in SettingsTabs.Children.OfType<System.Windows.Controls.Button>().Take(SettingsTabNames.Length).Select((b, i) => (b, i)))
            b.Content = Loc.T(SettingsTabNames[i]);
        SettingsHint.Text = Loc.T("Win+Alt+N opens the notch · drag sideways or swipe the touchpad to change page");
        BreakLabel.Text = Loc.T("Break reminder every");
        if (_studioBuilt)
        {
            // the Colors page is rebuilt in the new language the next time it's shown (or now, if it's on screen)
            ColorsPage.Children.Clear();
            _studioBuilt = false;
            if (_mode == Mode.Expanded && _page == 4) OnColorsShown();
        }
        UpdateDots(animate: false);
        AppLog.Write("language: " + Loc.Lang);
    }
}
