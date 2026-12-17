using System.IO;
using System.Net.Http;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Downloads page: paste any link, press Download (or Enter), Services/Grab does the rest.
///  • six ways to take a link: Auto (Pixo picks), Video, Audio, Images (every picture on the page), Page (the page as
///    it looks, a PDF or an HTML file) and File (the link as it is); the picked one opens into its name, the others
///    are icons; beside them, that way's one choice (sharpness, MP3 or M4A, small pictures or not, PDF or HTML);
///  • under them, the folder it goes to (a click picks another, a right-click opens it) and, while any runs, the speed;
///  • the list, each in the colour of what it is: video coral, music violet, pictures teal, pages amber, files blue;
///    running, a slim bar fills with a soft glowing head, the line above says how far, how fast and how long; done,
///    the line says what it became; the buttons show under the pointer;
///  • it's kept (downloads.json): there after a restart; one by one (×) or all at once (Clear), entries go and the
///    files stay; several run at once (Settings → Downloads), they go on when you leave the page, a notice says when.
/// </summary>
public partial class NotchWindow
{
    const int DownloadsPage = 14;

    sealed class DlJob
    {
        public string Url = "", Title = "", File = "", Error = "", Kind = "file", Mode = "auto";
        public bool Audio;
        public string Status = "waiting"; // waiting · running · done · failed · stopped
        public long Size;
        public int Count;
        public string Thumb = "";
        public double Duration = -1;
        public int Height = -1;
        [System.Text.Json.Serialization.JsonIgnore] public bool ThumbAsked;
        public DateTime At = DateTime.Now;
        [System.Text.Json.Serialization.JsonIgnore] public Grab.Options? Options;
        [System.Text.Json.Serialization.JsonIgnore] public Grab.State St = new();
        [System.Text.Json.Serialization.JsonIgnore] public CancellationTokenSource? Cts;
        [System.Text.Json.Serialization.JsonIgnore] public int Pending;
        [System.Text.Json.Serialization.JsonIgnore] public bool? IsFolder;
        [System.Text.Json.Serialization.JsonIgnore] public DlRowParts? Ui;
    }

    sealed class DlRowParts
    {
        public Border Row = null!, Tile = null!, Track = null!, Fill = null!;
        public TextBlock Title = null!, Line = null!, Icon = null!;
        public Grid Bar = null!, Head = null!;
        public StackPanel Actions = null!;
        public ScaleTransform FillScale = null!;
        public TranslateTransform HeadShift = null!;
        public string? ActionsFor;
        public Image Pic = null!;
        public Point Down;
        public bool Dragged;
        // while it runs: its speed over the last half minute, drawn under the card, and the time left on the right
        public readonly List<double> Speeds = new();
        public DateTime SpeedAt;
        public System.Windows.Shapes.Path SpeedArea = null!, SpeedLine = null!;
        public Canvas Speed = null!;
        public TextBlock Eta = null!;
    }

    List<DlJob> _dlJobs = new();
    bool _dlLoading;
    string _dlDraft = "";
    ScrollViewer? _dlScroll;
    Grid? _dlPage;
    StackPanel? _dlList;
    TextBlock? _dlTotal, _dlClear;
    static readonly JsonSerializerOptions DlJson = new() { IncludeFields = true, RespectNullableAnnotations = true };
    readonly Dictionary<string, ImageSource> _dlPics = new();
    System.Windows.Threading.DispatcherTimer? _dlIsland;

    Color DlInk => Skin.Lit;
    Color DlSoft => Skin.Label;
    Color DlEdge => Skin.Line;
    static readonly Color DlWarn = Color.FromRgb(0xF0, 0xB2, 0x4A);
    static string DlStore => System.IO.Path.Combine(Settings.Folder, "downloads.json");

    /// <summary>The ways to take a link: key, name, icon.</summary>
    static readonly (string Key, string Name, string Glyph)[] DlModes =
    {
        ("auto", "Auto", ""), ("video", "Video", ""), ("audio", "Audio", ""),
        ("images", "Images", ""), ("page", "Page", ""), ("file", "File", ""),
    };

    /// <summary>Each kind in its own colour (the one place the page has colour).</summary>
    Color DlColor(string kind) => kind switch
    {
        "video" => Color.FromRgb(0xFF, 0x7A, 0x6B),
        "audio" => Color.FromRgb(0xB7, 0x94, 0xFF),
        "images" or "image" => Color.FromRgb(0x4F, 0xD1, 0xC5),
        "page" => Color.FromRgb(0xF5, 0xC2, 0x6B),
        "file" => Color.FromRgb(0x6A, 0xB0, 0xFF),
        _ => DlInk,
    };

    static string DlGlyphFor(string kind) => kind switch
    {
        "video" => "", "audio" => "", "image" or "images" => "", "page" => "", "auto" => "", _ => "",
    };

    static string DlKindOf(string path, string mode)
    {
        if (Directory.Exists(path)) return "images";
        if (mode == "page") return "page";
        string ext = System.IO.Path.GetExtension(path).ToLowerInvariant();
        if (ext is ".mp3" or ".m4a" or ".opus" or ".ogg" or ".wav" or ".flac" or ".aac") return "audio";
        if (ext is ".jpg" or ".jpeg" or ".png" or ".gif" or ".webp" or ".avif" or ".bmp" or ".svg" or ".heic") return "images";
        if (ext is ".mp4" or ".webm" or ".mkv" or ".mov" or ".avi" or ".m4v") return "video";
        if (ext is ".html" or ".htm" or ".mhtml") return "page";
        return "file";
    }

    Grid BuildDownloadsPage()
    {
        _dlPage = new Grid { Width = PageWidth, Height = 216 };

        return _dlPage;
    }

    // Job progress already updates its own row. Refresh just the clipboard offer
    // on return so we keep the scroll position and any text being edited.
    string? _dlLayout;
    Border? _dlOffer;
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern uint GetClipboardSequenceNumber();
    uint _dlClipboard;
    string DownloadLayout => $"{Skin.Key}|{_accent}|{Loc.Lang}|{DlMode}|{DlFolder}|{_settings.DlPage}|{_settings.DlQuality}|{_settings.DlAudio}|{_settings.DlLargeImages}";

    async void OnDownloadsShown()
    {
        if (_dlLoading) return;
        if (_dlLayout == null)
        {
            _dlLoading = true;
            try { _dlJobs = await Task.Run(DlLoad); }
            finally { _dlLoading = false; }
        }
        if (_dlLayout != DownloadLayout) DlRender();
        else
        {
            if (_dlClipboard == 0 || _dlClipboard != GetClipboardSequenceNumber()) DlOffer();
            foreach (var job in _dlJobs.Where(j => j.Status == "running" && j.Ui != null)) DlPaint(job);
        }
    }

    string DlFolder => string.IsNullOrWhiteSpace(_settings.DlFolder)
        ? System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads")
        : _settings.DlFolder;

    string DlMode => DlModes.Any(m => m.Key == _settings.DlKind) ? _settings.DlKind : "auto";

    // ───────────── the list, kept ─────────────

    bool _dlUnreadable;
    List<DlJob> DlLoad()
    {
        var kept = SafeFile.LoadList<DlJob>(DlStore, out _dlUnreadable, "downloads", DlJson);
        return kept?.Where(j => j.Status is "done" or "failed" or "stopped" &&
            !string.IsNullOrWhiteSpace(j.Url) && j.File != null && j.Thumb != null &&
            j.Title != null && j.Mode != null && j.Kind != null && j.Error != null).Take(200).ToList() ?? new();
    }

    void DlSave(bool closing = false)
    {
        if (_dlUnreadable || _dlLoading || _dlLayout == null) return;
        // Snapshot on the dispatcher. Never wait for disk flushes on every completed file.
        string json = JsonSerializer.Serialize(_dlJobs.Where(j => j.Status is "done" or "failed" or "stopped").Take(200), DlJson);
        string path = DlStore;
        long stamp = SafeFile.Stamp();
        void Write()
        {
            try { SafeFile.WriteText(path, json, stamp); }
            catch (Exception ex) { AppLog.Write("downloads: list not saved: " + ex.Message); }
        }
        if (closing) Write(); else _ = Task.Run(Write);
    }

    // ───────────── drawing ─────────────

    void DlRender(bool showFirst = false)
    {
        if (_dlPage == null) return;
        double offset = showFirst ? 0 : _dlScroll?.VerticalOffset ?? 0;
        _dlLayout = DownloadLayout;
        _dlPage.Children.Clear();
        foreach (var j in _dlJobs) j.Ui = null;
        var root = new Grid { Margin = _cyber ? new Thickness(20, 2, 20, 5) : PageInset(4, 6) };
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(34) });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(38) });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(20) });
        root.RowDefinitions.Add(new RowDefinition());

        root.Children.Add(DlLinkBox());

        // the ways to take a link, and that way's one choice
        var modes = new Grid { Margin = new Thickness(0, 8, 0, 2) };
        modes.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        modes.ColumnDefinitions.Add(new ColumnDefinition());
        var strip = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var (key, name, glyph) in DlModes) strip.Children.Add(DlModeChip(key, Loc.T(name), glyph));
        modes.Children.Add(new Border { Child = strip, Padding = new Thickness(2), CornerRadius = new CornerRadius(_cyber ? 0 : 10), Background = Frozen(A(DlInk, 0x08)), VerticalAlignment = VerticalAlignment.Center });
        if (DlOption() is { } option)
        {
            option.HorizontalAlignment = HorizontalAlignment.Right;
            Grid.SetColumn(option, 1);
            modes.Children.Add(option);
        }
        Grid.SetRow(modes, 1);
        root.Children.Add(modes);

        // where it goes; the speed while any runs (or Clear when nothing does)
        var under = new Grid { Margin = new Thickness(2, 0, 2, 0) };
        under.Children.Add(DlFolderLink());
        _dlTotal = DlText("", 10.5, DlInk, FontWeights.Medium);
        _dlTotal.HorizontalAlignment = HorizontalAlignment.Right;
        System.Windows.Documents.Typography.SetNumeralAlignment(_dlTotal, FontNumeralAlignment.Tabular);
        _dlClear = DlLink(Loc.T("Clear"), () => { _dlJobs.RemoveAll(j => j.Status is "done" or "failed" or "stopped"); DlSave(); DlRender(); });
        _dlClear.HorizontalAlignment = HorizontalAlignment.Right;
        _dlClear.ToolTip = Loc.T("Empty the list (the files stay where they are)");
        under.Children.Add(_dlTotal);
        under.Children.Add(_dlClear);
        Grid.SetRow(under, 2);
        root.Children.Add(under);

        // the downloads, newest first
        _dlList = new StackPanel { Margin = new Thickness(0, 4, 0, 0) };
        var scroll = _dlScroll = new ScrollViewer { Content = _dlList, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false };
        Grid.SetRow(scroll, 3);
        root.Children.Add(scroll);
        if (_page == DownloadsPage) DlOffer(); else _dlClipboard = 0;
        if (_dlJobs.Count == 0) DlEmpty();
        else
        {
            var list = _dlList;
            void Append(int count)
            {
                foreach (var j in _dlJobs.Where(j => j.Ui == null).Take(count)) list.Children.Add(DlRow(j));
            }
            Append(6 + (int)(offset / 50));
            if (offset > 0) scroll.ScrollToVerticalOffset(offset);
            scroll.ScrollChanged += (_, e) =>
            {
                if (_dlList == list && e.VerticalChange > 0 && scroll.ScrollableHeight - e.VerticalOffset < 125) Append(6);
            };
        }
        _dlPage.Children.Add(root);
        DlPaintTotal();
    }

    /// <summary>A way to take a link: the picked one opens into its name in its colour, the others are quiet icons.</summary>
    Border DlModeChip(string key, string name, string glyph)
    {
        bool on = DlMode == key;
        var color = DlColor(key);
        var icon = DlGlyph(glyph, 12, on ? color : DlSoft);
        var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, Children = { icon } };
        if (on)
        {
            var t = DlText(name, 11, DlInk, FontWeights.SemiBold);
            t.MaxWidth = 76;
            t.ToolTip = name;
            t.Margin = new Thickness(6, 0, 0, 0);
            row.Children.Add(t);
        }
        var b = new Border
        {
            Child = row, Height = 26, MinWidth = 32, Padding = new Thickness(on ? 10 : 0, 0, on ? 11 : 0, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 8), Cursor = Cursors.Hand,
            Background = on ? Frozen(A(color, key == "auto" ? (byte)0x1A : (byte)0x26)) : Brushes.Transparent, ToolTip = on ? null : name,
        };
        if (!on)
        {
            b.MouseEnter += (_, _) => { icon.Foreground = Frozen(color); b.Background = Frozen(A(DlInk, 0x08)); };
            b.MouseLeave += (_, _) => { icon.Foreground = Frozen(DlSoft); b.Background = Brushes.Transparent; };
        }
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (on) return; FeelSound(Services.Sfx.Cue.Tap); _settings.DlKind = key; _settings.Save(); DlRender(); };
        return b;
    }

    /// <summary>The picked way's one choice.</summary>
    Border? DlOption() => DlMode switch
    {
        "audio" => DlCycle(new[] { ("mp3", "MP3"), ("m4a", "M4A") }, () => _settings.DlAudio, v => { _settings.DlAudio = v; _settings.Save(); }, Loc.T("Music as")),
        "images" => DlCycle(new[] { ("large", Loc.T("Large only")), ("all", Loc.T("All sizes")) }, () => _settings.DlLargeImages ? "large" : "all", v => { _settings.DlLargeImages = v == "large"; _settings.Save(); }, Loc.T("Pictures")),
        "page" => DlCycle(new[] { ("pdf", "PDF"), ("html", "HTML") }, () => _settings.DlPage, v => { _settings.DlPage = v; _settings.Save(); }, Loc.T("Pages as")),
        "file" => null,
        _ => DlCycle(DlQualities, () => _settings.DlQuality, v => { _settings.DlQuality = v; _settings.Save(); }, Loc.T("Video quality")),
    };

    (string, string)[] DlQualities => new[] { ("best", Loc.T("Best quality")), ("2160", "4K"), ("1440", "1440p"), ("1080", "1080p"), ("720", "720p"), ("480", "480p") };

    string DlModeHint => DlMode switch
    {
        "video" => Loc.T("A video from YouTube, TikTok, Instagram, X or 1,800 more sites, as an MP4"),
        "audio" => Loc.T("The sound of a video or a song, as an MP3 or M4A with its cover"),
        "images" => Loc.T("Every picture on a page, in a folder named after it"),
        "page" => Loc.T("The page as it looks, saved as a PDF or an HTML file"),
        "file" => Loc.T("Whatever the link points to, as it is"),
        _ => Loc.T("Videos, music, pictures or files: Pixo picks the right way"),
    };

    void DlEmpty()
    {
        if (_dlList == null) return;
        var color = DlColor(DlMode);
        var col = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 10, 0, 0) };
        col.Children.Add(new Border
        {
            Width = 34, Height = 34, CornerRadius = new CornerRadius(_cyber ? 0 : 17), Background = Frozen(A(color, 0x1E)), HorizontalAlignment = HorizontalAlignment.Center,
            Child = DlGlyph(DlGlyphFor(DlMode), 13, color),
        });
        var hint = DlText(DlModeHint, 12, DlSoft);
        hint.TextAlignment = TextAlignment.Center;
        hint.TextWrapping = TextWrapping.Wrap;
        hint.MaxWidth = 300;
        hint.Margin = new Thickness(0, 8, 0, 0);
        col.Children.Add(hint);
        _dlList.Children.Add(col);
    }

    /// <summary>A link on the clipboard that isn't in the list yet: one click downloads it.</summary>
    void DlOffer()
    {
        if (_dlList == null) return;
        if (_dlOffer != null) { _dlList.Children.Remove(_dlOffer); _dlOffer = null; }
        string? clip = null;
        _dlClipboard = GetClipboardSequenceNumber();
        try { if (Clipboard.ContainsText()) clip = Clipboard.GetText().Trim(); } catch { _dlClipboard = 0; }
        if (clip == null || clip.Length > 2000 || !Uri.TryCreate(clip, UriKind.Absolute, out var u) || (u.Scheme != "http" && u.Scheme != "https") || _dlJobs.Any(j => j.Url == clip)) return;
        string link = clip;
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(26) });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.Children.Add(DlGlyph("", 11, DlSoft));
        var t = DlText(string.Format(Loc.T("The link you copied · {0}"), DlHost(link)), 11.5, DlInk);
        Grid.SetColumn(t, 1);
        g.Children.Add(t);
        var go = DlText(Loc.T("Download"), 11, DlInk, FontWeights.SemiBold);
        Grid.SetColumn(go, 2);
        g.Children.Add(go);
        var offer = new Border
        {
            Child = g, Height = 32, Padding = new Thickness(10, 0, 12, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 10), Cursor = Cursors.Hand, Margin = new Thickness(0, 0, 0, 6),
            Background = Brushes.Transparent, BorderBrush = Frozen(A(DlInk, 0x1E)), BorderThickness = new Thickness(1),
        };
        offer.MouseEnter += (_, _) => offer.Background = Frozen(A(DlInk, 0x08));
        offer.MouseLeave += (_, _) => offer.Background = Brushes.Transparent;
        offer.MouseLeftButtonDown += (_, e) => e.Handled = true;
        offer.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); DlStart(link); };
        _dlOffer = offer;
        _dlList.Children.Insert(0, offer);
    }

    // ───────────── pieces ─────────────

    TextBlock DlText(string text, double size, Color color, FontWeight? weight = null) => new()
    {
        Text = text, FontSize = size, Foreground = Frozen(color), FontWeight = weight ?? FontWeights.Normal, FontFamily = ThemeText,
        VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis,
    };

    TextBlock DlGlyph(string glyph, double size, Color color) => new()
    {
        Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = size, Foreground = Frozen(color),
        HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
    };

    TextBlock DlLink(string text, Action act)
    {
        var t = DlText(text, 10.5, DlSoft);
        t.Cursor = Cursors.Hand;
        t.Background = Brushes.Transparent;
        t.MouseEnter += (_, _) => t.Foreground = Frozen(DlInk);
        t.MouseLeave += (_, _) => t.Foreground = Frozen(DlSoft);
        t.MouseLeftButtonDown += (_, e) => e.Handled = true;
        t.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); act(); };
        return t;
    }

    /// <summary>A value that changes with a click (back with a right-click, or the wheel).</summary>
    Border DlCycle((string Key, string Name)[] options, Func<string> get, Action<string> set, string tip)
    {
        int At() => Math.Max(0, Array.FindIndex(options, o => o.Key == get()));
        var value = DlText(options[At()].Name, 11.5, DlInk, FontWeights.Medium);
        var chev = DlGlyph("", 7.5, DlSoft);
        chev.Margin = new Thickness(7, 1, 0, 0);
        var b = new Border
        {
            Child = new Viewbox
            {
                StretchDirection = StretchDirection.DownOnly, MaxWidth = 116,
                Child = new StackPanel { Orientation = Orientation.Horizontal, Children = { value, chev } },
            },
            Height = 30, Padding = new Thickness(11, 0, 10, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 10),
            Background = Frozen(A(DlInk, 0x08)), Cursor = Cursors.Hand, VerticalAlignment = VerticalAlignment.Center, ToolTip = tip,
        };
        void Step(int d) { int i = (At() + d + options.Length) % options.Length; value.Text = options[i].Name; FeelSound(Services.Sfx.Cue.Tap); set(options[i].Key); }
        b.MouseEnter += (_, _) => b.Background = Frozen(A(DlInk, 0x12));
        b.MouseLeave += (_, _) => b.Background = Frozen(A(DlInk, 0x08));
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; Step(1); };
        b.MouseRightButtonUp += (_, e) => { e.Handled = true; Step(-1); };
        b.MouseWheel += (_, e) => { e.Handled = true; Step(e.Delta < 0 ? 1 : -1); };
        return b;
    }

    /// <summary>Where files go: a click picks another folder, a right-click opens it.</summary>
    FrameworkElement DlFolderLink()
    {
        string name = System.IO.Path.GetFileName(DlFolder.TrimEnd('\\'));
        var icon = DlGlyph("", 9.5, DlSoft);
        icon.Margin = new Thickness(0, 1, 6, 0);
        var t = DlText(string.Format(Loc.T("Saves to {0}"), name.Length > 0 ? name : DlFolder), 10.5, DlSoft);
        t.MaxWidth = 220;
        var chev = DlGlyph("", 7, DlSoft);
        chev.Margin = new Thickness(5, 1, 0, 0);
        var row = new StackPanel
        {
            Orientation = Orientation.Horizontal, Background = Brushes.Transparent, Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center,
            Children = { icon, t, chev }, ToolTip = string.Format(Loc.T("Saves to {0} · click for another folder, right-click to open it"), DlFolder),
        };
        row.MouseEnter += (_, _) => { t.Foreground = Frozen(DlInk); icon.Foreground = Frozen(DlInk); };
        row.MouseLeave += (_, _) => { t.Foreground = Frozen(DlSoft); icon.Foreground = Frozen(DlSoft); };
        row.MouseLeftButtonDown += (_, e) => e.Handled = true;
        row.MouseLeftButtonUp += (_, e) => { e.Handled = true; DlPickFolder(); };
        row.MouseRightButtonUp += (_, e) => { e.Handled = true; DlOpen(DlFolder, select: false); };
        return row;
    }

    void DlPickFolder()
    {
        FeelSound(Services.Sfx.Cue.Tap);
        var dlg = new Microsoft.Win32.OpenFolderDialog { Title = Loc.T("Where should downloads go?"), InitialDirectory = Directory.Exists(DlFolder) ? DlFolder : Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) };
        _expandedAt = DateTime.UtcNow.AddMinutes(10); // (the notch stays open while the window is up)
        bool picked = false;
        try { picked = dlg.ShowDialog(this) == true; } catch (Exception ex) { AppLog.Write("downloads: folder: " + ex.Message); }
        _expandedAt = DateTime.UtcNow;
        if (!picked) return;
        _settings.DlFolder = dlg.FolderName;
        _settings.Save();
        DlRender();
    }

    Border DlIconButton(string glyph, string tip, Action act, Color? hot = null)
    {
        var icon = DlGlyph(glyph, 10.5, DlSoft);
        var b = new Border { Width = 26, Height = 26, CornerRadius = new CornerRadius(_cyber ? 0 : 13), Background = Brushes.Transparent, Child = icon, Cursor = Cursors.Hand, ToolTip = tip, Margin = new Thickness(1, 0, 0, 0) };
        b.MouseEnter += (_, _) => { b.Background = Frozen(A(hot ?? DlInk, 0x1C)); icon.Foreground = Frozen(hot ?? DlInk); };
        b.MouseLeave += (_, _) => { b.Background = Brushes.Transparent; icon.Foreground = Frozen(DlSoft); };
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); act(); };
        return b;
    }

    static string DlHost(string url) { try { return new Uri(url).Host.Replace("www.", ""); } catch { return url; } }

    void DlOpen(string path, bool select)
    {
        try
        {
            if (select && (File.Exists(path) || Directory.Exists(path))) System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", $"/select,\"{path}\"") { UseShellExecute = true });
            else if (File.Exists(path) || Directory.Exists(path)) System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(Directory.Exists(path) ? "explorer.exe" : path, Directory.Exists(path) ? $"\"{path}\"" : "") { UseShellExecute = true });
            else { string dir = System.IO.Path.GetDirectoryName(path) ?? DlFolder; Directory.CreateDirectory(dir); System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", $"\"{dir}\"") { UseShellExecute = true }); }
        }
        catch (Exception ex) { AppLog.Write("downloads: open: " + ex.Message); }
    }

    // ───────────── the link box ─────────────

    Border DlLinkBox()
    {
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(32) });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.Children.Add(DlGlyph("", 11, DlSoft));
        var box = new TextBox
        {
            FontFamily = ThemeText, FontSize = 12.5, Foreground = Frozen(DlInk), CaretBrush = Frozen(DlInk), SelectionBrush = Frozen(A(DlInk, 0x60)),
            Background = Brushes.Transparent, BorderThickness = new Thickness(0), Padding = new Thickness(0), FocusVisualStyle = null, VerticalContentAlignment = VerticalAlignment.Center,
        };
        var ghost = DlText(Loc.T("Paste any link"), 12.5, A(DlSoft, 0xC0));
        ghost.IsHitTestVisible = false;
        var field = new Grid { Children = { ghost, box } };
        Grid.SetColumn(field, 1);
        g.Children.Add(field);
        // the page's one main button
        var ink = Color.FromRgb(0x0B, 0x0B, 0x0C);
        var go = new Border
        {
            Child = new StackPanel { Orientation = Orientation.Horizontal, Children = { DlGlyph("", 10.5, ink).Also(t => t.Margin = new Thickness(0, 1, 6, 0)), DlText(Loc.T("Download"), 12, ink, FontWeights.SemiBold) } },
            Height = 26, Padding = new Thickness(12, 0, 12, 0), Margin = new Thickness(6, 0, 4, 0), CornerRadius = new CornerRadius(_cyber ? 0 : 13), Cursor = Cursors.Hand,
            Background = Frozen(_cyber ? CyYellow : Color.FromRgb(0xF2, 0xF2, 0xF2)), Opacity = 0.3,
        };
        void Go()
        {
            if (string.IsNullOrWhiteSpace(box.Text)) return;
            FeelSound(Services.Sfx.Cue.Tap);
            DlStart(box.Text, submitted: true);
        }
        go.MouseLeftButtonDown += (_, e) => e.Handled = true;
        go.MouseLeftButtonUp += (_, e) => { e.Handled = true; Go(); };
        Grid.SetColumn(go, 2);
        g.Children.Add(go);
        box.TextChanged += (_, _) =>
        {
            _dlDraft = box.Text;
            ghost.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            go.BeginAnimation(OpacityProperty, new DoubleAnimation(box.Text.Trim().Length > 0 ? 1 : 0.3, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 150)));
        };
        box.Text = _dlDraft;
        box.CaretIndex = box.Text.Length;
        box.PreviewMouseLeftButtonDown += (_, _) => { _maybeSwipe = false; BeginWorkTyping(box); };
        box.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter) { e.Handled = true; Go(); }
            else if (e.Key == Key.Escape) { e.Handled = true; EndWorkTyping(giveBack: true); }
        };
        var host = new Border { Child = g, Height = 34, CornerRadius = new CornerRadius(_cyber ? 0 : 11), Background = Frozen(A(DlInk, 0x09)), BorderBrush = Frozen(DlEdge), BorderThickness = new Thickness(1), Cursor = Cursors.IBeam };
        box.GotKeyboardFocus += (_, _) => host.BorderBrush = Frozen(A(DlInk, 0x50));
        box.LostKeyboardFocus += (_, _) => host.BorderBrush = Frozen(DlEdge);
        host.MouseLeftButtonDown += (_, e) => { _maybeSwipe = false; BeginWorkTyping(box); box.CaretIndex = box.Text.Length; e.Handled = true; };
        return host;
    }

    // ───────────── the downloads ─────────────

    Grab.Options DlOptions(DlJob job) => new(DlFolder, job.Audio, _settings.DlQuality, _settings.DlAudio,
        job.Mode, _settings.DlPage, _settings.DlLargeImages, _settings.DlPlaylist);

    void DlStart(string text, bool submitted = false)
    {
        string url = text.Trim().Split(new[] { ' ', '\n', '\r', '\t' }, StringSplitOptions.RemoveEmptyEntries).FirstOrDefault() ?? "";
        if (url.Length == 0) return;
        if (!url.Contains("://")) url = "https://" + url;
        if (!Uri.TryCreate(url, UriKind.Absolute, out var u) || (u.Scheme != "http" && u.Scheme != "https"))
        {
            ShowOsd("downloads", "", null, Loc.T("That isn't a link"), text.Length > 60 ? text[..60] + "…" : text, null, glyphBrush: Orange, seconds: 2.4);
            return;
        }
        if (submitted) { _dlDraft = ""; EndWorkTyping(giveBack: true); }
        string mode = DlMode;
        var job = new DlJob { Url = url, Mode = mode, Audio = mode == "audio", Title = DlHost(url), Kind = mode == "auto" ? "file" : mode };
        job.Options = DlOptions(job);
        _dlJobs.Insert(0, job);
        DlRender(showFirst: true);
        if (!ReduceMotion && job.Ui?.Row is { } row)
        {
            var shift = new TranslateTransform(0, -8);
            row.RenderTransform = shift;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            row.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(220)) { EasingFunction = ease });
            shift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-8, 0, TimeSpan.FromMilliseconds(260)) { EasingFunction = ease });
        }
        DlPump();
    }

    /// <summary>Starts the next ones waiting, as many as may run at once.</summary>
    void DlPump()
    {
        int running = _dlJobs.Count(j => j.Status == "running");
        foreach (var j in Enumerable.Reverse(_dlJobs).Where(j => j.Status == "waiting").ToList())
        {
            if (running >= Math.Clamp(_settings.DlAtOnce, 1, 4)) break;
            running++;
            DlRun(j);
        }
    }

    async void DlRun(DlJob job)
    {
        job.Status = "running";
        DlIslandFollow();
        job.Error = "";
        job.St = new Grab.State { Title = job.Title };
        var cts = job.Cts = new CancellationTokenSource();
        DlPaint(job);
        var o = job.Options ??= DlOptions(job);
        try
        {
            job.File = await Task.Run(() => Grab.RunAsync(job.Url, o, st => { job.St = st; DlReport(job); }, cts.Token)); // (the state it reports is the one drawn)
            // Keep the slot occupied while collecting metadata. A thumbnail failure
            // cannot undo a file that Grab has already successfully committed.
            job.Kind = DlKindOf(job.File, job.Mode);
            job.Title = System.IO.Path.GetFileName(job.File);
            // A directory of images can contain thousands of files, sometimes on a network drive.
            (job.Count, job.Size, job.IsFolder) = await Task.Run(() =>
            {
                try
                {
                    if (!Directory.Exists(job.File)) return (0, new FileInfo(job.File).Length, false);
                    long size = 0;
                    int count = 0;
                    foreach (var file in new DirectoryInfo(job.File).EnumerateFiles()) { count++; size += file.Length; }
                    return (count, size, true);
                }
                catch { return (0, 0L, false); }
            });
            var said = job.St;
            job.Duration = said.Duration;
            job.Height = said.Height;
            if (job.Kind is "video" or "audio" && (job.Duration <= 0 || job.Kind == "video" && job.Height <= 0))
            {
                try
                {
                    var (d, h) = await Grab.MediaInfoAsync(job.File, cts.Token);
                    if (job.Duration <= 0) job.Duration = d;
                    if (job.Height <= 0) job.Height = h;
                }
                catch (Exception ex) { AppLog.Write("download metadata: " + ex.GetType().Name); }
            }
            if (!cts.IsCancellationRequested && (job.Thumb.Length == 0 || !File.Exists(job.Thumb)))
            {
                try { job.Thumb = await Grab.ThumbAsync(job.File, said.ThumbUrl, cts.Token) ?? ""; }
                catch (Exception ex) { AppLog.Write("download thumbnail: " + ex.GetType().Name); }
            }
            job.Status = "done";
        }
        catch (OperationCanceledException) { job.Status = "stopped"; }
        catch (Grab.GrabException ex) { job.Status = "failed"; job.Error = Loc.T(ex.Message); }
        catch (Exception ex) { job.Status = "failed"; job.Error = ex is HttpRequestException ? Loc.T("No connection · try again") : ex.Message; AppLog.Write($"downloads ({DlHost(job.Url)}): " + ex.Message); }
        if (job.Status != "done" && job.St.Title.Length > 0) job.Title = job.St.Title;
        job.At = DateTime.Now;
        bool cancelled = cts.IsCancellationRequested;
        job.Cts = null;
        cts.Dispose();
        if (_dlJobs.Contains(job)) DlSave();
        DlPaint(job);
        DlPump();
        DlIslandFollow();
        if (cancelled || !_dlJobs.Contains(job)) return;
        // your choice in Settings → Downloads: it opens, or its folder with it selected (a folder of pictures: opened)
        if (job.Status == "done" && _settings.DlThen is "open" or "folder") DlOpen(job.File, select: _settings.DlThen == "folder");
        if (_settings.DlNotify && job.Status is "done" or "failed" && !(_mode == Mode.Expanded && _page == DownloadsPage))
        {
            string file = job.File;
            ShowOsd("downloads", job.Status == "done" ? DlGlyphFor(job.Kind) : "", null, job.Status == "done" ? Loc.T("Downloaded") : Loc.T("Download failed"),
                job.Status == "done" ? job.Title : job.Error, null, glyphBrush: job.Status == "done" ? Frozen(DlColor(job.Kind)) : Orange, seconds: 5,
                onClick: job.Status == "done" ? () => DlOpen(file, select: true) : null);
        }
    }

    /// <summary>Progress from the worker: drawn soon after (never more than once per frame per download).</summary>
    void DlReport(DlJob job)
    {
        if (Interlocked.Exchange(ref job.Pending, 1) != 0) return;
        _ = PaintSoon();

        async Task PaintSoon()
        {
            await Task.Delay(80).ConfigureAwait(false);
            await Dispatcher.InvokeAsync(() =>
            {
                Interlocked.Exchange(ref job.Pending, 0);
                if (job.Status == "running" && _page == DownloadsPage) DlPaint(job);
            }, System.Windows.Threading.DispatcherPriority.Background);
        }
    }

    /// <summary>Compact byte counts for transfer sizes and speeds.</summary>
    static string DlSize(double bytes) => bytes switch
    {
        < 1024 => $"{bytes:0} B",
        < 1024 * 1024 => $"{bytes / 1024:0} KB",
        < 1024L * 1024 * 1024 => $"{bytes / 1048576:0.#} MB",
        _ => $"{bytes / 1073741824:0.##} GB",
    };

    static string DlTime(double s) => s < 60 ? $"{s:0} s" : s < 3600 ? $"{(int)(s / 60)}:{(int)(s % 60):00}" : $"{(int)(s / 3600)} h {(int)(s % 3600 / 60):00}";

    /// <summary>A download's line: its tile, its name, a line about it, and (running) the bar with its glowing head.</summary>
    Border DlRow(DlJob j)
    {
        var ui = j.Ui = new DlRowParts();
        var g = new Grid { Margin = new Thickness(6, 6, 8, 6) };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(70) });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        ui.Icon = DlGlyph("", 13, DlInk);
        ui.Pic = new Image { Stretch = Stretch.UniformToFill, Opacity = 0, IsHitTestVisible = false };
        RenderOptions.SetBitmapScalingMode(ui.Pic, BitmapScalingMode.HighQuality);
        double tr = _cyber ? 0 : 8;
        ui.Tile = new Border
        {
            Width = 60, Height = 38, CornerRadius = new CornerRadius(tr), Child = new Grid { Children = { ui.Icon, ui.Pic } }, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center,
            Clip = new RectangleGeometry(new Rect(0, 0, 60, 38), tr, tr), // (the picture keeps the rounded corners)
        };
        g.Children.Add(ui.Tile);

        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 10, 0) };
        ui.Title = DlText("", 12, DlInk, FontWeights.SemiBold);
        words.Children.Add(ui.Title);
        ui.Line = DlText("", 11, DlSoft);
        ui.Line.Margin = new Thickness(0, 2, 0, 0);
        System.Windows.Documents.Typography.SetNumeralAlignment(ui.Line, FontNumeralAlignment.Tabular);
        words.Children.Add(ui.Line);

        // the bar: a slim line that fills, a small glowing head at its edge
        ui.Bar = new Grid { Height = 9, Margin = new Thickness(0, 2, 0, 0) };
        ui.Track = new Border { Height = 3, CornerRadius = new CornerRadius(1.5), VerticalAlignment = VerticalAlignment.Center };
        ui.FillScale = new ScaleTransform(0, 1);
        ui.Fill = new Border { Height = 3, CornerRadius = new CornerRadius(1.5), VerticalAlignment = VerticalAlignment.Center, RenderTransform = ui.FillScale, RenderTransformOrigin = new Point(0, 0.5) };
        ui.HeadShift = new TranslateTransform();
        ui.Head = new Grid { Width = 9, Height = 9, HorizontalAlignment = HorizontalAlignment.Left, RenderTransform = ui.HeadShift, IsHitTestVisible = false };
        ui.Bar.Children.Add(ui.Track);
        ui.Bar.Children.Add(ui.Fill);
        ui.Bar.Children.Add(ui.Head);
        ui.Bar.SizeChanged += (_, _) => DlPaintBar(j, animate: false);
        words.Children.Add(ui.Bar);
        Grid.SetColumn(words, 1);
        g.Children.Add(words);

        // the right end: while it runs, the time left (big), then the buttons
        var end = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        ui.Eta = DlText("", 13, DlInk, FontWeights.Medium);
        ui.Eta.VerticalAlignment = VerticalAlignment.Center;
        ui.Eta.Margin = new Thickness(0, 0, 8, 0);
        System.Windows.Documents.Typography.SetNumeralAlignment(ui.Eta, FontNumeralAlignment.Tabular);
        end.Children.Add(ui.Eta);
        ui.Actions = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        end.Children.Add(ui.Actions);
        Grid.SetColumn(end, 2);
        g.Children.Add(end);
        // the speed, under everything: a soft line of the last half minute along the card's bottom
        ui.SpeedArea = new System.Windows.Shapes.Path();
        ui.SpeedLine = new System.Windows.Shapes.Path { StrokeThickness = 1.2, StrokeLineJoin = PenLineJoin.Round };
        ui.Speed = new Canvas { Height = 26, VerticalAlignment = VerticalAlignment.Bottom, IsHitTestVisible = false, ClipToBounds = true, Children = { ui.SpeedArea, ui.SpeedLine } };
        ui.Speed.SizeChanged += (_, _) => DlDrawSpeed(j);
        double cr = _cyber ? 0 : 12;
        var card = new Grid { Children = { ui.Speed, g } };
        ui.Row = new Border
        {
            Child = card, CornerRadius = new CornerRadius(cr), Background = Brushes.Transparent, Margin = new Thickness(0, 0, 0, 4), ToolTip = j.Url,
            BorderThickness = new Thickness(1), BorderBrush = Frozen(A(DlInk, 0x10)),
        };
        ui.Row.SizeChanged += (_, e) => card.Clip = new RectangleGeometry(new Rect(new Size(Math.Max(0, e.NewSize.Width - 2), Math.Max(0, e.NewSize.Height - 2))), cr, cr);
        // the buttons show under the pointer (a running one's Stop always)
        ui.Row.MouseEnter += (_, _) => { ui.Row.Background = Frozen(A(DlInk, 0x0C)); ui.Actions.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 120))); };
        ui.Row.MouseLeave += (_, _) => { ui.Row.Background = DlRowRest(j); if (j.Status is not ("running" or "waiting")) ui.Actions.BeginAnimation(OpacityProperty, new DoubleAnimation(0.72, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 160))); };
        ui.Actions.Opacity = j.Status is "running" or "waiting" ? 1 : 0;
        // done: a click opens it, a drag (up or down) takes it into any app or folder; sideways still turns the page
        ui.Row.PreviewMouseLeftButtonDown += (_, e) => { ui.Down = e.GetPosition(this); ui.Dragged = false; };
        ui.Row.PreviewMouseMove += (_, e) =>
        {
            if (j.Status != "done" || e.LeftButton != MouseButtonState.Pressed || _swiping || _dragOut || !(File.Exists(j.File) || Directory.Exists(j.File))) return;
            var at = e.GetPosition(this);
            double dx = at.X - ui.Down.X, dy = at.Y - ui.Down.Y;
            if (Math.Abs(dy) < 8 || Math.Abs(dy) < Math.Abs(dx)) return;
            _dragOut = true;
            _maybeSwipe = false;
            ui.Dragged = true;
            try { DragDrop.DoDragDrop(ui.Row, new DataObject(DataFormats.FileDrop, new[] { j.File }), DragDropEffects.Copy | DragDropEffects.Move); }
            catch { }
            finally { _dragOut = false; }
            e.Handled = true;
        };
        ui.Row.MouseLeftButtonUp += (_, e) =>
        {
            if (ui.Dragged || j.Status != "done" || _swiping) return;
            e.Handled = true;
            FeelSound(Services.Sfx.Cue.Tap);
            DlOpen(j.File, select: false);
        };
        DlPaint(j);
        return ui.Row;
    }

    Brush DlRowRest(DlJob j) => j.Status == "running" ? Frozen(A(DlColor(j.Kind), 0x0A)) : Frozen(A(DlInk, 0x05));

    /// <summary>The speed line: a smooth curve of the last readings (one each half second), newest at the right, over a soft fill.</summary>
    void DlDrawSpeed(DlJob j)
    {
        var ui = j.Ui;
        if (ui == null) return;
        double w = ui.Speed.ActualWidth, h = ui.Speed.ActualHeight;
        if (w <= 0 || ui.Speeds.Count < 2 || j.Status != "running") { ui.SpeedLine.Data = ui.SpeedArea.Data = null; return; }
        const int n = 60;
        double step = w / (n - 1), top = Math.Max(1, ui.Speeds.Max()) * 1.2;
        var pts = ui.Speeds.Select((v, i) => new Point(w - (ui.Speeds.Count - 1 - i) * step, h - 1 - (h - 4) * Math.Clamp(v / top, 0, 1))).ToList();
        var line = new StreamGeometry();
        using (var c = line.Open())
        {
            c.BeginFigure(pts[0], false, false);
            for (int i = 0; i < pts.Count - 1; i++)
            {
                Point p0 = pts[Math.Max(0, i - 1)], p1 = pts[i], p2 = pts[i + 1], p3 = pts[Math.Min(pts.Count - 1, i + 2)];
                c.BezierTo(new Point(p1.X + (p2.X - p0.X) / 6, p1.Y + (p2.Y - p0.Y) / 6), new Point(p2.X - (p3.X - p1.X) / 6, p2.Y - (p3.Y - p1.Y) / 6), p2, true, true);
            }
        }
        line.Freeze();
        var area = new PathGeometry();
        area.AddGeometry(line);
        area.Figures[0].Segments.Add(new LineSegment(new Point(pts[^1].X, h + 1), false));
        area.Figures[0].Segments.Add(new LineSegment(new Point(pts[0].X, h + 1), false));
        area.Figures[0].IsClosed = true;
        area.Freeze();
        var color = DlColor(j.St.File.Length > 0 ? DlKindOf(j.St.File, j.Mode) : j.Kind);
        ui.SpeedLine.Data = line;
        ui.SpeedLine.Stroke = Frozen(A(color, 0x90));
        ui.SpeedArea.Data = area;
        ui.SpeedArea.Fill = Frozen(new LinearGradientBrush(A(color, 0x2C), A(color, 0x00), 90));
    }

    void DlPaint(DlJob j)
    {
        var ui = j.Ui;
        if (ui == null) { DlPaintTotal(); return; }
        var st = j.St;
        string kind = j.Status == "running" && st.File.Length > 0 ? DlKindOf(st.File, j.Mode) : j.Kind;
        var color = j.Status == "failed" ? DlWarn : DlColor(kind);
        bool quiet = j.Status is "waiting" or "stopped";
        // the picture: the site's while it downloads, the file's after
        if (j.Thumb.Length == 0 && j.Status == "running" && st.ThumbUrl.Length > 0 && !j.ThumbAsked) DlEarlyThumb(j, st.ThumbUrl);
        if (j.Status == "done" && !j.ThumbAsked && (j.Thumb.Length == 0 || j.Duration <= 0 && j.Kind is "video" or "audio") && (File.Exists(j.File) || Directory.Exists(j.File))) DlBackfill(j);
        DlShowPic(j);
        ui.Row.Cursor = j.Status == "done" ? Cursors.Hand : null;
        ui.Icon.Text = j.Status == "failed" ? "\uE783" : DlGlyphFor(kind);
        ui.Icon.Foreground = Frozen(quiet ? DlSoft : color);
        ui.Tile.Background = Frozen(A(quiet ? DlInk : color, 0x1E));
        ui.Title.Text = j.Status == "running" && st.Title.Length > 0 ? st.Title : j.Title;
        bool gone = j.Status == "done" && j.File.Length > 0 && !File.Exists(j.File) && !Directory.Exists(j.File);
        ui.Title.Foreground = Frozen(gone ? DlSoft : DlInk);
        if (!ui.Row.IsMouseOver) ui.Row.Background = DlRowRest(j);

        bool running = j.Status == "running";
        ui.Bar.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        ui.Line.Foreground = Frozen(j.Status == "failed" ? DlWarn : DlSoft);
        if (running)
        {
            ui.Track.Background = Frozen(A(color, 0x24));
            ui.Fill.Background = Frozen(color);
            if (ui.Head.Children.Count == 0)
            {
                ui.Head.Children.Add(new Ellipse { Width = 9, Height = 9, Fill = Frozen(A(color, 0x55)) });
                ui.Head.Children.Add(new Ellipse { Width = 5, Height = 5, Fill = Frozen(Color.FromRgb(0xFF, 0xFF, 0xFF)), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center });
            }
            var parts = new List<string>();
            if (st.Stage == "join") parts.Add(Loc.T("Joining picture and sound…"));
            else if (st.Stage == "audio") parts.Add(string.Format(Loc.T("Making the {0}…"), _settings.DlAudio.ToUpperInvariant()));
            else if (st.Stage == "page") parts.Add(Loc.T("Drawing the page…"));
            else if (st.Stage == "read") parts.Add(Loc.T("Reading the page…"));
            else
            {
                if (j.Mode == "images" && st.Total > 0) parts.Add(string.Format(Loc.T("{0} of {1} pictures"), st.Done, st.Total));
                else
                {
                    if (st.Fraction >= 0) parts.Add($"{st.Fraction * 100:0}%");
                    if (st.Done > 0) parts.Add(st.Total > 0 ? $"{DlSize(st.Done)} of {DlSize(st.Total)}" : DlSize(st.Done));
                }
                if (st.Speed > 0) parts.Add(DlSize(st.Speed) + "/s");
            }
            ui.Line.Text = parts.Count > 0 ? string.Join("  ·  ", parts) : Loc.T("Starting…");
            // the time left, big at the right end; "left" in small under the pointer's tooltip
            ui.Eta.Text = st.Eta > 0 && j.Mode != "images" && st.Stage is not ("join" or "audio" or "page" or "read") ? DlTime(st.Eta) : "";
            ui.Eta.ToolTip = ui.Eta.Text.Length > 0 ? string.Format(Loc.T("{0} left"), ui.Eta.Text) : null;
            ui.Eta.Foreground = Frozen(color);
            ui.Speed.Visibility = Visibility.Visible;
            if ((DateTime.UtcNow - ui.SpeedAt).TotalMilliseconds >= 500 && st.Speed >= 0)
            {
                ui.SpeedAt = DateTime.UtcNow;
                ui.Speeds.Add(Math.Max(0, st.Speed));
                if (ui.Speeds.Count > 60) ui.Speeds.RemoveAt(0);
                DlDrawSpeed(j);
            }
            DlPaintBar(j, animate: true);
        }
        else
        {
            ui.Eta.Text = "";
            ui.Speed.Visibility = Visibility.Collapsed;
            string when = j.At.ToString(j.At.Date == DateTime.Today ? "t" : "d MMM", System.Globalization.CultureInfo.CurrentCulture);
            ui.Line.Text = j.Status switch
            {
                "waiting" => Loc.T("Waiting its turn"),
                "stopped" => Loc.T("Stopped"),
                "failed" => j.Error,
                _ when gone => Loc.T("Moved or deleted since"),
                _ => string.Join("  ·  ", new[]
                {
                    (j.IsFolder ??= Directory.Exists(j.File)) ? string.Format(Loc.T("{0} pictures"), j.Count) : System.IO.Path.GetExtension(j.File).TrimStart('.').ToUpperInvariant(),
                    j.Kind == "video" && j.Height > 0 ? (j.Height >= 2160 ? "4K" : $"{j.Height}p") : "",
                    j.Duration > 0 ? DlLength(j.Duration) : "",
                    j.Size > 0 ? DlSize(j.Size) : "", DlHost(j.Url),
                }.Where(s => s.Length > 0)),
            };
            ui.Line.ToolTip = ui.Line.Text;
            ui.Row.ToolTip = j.Status == "done" ? $"{j.File}\n{j.Url}\n{when}" : j.Url;
        }

        // the buttons change only with the state
        if (ui.ActionsFor != j.Status)
        {
            ui.Actions.BeginAnimation(OpacityProperty, null);
            ui.ActionsFor = j.Status;
            ui.Actions.Children.Clear();
            Action dismiss = () => DlDismiss(j);
            switch (j.Status)
            {
                case "waiting":
                case "running":
                    ui.Actions.Children.Add(DlIconButton("", Loc.T("Stop"), () => { if (j.Cts != null) j.Cts.Cancel(); else { j.Status = "stopped"; DlPaint(j); DlSave(); } }, DlWarn));
                    ui.Actions.Opacity = 1;
                    break;
                case "done":
                    ui.Actions.Children.Add(DlIconButton("", Loc.T("Open"), () => DlOpen(j.File, select: false), color));
                    ui.Actions.Children.Add(DlIconButton("", Loc.T("Show in its folder"), () => DlOpen(j.File, select: true)));
                    ui.Actions.Children.Add(DlIconButton("", Loc.T("Remove from the list (the file stays)"), dismiss));
                    ui.Actions.Opacity = ui.Row.IsMouseOver ? 1 : 0.72;
                    break;
                default:
                    ui.Actions.Children.Add(DlIconButton("", Loc.T("Try again"), () => { j.Options = DlOptions(j); j.Status = "waiting"; DlPaint(j); DlPump(); }, color));
                    ui.Actions.Children.Add(DlIconButton("", Loc.T("Remove from the list"), dismiss));
                    ui.Actions.Opacity = ui.Row.IsMouseOver ? 1 : 0.72;
                    break;
            }
        }
        DlPaintTotal();
    }

    static string DlLength(double s) => s >= 3600 ? $"{(int)(s / 3600)}:{(int)(s % 3600 / 60):00}:{(int)(s % 60):00}" : $"{(int)(s / 60)}:{(int)(s % 60):00}";

    /// <summary>The site's picture while it downloads (fetched once, off the screen's thread).</summary>
    async void DlEarlyThumb(DlJob j, string url)
    {
        j.ThumbAsked = true;
        string? t = await Task.Run(() => Grab.ThumbAsync(j.Url, url, CancellationToken.None));
        if (t != null && j.Thumb.Length == 0) { j.Thumb = t; DlShowPic(j); }
    }

    /// <summary>An entry kept from before pictures and lengths were noted: both are read from its file, once.</summary>
    async void DlBackfill(DlJob j)
    {
        j.ThumbAsked = true;
        if (j.Kind is "video" or "audio" && j.Duration <= 0)
        {
            var (d, h) = await Grab.MediaInfoAsync(j.File, CancellationToken.None);
            j.Duration = d;
            if (j.Height <= 0) j.Height = h;
        }
        if (j.Thumb.Length == 0) j.Thumb = await Task.Run(() => Grab.ThumbAsync(j.File, "", CancellationToken.None)) ?? "";
        DlSave();
        DlPaint(j);
    }

    /// <summary>A download's picture in its tile: read once (small, off the screen's thread), then faded in.</summary>
    async void DlShowPic(DlJob j)
    {
        var ui = j.Ui;
        if (ui == null || j.Thumb.Length == 0 || j.Status == "failed") { if (ui != null) { ui.Pic.Source = null; ui.Pic.Opacity = 0; } return; }
        string path = j.Thumb;
        if (_dlPics.TryGetValue(path, out var known))
        {
            if (!ReferenceEquals(ui.Pic.Source, known)) { ui.Pic.Source = known; ui.Pic.BeginAnimation(OpacityProperty, null); ui.Pic.Opacity = 1; }
            return;
        }
        if (ui.Pic.Tag as string == path) return;
        ui.Pic.Tag = path;
        ImageSource? pic = await Task.Run<ImageSource?>(() =>
        {
            try
            {
                if (!File.Exists(path)) return null;
                var b = new BitmapImage();
                b.BeginInit();
                b.UriSource = new Uri(path);
                b.DecodePixelWidth = 96;
                b.CacheOption = BitmapCacheOption.OnLoad;
                b.EndInit();
                b.Freeze();
                return b;
            }
            catch { return null; }
        });
        if (pic == null) { ui.Pic.Tag = null; return; }
        if (_dlPics.Count >= 200) _dlPics.Clear();
        _dlPics[path] = pic;
        if (j.Ui != ui || j.Thumb != path) return;
        ui.Pic.Source = pic;
        ui.Pic.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 240)));
    }

    /// <summary>An entry leaves the list: it fades and folds away (the file stays).</summary>
    void DlDismiss(DlJob j)
    {
        j.Cts?.Cancel();
        var row = j.Ui?.Row;
        void Gone()
        {
            _dlJobs.Remove(j);
            DlSave();
            if (_dlJobs.Count == 0) { DlRender(); return; }
            if (j.Ui != null) _dlList?.Children.Remove(j.Ui.Row);
            j.Ui = null;
            if (_dlList != null && _dlJobs.FirstOrDefault(x => x.Ui == null) is { } next) _dlList.Children.Add(DlRow(next));
            DlPaintTotal();
        }
        if (row == null || ReduceMotion) { Gone(); return; }
        row.IsHitTestVisible = false;
        var ease = new CubicEase { EasingMode = EasingMode.EaseInOut };
        row.BeginAnimation(OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(140)));
        var fold = new DoubleAnimation(row.ActualHeight, 0, TimeSpan.FromMilliseconds(200)) { BeginTime = TimeSpan.FromMilliseconds(100), EasingFunction = ease };
        fold.Completed += (_, _) => Gone();
        row.BeginAnimation(MaxHeightProperty, fold);
    }

    // ───────────── the closed notch ─────────────

    /// <summary>Pixo's own downloads running now (they join the browser's in the notch's download activity).</summary>
    int PixoDownloading => _dlJobs.Count(j => j.Status == "running");

    /// <summary>All downloads at once, the browser's and Pixo's: how many, how far the first one is, how fast all go.</summary>
    int DownloadsNow => _files.ActiveDownloads + PixoDownloading;
    double? DownloadShareNow => _dlJobs.FirstOrDefault(j => j.Status == "running" && j.St.Fraction >= 0) is { } first ? first.St.Fraction : _files.Items.FirstOrDefault()?.Progress;
    double DownloadSpeedNow => _files.BytesPerSecond + _dlJobs.Where(j => j.Status == "running").Sum(j => Math.Max(0, j.St.Speed));
    double DownloadBytesNow => _files.ActiveBytes + _dlJobs.Where(j => j.Status == "running").Sum(j => Math.Max(0, j.St.Done));

    /// <summary>While Pixo downloads, the closed notch shows it (its ring and its %), refreshed twice a second.</summary>
    void DlIslandFollow()
    {
        RefreshBase();
        if (PixoDownloading == 0) { _dlIsland?.Stop(); return; }
        if (_dlIsland == null)
        {
            _dlIsland = new System.Windows.Threading.DispatcherTimer(System.Windows.Threading.DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(500) };
            _dlIsland.Tick += (_, _) =>
            {
                if (PixoDownloading == 0) { _dlIsland.Stop(); return; }
                if (_mode == Mode.Activity) UpdateActivityContent();
                if (_slotLShown == LiveActivity.Download || _secondShown == LiveActivity.Download || _slotRThird == LiveActivity.Download) UpdateSecond();
            };
        }
        _dlIsland.Start();
    }

    /// <summary>The fill and its head: moved, never laid out again (a scale and a slide).</summary>
    void DlPaintBar(DlJob j, bool animate)
    {
        var ui = j.Ui;
        if (ui == null || ui.Bar.ActualWidth <= 0) return;
        var st = j.St;
        double f = st.Stage is "join" or "audio" ? 1 : Math.Max(0, st.Fraction);
        double w = ui.Bar.ActualWidth;
        double x = Math.Clamp(w * f - 4.5, 0, Math.Max(0, w - 9));
        ui.Head.Visibility = st.Fraction >= 0 || st.Stage is "join" or "audio" ? Visibility.Visible : Visibility.Hidden;
        if (!animate || ReduceMotion)
        {
            ui.FillScale.BeginAnimation(ScaleTransform.ScaleXProperty, null); ui.FillScale.ScaleX = f;
            ui.HeadShift.BeginAnimation(TranslateTransform.XProperty, null); ui.HeadShift.X = x;
            return;
        }
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        ui.FillScale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(f, TimeSpan.FromMilliseconds(360)) { EasingFunction = ease });
        ui.HeadShift.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(x, TimeSpan.FromMilliseconds(360)) { EasingFunction = ease });
    }

    /// <summary>Under the ways: the total speed while any runs, Clear once nothing does.</summary>
    void DlPaintTotal()
    {
        if (_dlTotal == null) return;
        var running = _dlJobs.Where(j => j.Status == "running").ToList();
        double speed = running.Sum(j => Math.Max(0, j.St.Speed));
        _dlTotal.Text = running.Count == 0 ? "" : speed > 0 ? $"↓ {DlSize(speed)}/s" : string.Format(Loc.T("{0} downloading"), running.Count);
        _dlTotal.Visibility = running.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        if (_dlClear != null) _dlClear.Visibility = running.Count == 0 && _dlJobs.Any(j => j.Status is "done" or "failed" or "stopped") ? Visibility.Visible : Visibility.Collapsed;
    }
}
