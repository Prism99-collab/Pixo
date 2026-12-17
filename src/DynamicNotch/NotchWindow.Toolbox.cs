using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Toolbox page: drop a file (or pick one, or use what you copied) and it offers only what fits it. Pictures get
/// smaller, resized, turned, cleaned or changed into PNG, JPG, WebP, an icon or a PDF; videos become MP4, smaller, an
/// MP3 or a GIF; sound becomes MP3 or WAV or evens out; PDFs join, split, turn, become pictures or give their text;
/// text is tidied, re-cased, counted, turned into Base64 or a QR code; any file is zipped or fingerprinted. All of it
/// on this PC (Services/Toolbox). The original is never touched: the result lands beside it, and the bar at the bottom
/// opens it, shows it in its folder, or lets you drag it into any app.
/// </summary>
public partial class NotchWindow
{
    const int ToolboxPage = 16;

    Grid? _tbPage;
    Grid? _tbBody;
    Border? _tbBar, _tbBarFill, _tbDropCard;
    TextBlock? _tbBarText;
    StackPanel? _tbBarButtons;
    readonly List<string> _tbFiles = new();
    string? _tbText;                 // copied text, when that's what you're working on
    Toolbox.Act? _tbAsking;          // an action waiting for its choice (a size, a side, a case)
    CancellationTokenSource? _tbRun;
    string? _tbRunning;              // the action being made, by key
    Toolbox.Done? _tbDone;
    string? _tbError;
    readonly List<(string Path, string Note)> _tbRecent = new();
    string? _tbCopyLater;            // a text result waiting for its Copy button (when it isn't copied at once)
    bool _tbBuilt;
    string _tbRunLabel = "";
    double? _tbFraction;
    sealed record TbDetails(Toolbox.Kind Kind, List<Toolbox.Act> Actions, string Name, string Meta, bool HasMedia);
    Task<TbDetails>? _tbDetails;
    Task<(ImageSource? Image, bool Thumb)>? _tbPreview;
    int _tbVersion;

    Color TbInk => Skin.Lit;
    Color TbSoft => Skin.Label;
    Color TbLine => Skin.Line;
    Color TbAcc => _cyber ? CyCyan : Skin.Accent;
    double TbR(double r) => _cyber ? 0 : r;
    static readonly Color TbGood = Color.FromRgb(0x4C, 0xC3, 0x8A), TbWarn = Color.FromRgb(0xF0, 0xB2, 0x4A);

    Grid BuildToolboxPage()
    {
        _tbPage = new Grid { Width = PageWidth, Height = 216, AllowDrop = true, Background = Brushes.Transparent };
        _tbPage.DragEnter += TbDragOver;
        _tbPage.DragOver += TbDragOver;
        _tbPage.DragLeave += (_, _) => TbDropLit(false);
        _tbPage.Drop += TbDrop;
        // what was made before Pixo last closed (when it's kept)
        if (_settings.ToolboxKeep)
            foreach (var line in _settings.ToolboxRecent.Take(6))
                if (line.Split('\t') is [var p, var n] && p.Length > 0) _tbRecent.Add((p, n));
        return _tbPage;
    }

    static int TbLevel(string quality) => quality switch { "small" => 0, "best" => 2, _ => 1 };

    /// <summary>"Tidy JSON copied" → "Tidy JSON" (not copied yet: the Copy button is there).</summary>
    static string TbUncopied(string note) =>
        note.StartsWith("Copied · ") ? note["Copied · ".Length..] : note.EndsWith(" copied") ? note[..^" copied".Length] : note;

    void TbSaveRecent()
    {
        var keep = _settings.ToolboxKeep ? _tbRecent.Select(r => r.Path + "\t" + r.Note.Replace('\t', ' ')).ToList() : new List<string>();
        if (keep.SequenceEqual(_settings.ToolboxRecent)) return;
        _settings.ToolboxRecent = keep;
        _settings.Save();
    }

    void TbForgetRecent()
    {
        _tbRecent.Clear();
        TbSaveRecent();
        TbRender();
    }

    /// <summary>Settings → Toolbox changed something: the list kept or forgotten, the page drawn again.</summary>
    internal void PrefToolboxChanged(bool forget = false)
    {
        if (forget) _tbRecent.Clear();
        TbSaveRecent();
        if (_tbBuilt && _tbRunning == null) TbRender(); // (a job being made keeps its bar; the next drawing picks the change up)
    }

    (string Style, uint Clip) _emptyToolbox;
    (string, uint) ToolboxKey => ($"{Skin.Key}|{_accent}|{Loc.Lang}", _settings.ToolboxOfferCopied ? GetClipboardSequenceNumber() : uint.MaxValue);

    void OnToolboxShown()
    {
        // (a file named in DYNAMICNOTCH_TOOLBOX: the developer's preview opens with it)
        if (!_tbBuilt && Environment.GetEnvironmentVariable("DYNAMICNOTCH_TOOLBOX") is { Length: > 0 } dev)
            _tbFiles.AddRange(dev.Split('|').Where(p => File.Exists(p) || Directory.Exists(p)));
        if (_tbBuilt && _tbFiles.Count == 0 && _tbText == null && _tbRecent.Count == 0 &&
            _tbRunning == null && _tbDone == null && _tbError == null && _emptyToolbox.Clip != 0 && _emptyToolbox == ToolboxKey) return;
        _tbBuilt = true;
        if (_tbRunning == null && _tbFiles.Count > 0) { _tbDetails = null; _tbPreview = null; }
        TbRender();
    }

    // ───────────────────────────── what you're working on ─────────────────────────────

    void TbUse(IEnumerable<string> files, string? text)
    {
        _tbRun?.Cancel();
        _tbVersion++;
        _tbDetails = null;
        _tbPreview = null;
        _tbCopyLater = null;
        _tbFiles.Clear();
        _tbFiles.AddRange(files.Where(p => File.Exists(p) || Directory.Exists(p)).Distinct(StringComparer.OrdinalIgnoreCase).Take(200));
        _tbText = _tbFiles.Count == 0 && !string.IsNullOrEmpty(text) ? text : null;
        _tbAsking = null;
        _tbDone = null;
        _tbError = null;
        FeelSound(Services.Sfx.Cue.Pick);
        TbRender();
    }

    void TbClear()
    {
        _tbRun?.Cancel();
        _tbVersion++;
        _tbDetails = null;
        _tbPreview = null;
        _tbCopyLater = null;
        _tbFiles.Clear();
        _tbText = null;
        _tbAsking = null;
        _tbDone = null;
        _tbError = null;
        FeelSound(Services.Sfx.Cue.Tap);
        TbRender();
    }

    void TbDragOver(object sender, DragEventArgs e)
    {
        bool ok = e.Data.GetDataPresent(DataFormats.FileDrop) || e.Data.GetDataPresent(DataFormats.UnicodeText);
        e.Effects = ok ? DragDropEffects.Copy : DragDropEffects.None;
        e.Handled = true;
        TbDropLit(ok);
    }

    void TbDrop(object sender, DragEventArgs e)
    {
        e.Handled = true;
        TbDropLit(false);
        if (_tbRunning != null) return; // (a result being made isn't dropped from under you)
        if (e.Data.GetData(DataFormats.FileDrop) is string[] files && files.Length > 0) TbUse(files, null);
        else if (e.Data.GetData(DataFormats.UnicodeText) is string t && t.Trim().Length > 0) TbUse(Array.Empty<string>(), t);
    }

    bool _tbLit;
    void TbDropLit(bool on)
    {
        if (_tbLit == on) return;
        _tbLit = on;
        if (_tbDropCard == null) return;
        _tbDropCard.BorderBrush = Frozen(on ? A(TbAcc, 0xB0) : A(TbInk, 0x14));
        _tbDropCard.Background = Frozen(on ? A(TbAcc, 0x14) : A(TbInk, 0x06));
    }

    void TbPick()
    {
        var dlg = new Microsoft.Win32.OpenFileDialog { Multiselect = true, Title = Loc.T("Pick files for the Toolbox") };
        if (dlg.ShowDialog(this) == true && dlg.FileNames.Length > 0) TbUse(dlg.FileNames, null);
    }

    /// <summary>What's on the clipboard that the page can work on: files, a picture, or text (null: nothing).</summary>
    string? TbCopiedKind()
    {
        try
        {
            if (Clipboard.ContainsFileDropList()) return Clipboard.GetFileDropList().Count == 1 ? "Use the copied file" : "Use the copied files";
            if (Clipboard.ContainsImage()) return "Use the copied picture";
            if (Clipboard.ContainsText() && Clipboard.GetText().Trim().Length > 0) return "Use the copied text";
        }
        catch { _emptyToolbox = default; } // retry if another app held the clipboard
        return null;
    }

    void TbUseCopied()
    {
        try
        {
            if (Clipboard.ContainsFileDropList()) { TbUse(Clipboard.GetFileDropList().Cast<string>().ToArray(), null); return; }
            if (Clipboard.ContainsImage() && Clipboard.GetImage() is BitmapSource img)
            {
                // the picture is kept in Pixo's temporary folder; what's made from it goes to Downloads
                string dir = Path.Combine(Path.GetTempPath(), "Pixo Toolbox");
                Directory.CreateDirectory(dir);
                string path = Toolbox.FreeName(dir, "Copied picture", ".png");
                var enc = new PngBitmapEncoder();
                enc.Frames.Add(BitmapFrame.Create(img));
                using (var fs = File.Create(path)) enc.Save(fs);
                TbUse(new[] { path }, null);
                return;
            }
            if (Clipboard.ContainsText()) TbUse(Array.Empty<string>(), Clipboard.GetText());
        }
        catch (Exception ex) { AppLog.Write("toolbox: clipboard: " + ex.Message); _tbError = Loc.T("The clipboard is busy: try again"); TbRender(); }
    }

    // ───────────────────────────── drawing ─────────────────────────────

    void TbRender()
    {
        if (_tbPage == null) return;
        _emptyToolbox = _tbFiles.Count == 0 && _tbText == null ? ToolboxKey : default;
        _tbPage.Children.Clear();
        _tbDropCard = null;
        _tbLit = false;
        var root = new Grid { Margin = _cyber ? new Thickness(20, 4, 20, 6) : PageInset(4, 6) };
        root.RowDefinitions.Add(new RowDefinition());
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        _tbBody = new Grid();
        root.Children.Add(_tbBody);
        if (_tbFiles.Count == 0 && _tbText == null) TbEmpty(_tbBody); else TbLoaded(_tbBody);
        var bar = TbResultBar();
        Grid.SetRow(bar, 1);
        root.Children.Add(bar);
        _tbPage.Children.Add(root);
        if (_tbRunning != null) TbProgress(_tbRunLabel, _tbFraction);
    }

    /// <summary>Nothing yet: one card to drop on, two ways in without dragging, and what you made lately.</summary>
    void TbEmpty(Grid host)
    {
        var card = new Border
        {
            CornerRadius = new CornerRadius(TbR(14)), BorderThickness = new Thickness(1), Padding = new Thickness(14, 10, 14, 10),
            BorderBrush = Frozen(A(TbInk, 0x20)), Background = Frozen(A(TbInk, 0x09)),
        };
        _tbDropCard = card;
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        g.RowDefinitions.Add(new RowDefinition());
        var mark = new Border
        {
            Width = 40, Height = 40, CornerRadius = new CornerRadius(TbR(12)), Background = Frozen(A(TbAcc, 0x20)), BorderBrush = Frozen(A(TbAcc, 0x44)), BorderThickness = new Thickness(1),
            VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 2, 14, 0),
            Child = new TextBlock { Text = "\uE8B5", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 18, Foreground = Frozen(Lighten(TbAcc, 0.4)), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
        };
        g.Children.Add(mark);
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Top };
        words.Children.Add(TbText(Loc.T("Drop a file here"), 16, TbInk, FontWeights.SemiBold));
        words.Children.Add(TbText(Loc.T("Pictures, videos, sound, PDFs, text or a zip. It all stays on this PC"), 11.5, TbSoft).Also(t => { t.MaxWidth = 254; t.HorizontalAlignment = HorizontalAlignment.Left; t.TextWrapping = TextWrapping.Wrap; t.Margin = new Thickness(0, 3, 0, 0); }));
        Grid.SetColumn(words, 1);
        g.Children.Add(words);

        var ways = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 10, 0, 0), VerticalAlignment = VerticalAlignment.Top };
        ways.Children.Add(TbButton(Loc.T("Pick files"), "\uE8E5", primary: true, TbPick));
        if (_settings.ToolboxOfferCopied && TbCopiedKind() is { } copied) ways.Children.Add(TbButton(Loc.T(copied), "\uE77F", primary: false, TbUseCopied).Also(b => b.Margin = new Thickness(6, 0, 0, 0)));
        var fit = new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, Child = ways };
        Grid.SetRow(fit, 1);
        Grid.SetColumn(fit, 1);
        g.Children.Add(fit);

        if (_tbRecent.RemoveAll(r => !r.Path.StartsWith(@"\\") && !File.Exists(r.Path) && !Directory.Exists(r.Path)) > 0) TbSaveRecent();
        bool recent = _settings.ToolboxShowRecent && _tbRecent.Count > 0;
        if (recent)
        {
            var list = new StackPanel { Margin = new Thickness(0, 6, 0, 0), VerticalAlignment = VerticalAlignment.Bottom };
            var head = new Grid { Margin = new Thickness(2, 0, 0, 3) };
            head.Children.Add(TbText(Loc.T("Made lately"), 10, TbSoft).Also(t => t.VerticalAlignment = VerticalAlignment.Center));
            // the list goes (the files stay where they are)
            var clear = TbText(Loc.T("Clear list"), 10, TbSoft).Also(t => t.VerticalAlignment = VerticalAlignment.Center);
            var clearHit = new Border
            {
                Child = clear, Padding = new Thickness(6, 1, 6, 2), Margin = new Thickness(0, -2, -4, -2), CornerRadius = new CornerRadius(TbR(5)), Background = Brushes.Transparent,
                Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Right, ToolTip = Loc.T("Forget this list (the files stay)"),
            };
            clearHit.MouseEnter += (_, _) => { clearHit.Background = Frozen(A(TbInk, 0x0E)); clear.Foreground = Frozen(TbInk); };
            clearHit.MouseLeave += (_, _) => { clearHit.Background = Brushes.Transparent; clear.Foreground = Frozen(TbSoft); };
            clearHit.MouseLeftButtonDown += (_, e) => e.Handled = true;
            clearHit.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Clear); TbForgetRecent(); };
            head.Children.Add(clearHit);
            list.Children.Add(head);
            var history = new StackPanel();
            foreach (var (path, note) in _tbRecent) history.Children.Add(TbRecentRow(path, note));
            list.Children.Add(new ScrollViewer { Content = history, MaxHeight = 44, Focusable = false,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled });
            Grid.SetRow(list, 2);
            Grid.SetColumnSpan(list, 2);
            g.Children.Add(list);
        }
        // (alone, the words and buttons sit in the middle of the card; with recent results they keep to the top)
        g.VerticalAlignment = recent ? VerticalAlignment.Stretch : VerticalAlignment.Center;
        card.Child = new ScrollViewer { Content = g, VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false, VerticalContentAlignment = VerticalAlignment.Center };
        host.Children.Add(card);
        TbEnter(card);
    }

    Border TbRecentRow(string path, string note)
    {
        var row = new Grid { Height = 22 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(20) });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        bool folder = Directory.Exists(path);
        row.Children.Add(new TextBlock { Text = folder ? "\uE8B7" : "\uE8A5", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 10, Foreground = Frozen(TbSoft), VerticalAlignment = VerticalAlignment.Center });
        var t = TbText(note, 10.5, A(TbInk, 0xD0));
        t.TextTrimming = TextTrimming.CharacterEllipsis;
        Grid.SetColumn(t, 1);
        row.Children.Add(t);
        var b = new Border { Child = row, Padding = new Thickness(6, 0, 6, 0), CornerRadius = new CornerRadius(TbR(6)), Background = Brushes.Transparent, Cursor = Cursors.Hand, ToolTip = path };
        b.MouseEnter += (_, _) => { b.Background = Frozen(A(TbInk, 0x0A)); t.Foreground = Frozen(TbInk); };
        b.MouseLeave += (_, _) => { b.Background = Brushes.Transparent; t.Foreground = Frozen(A(TbInk, 0xD0)); };
        TbDraggable(b, new[] { path }, () => Launch(path));
        return b;
    }

    /// <summary>A file (or text) in hand: what it is on the left, what it can become on the right.</summary>
    async void TbLoaded(Grid host)
    {
        host.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(120) });
        host.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(12) });
        host.ColumnDefinitions.Add(new ColumnDefinition());
        // File metadata, JSON detection and thumbnails can be slow on a network drive.
        // Use a stable selection snapshot while moving between tools and their options.
        var files = _tbFiles.ToArray();
        string? text = _tbText;
        var details = _tbDetails ??= Task.Run(() =>
        {
            var kind = Toolbox.KindOf(files);
            var (name, meta) = TbDescribe(files, text, kind);
            return new TbDetails(kind, Toolbox.ActsFor(files, text), name, meta, Toolbox.HasFfmpeg);
        });
        var nameLabel = TbText(files.Length == 0 ? Loc.T("Copied text") : Path.GetFileName(files[0]), 11.5, TbInk, FontWeights.SemiBold);
        var subtitle = TbText("", 10.5, TbSoft);
        host.Children.Add(TbItemCard(nameLabel, subtitle));
        TbDetails info;
        try { info = await details; }
        catch (Exception ex)
        {
            if (_tbBody != host) return;
            AppLog.Write("toolbox: file details: " + ex.GetType().Name);
            var error = TbText(Loc.T("The file is in use or can't be written"), 12, TbWarn);
            error.TextWrapping = TextWrapping.Wrap;
            Grid.SetColumn(error, 2);
            host.Children.Add(error);
            return;
        }
        if (_tbBody != host) return;
        nameLabel.Text = info.Name;
        subtitle.Text = info.Meta;
        var acts = TbActsPanel(info);
        acts.IsEnabled = _tbRunning == null;
        acts.Opacity = acts.IsEnabled ? 1 : 0.62;
        Grid.SetColumn(acts, 2);
        host.Children.Add(acts);
        if (acts.IsEnabled) TbEnter(acts);
    }

    FrameworkElement TbItemCard(TextBlock nameLabel, TextBlock subtitle)
    {
        var stack = new StackPanel();
        var preview = new Border
        {
            Height = 104, CornerRadius = new CornerRadius(TbR(12)), ClipToBounds = true, BorderThickness = new Thickness(1),
            BorderBrush = Frozen(A(TbInk, 0x12)), Background = Frozen(A(TbInk, 0x08)),
        };
        var art = new Grid();
        preview.Child = art;
        string? first = _tbFiles.FirstOrDefault();
        if (first == null)
        {
            // copied text: its first words, as a page
            art.Children.Add(new TextBlock
            {
                Text = _tbText!.Length > 260 ? _tbText[..260] : _tbText, FontFamily = new FontFamily("Cascadia Mono, Consolas"), FontSize = 10.5, LineHeight = 14,
                Foreground = Frozen(A(TbInk, 0xB0)), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(9, 7, 9, 0), TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }
        else
        {
            // the file's icon at once, its real picture (a photo, a video's frame, a PDF's page) as soon as Windows has it
            var thumb = new Border { CornerRadius = new CornerRadius(TbR(11)) };
            art.Children.Add(thumb);
            LoadPreview();
            async void LoadPreview()
            {
                var previewTask = _tbPreview ??= Task.Run(async () =>
                {
                    try
                    {
                        var image = Directory.Exists(first) ? null : IconHelper.ShellThumb(first, 256)
                            ?? (Toolbox.KindOf(first) == Toolbox.Kind.Pdf ? await TbPdfPage(first) : null);
                        return image != null ? (image, true) : (IconHelper.ForPath(first), false);
                    }
                    catch { return ((ImageSource?)null, false); }
                });
                var (image, isThumb) = await previewTask;
                if (image == null || _tbPreview != previewTask) return;
                if (isThumb) thumb.Background = new ImageBrush(image) { Stretch = Stretch.UniformToFill, AlignmentY = AlignmentY.Center };
                else thumb.Child = new Image { Source = image, Width = 42, Height = 42 };
            }
            if (_tbFiles.Count > 1)
                art.Children.Add(new Border
                {
                    HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 6, 6), Padding = new Thickness(6, 1, 6, 2),
                    CornerRadius = new CornerRadius(TbR(7)), Background = Frozen(Color.FromArgb(0xC8, 0x10, 0x10, 0x12)),
                    Child = TbText("+" + (_tbFiles.Count - 1), 10, Colors.White, FontWeights.Medium),
                });
        }
        // a small round × in the corner: back to the empty page
        var x = new Border
        {
            Width = 20, Height = 20, CornerRadius = new CornerRadius(TbR(10)), Background = Frozen(Color.FromArgb(0xB0, 0x10, 0x10, 0x12)), Cursor = Cursors.Hand,
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 5, 5, 0), ToolTip = Loc.T("Start again"),
            Child = new TextBlock { Text = "\uE711", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 8, Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
        };
        x.MouseEnter += (_, _) => x.Background = Frozen(Color.FromArgb(0xE8, 0x10, 0x10, 0x12));
        x.MouseLeave += (_, _) => x.Background = Frozen(Color.FromArgb(0xB0, 0x10, 0x10, 0x12));
        x.MouseLeftButtonDown += (_, e) => e.Handled = true;
        x.MouseLeftButtonUp += (_, e) => { e.Handled = true; TbClear(); };
        art.Children.Add(x);
        stack.Children.Add(preview);

        nameLabel.Margin = new Thickness(2, 7, 0, 0);
        nameLabel.TextTrimming = TextTrimming.CharacterEllipsis;
        nameLabel.ToolTip = first;
        subtitle.Margin = new Thickness(2, 2, 0, 0);
        subtitle.TextTrimming = TextTrimming.CharacterEllipsis;
        stack.Children.Add(nameLabel);
        stack.Children.Add(subtitle);
        return stack;
    }

    /// <summary>A PDF's first page, small (Windows shows PDFs' pages only when a PDF app adds that to Explorer).</summary>
    static async Task<ImageSource?> TbPdfPage(string path)
    {
        try
        {
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(Path.GetFullPath(path));
            var doc = await Windows.Data.Pdf.PdfDocument.LoadFromFileAsync(file);
            if (doc.PageCount == 0) return null;
            using var page = doc.GetPage(0);
            using var ms = new Windows.Storage.Streams.InMemoryRandomAccessStream();
            await page.RenderToStreamAsync(ms, new Windows.Data.Pdf.PdfPageRenderOptions { DestinationWidth = 320 });
            var img = new BitmapImage();
            img.BeginInit();
            img.CacheOption = BitmapCacheOption.OnLoad;
            img.StreamSource = ms.AsStream();
            img.EndInit();
            img.Freeze();
            return img;
        }
        catch { return null; } // (a locked or broken PDF keeps its icon)
    }

    static (string Name, string Meta) TbDescribe(IReadOnlyList<string> files, string? text, Toolbox.Kind kind)
    {
        if (files.Count == 0) return (Loc.T("Copied text"), Toolbox.CountLine(text ?? "").Split(" · ")[0]);
        long size = 0;
        foreach (var f in files) try { if (File.Exists(f)) size += new FileInfo(f).Length; } catch { }
        if (files.Count == 1)
        {
            string f = files[0];
            string ext = Directory.Exists(f) ? Loc.T("Folder") : Path.GetExtension(f).TrimStart('.').ToUpperInvariant();
            return (Path.GetFileName(f.TrimEnd('\\', '/')), Directory.Exists(f) ? ext : $"{Toolbox.Size(size)} · {ext}");
        }
        string what = kind switch
        {
            Toolbox.Kind.Image => "{0} pictures", Toolbox.Kind.Video => "{0} videos", Toolbox.Kind.Audio => "{0} sound files",
            Toolbox.Kind.Pdf => "{0} PDFs", _ => "{0} files",
        };
        return (string.Format(Loc.T(what), files.Count), size > 0 ? Toolbox.Size(size) : "");
    }

    FrameworkElement TbActsPanel(TbDetails info)
    {
        var panel = new DockPanel();
        var acts = info.Actions;
        ScrollViewer Options(UIElement content) => new() { Content = content,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false };
        var head = new Grid { Margin = new Thickness(1, 0, 0, 9), Height = 18 };
        DockPanel.SetDock(head, Dock.Top);
        if (_tbAsking is { } asking)
        {
            // a choice to make first: a way back, the action's name, then its choices as tiles
            var back = new StackPanel { Orientation = Orientation.Horizontal, Background = Brushes.Transparent, Cursor = Cursors.Hand, HorizontalAlignment = HorizontalAlignment.Left };
            back.Children.Add(new TextBlock { Text = "\uE76B", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 9, Foreground = Frozen(TbSoft), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 7, 0) });
            var label = TbText(Loc.T(asking.Label), 11, TbInk, FontWeights.Medium);
            back.Children.Add(label);
            back.MouseLeftButtonDown += (_, e) => e.Handled = true;
            back.MouseLeftButtonUp += (_, e) => { e.Handled = true; _tbAsking = null; FeelSound(Services.Sfx.Cue.Tap); TbRender(); };
            head.Children.Add(back);
            panel.Children.Add(head);
            var choices = new System.Windows.Controls.Primitives.UniformGrid { Columns = 2, VerticalAlignment = VerticalAlignment.Top };
            foreach (var option in asking.Options!) choices.Children.Add(TbTile(Loc.T(option), null, false, () => TbStart(asking, option)));
            panel.Children.Add(Options(choices));
            return panel;
        }
        string kindWord = _tbFiles.Count == 0 ? "Text" : info.Kind switch
        {
            Toolbox.Kind.Image => "Picture", Toolbox.Kind.Video => "Video", Toolbox.Kind.Audio => "Sound", Toolbox.Kind.Pdf => "PDF",
            Toolbox.Kind.Text => "Text", Toolbox.Kind.Zip => "Zip", _ => _tbFiles.Count > 1 ? "Mixed files" : "File",
        };
        head.Children.Add(TbText(Loc.T(kindWord), 11, TbSoft, FontWeights.Medium).Also(t => t.VerticalAlignment = VerticalAlignment.Center));
        panel.Children.Add(head);
        var tiles = new System.Windows.Controls.Primitives.UniformGrid { Columns = 2, VerticalAlignment = VerticalAlignment.Top };
        bool needsFfmpeg = _tbFiles.Count > 0 && info.Kind is Toolbox.Kind.Video or Toolbox.Kind.Audio;
        foreach (var act in acts)
        {
            var a = act;
            bool can = !(needsFfmpeg && a.Key is not ("zip" or "hash") && !info.HasMedia);
            var tile = TbTile(Loc.T(a.Label), a.Glyph, a.Options != null, () =>
            {
                if (a.Options != null) { _tbAsking = a; FeelSound(Services.Sfx.Cue.Tap); TbRender(); }
                else TbStart(a, null);
            });
            if (!can) { tile.IsEnabled = false; tile.Opacity = 0.4; tile.ToolTip = Loc.T("The media tools are missing: reinstall Pixo"); }
            tiles.Children.Add(tile);
        }
        if (acts.Count == 0) tiles.Children.Add(TbText(Loc.T("Nothing to do with this one yet"), 10.5, TbSoft));
        // (a long list scrolls under the wheel instead of running off the page)
        panel.Children.Add(Options(tiles));
        return panel;
    }

    /// <summary>One action (or one choice): its icon and words; the one being made fills with its progress.</summary>
    Border TbTile(string text, string? glyph, bool more, Action go)
    {
        var row = new DockPanel { VerticalAlignment = VerticalAlignment.Center };
        TextBlock? g = null;
        if (glyph != null)
        {
            g = new TextBlock { Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 11, Foreground = Frozen(Lighten(TbAcc, 0.4)), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 6, 0) };
            row.Children.Add(g);
        }
        var t = TbText(text, text.Length > 16 ? 10.5 : 11, TbInk);
        t.VerticalAlignment = VerticalAlignment.Center;
        t.TextTrimming = TextTrimming.CharacterEllipsis;
        if (more) row.Children.Add(new TextBlock { Text = "\uE76C", FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 7, Foreground = Frozen(TbSoft), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(3, 1, 0, 0) }.Also(x => DockPanel.SetDock(x, Dock.Right)));
        row.Children.Add(t);
        var b = new Border
        {
            Child = row, ToolTip = text, Height = 30, Padding = new Thickness(glyph != null ? 7 : 12, 0, 4, 0), Margin = new Thickness(0, 0, 5, 5), CornerRadius = new CornerRadius(TbR(8)),
            Background = Frozen(A(TbInk, 0x10)), BorderBrush = Frozen(A(TbInk, 0x0E)), BorderThickness = new Thickness(1), Cursor = Cursors.Hand,
            RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(),
        };
        b.MouseEnter += (_, _) => { b.Background = Frozen(A(TbInk, 0x21)); if (g != null) g.Foreground = Frozen(TbInk); };
        b.MouseLeave += (_, _) => { b.Background = Frozen(A(TbInk, 0x10)); if (g != null) g.Foreground = Frozen(Lighten(TbAcc, 0.4)); Squeeze(b, 1); };
        b.MouseLeftButtonDown += (_, e) => { e.Handled = true; Squeeze(b, 0.96); };
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; Squeeze(b, 1); if (_tbRunning == null) go(); };
        return b;
    }

    // ───────────────────────────── making it ─────────────────────────────

    async void TbStart(Toolbox.Act act, string? option)
    {
        if (_tbRunning != null) return;
        FeelSound(Services.Sfx.Cue.Press);
        var cts = new CancellationTokenSource();
        _tbRun = cts;
        _tbRunning = act.Key;
        int selection = _tbVersion;
        _tbRunLabel = Loc.T(act.Label) + (option != null ? " · " + Loc.T(option) : "");
        _tbFraction = null;
        _tbDone = null;
        _tbError = null;
        _tbAsking = null;
        var files = _tbFiles.ToArray();
        string? text = _tbText;
        TbRender();
        var progress = new Progress<double>(v => { if (ReferenceEquals(_tbRun, cts)) TbProgress(null, v); });
        // your choices (Settings → Toolbox): where it goes, how good, how long a GIF
        Toolbox.SaveTo = _settings.ToolboxSaveTo;
        Toolbox.Folder = _settings.ToolboxFolder;
        Toolbox.PictureLevel = TbLevel(_settings.ToolboxPictureQuality);
        Toolbox.VideoLevel = TbLevel(_settings.ToolboxVideoQuality);
        Toolbox.GifSeconds = Math.Clamp(_settings.ToolboxGifSeconds, 3, 30);
        Toolbox.GifFps = Math.Clamp(_settings.ToolboxGifFps, 5, 30);
        Toolbox.GifWidth = Math.Clamp(_settings.ToolboxGifWidth, 160, 1280);
        try
        {
            var done = await Toolbox.RunAsync(act.Key, option, files, text, progress, cts.Token);
            if (!ReferenceEquals(_tbRun, cts) || cts.IsCancellationRequested || selection != _tbVersion) return;
            _tbCopyLater = null;
            if (done.Copy != null)
            {
                if (_settings.ToolboxCopyText) { try { Clipboard.SetText(done.Copy); } catch { _tbCopyLater = done.Copy; done = done with { Note = Loc.T("Made, but the clipboard was busy") }; } }
                else { _tbCopyLater = done.Copy; done = done with { Note = TbUncopied(done.Note) }; } // (a Copy button instead)
            }
            _tbDone = done;
            if (done.Files.Length > 0)
            {
                foreach (var f in done.Files) { _tbRecent.RemoveAll(r => r.Path == f); _tbRecent.Insert(0, (f, done.Files.Length == 1 ? done.Note : Path.GetFileName(f))); }
                if (_tbRecent.Count > 6) _tbRecent.RemoveRange(6, _tbRecent.Count - 6);
                TbSaveRecent();
                string first = done.Files[0];
                if (_settings.ToolboxThen == "open" && done.Files.Length == 1) Launch(first);
                else if (_settings.ToolboxThen is "open" or "folder") TbShow(first);
            }
            FeelSound(Services.Sfx.Cue.Done);
        }
        catch (OperationCanceledException) { if (ReferenceEquals(_tbRun, cts)) _tbError = null; }
        catch (Toolbox.Refused r) { if (ReferenceEquals(_tbRun, cts) && selection == _tbVersion) { _tbError = Loc.T(r.Message); FeelSound(Services.Sfx.Cue.Oops); } }
        catch (Exception ex)
        {
            AppLog.Write($"toolbox: {act.Key} failed: {ex}");
            if (ReferenceEquals(_tbRun, cts) && selection == _tbVersion) { _tbError = ex is UnauthorizedAccessException or IOException ? Loc.T("The file is in use or can't be written") : Loc.T("Something went wrong with this file"); FeelSound(Services.Sfx.Cue.Oops); }
        }
        finally
        {
            if (ReferenceEquals(_tbRun, cts)) { _tbRunning = null; _tbRun = null; TbRender(); }
            cts.Dispose();
        }
    }

    // ───────────────────────────── the bar at the bottom ─────────────────────────────

    /// <summary>While it's made: what, how far, and Stop. Made: what came out, Open, Show, and a drag into any app.
    /// Not made: why, in a few words. Nothing yet: nothing (the page keeps its space).</summary>
    FrameworkElement TbResultBar()
    {
        _tbBar = null; _tbBarFill = null; _tbBarText = null; _tbBarButtons = null;
        if (_tbRunning == null && _tbDone == null && _tbError == null) return new Border { Height = 0 };
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        // the progress: a thin line along the bottom edge, grown by a scale (no layout while it moves)
        var fill = new Border
        {
            Height = 2, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(TbR(10), 0, TbR(10), 0), Background = Frozen(A(TbAcc, 0xD0)), Visibility = _tbRunning != null ? Visibility.Visible : Visibility.Collapsed,
            RenderTransformOrigin = new Point(0, 0.5), RenderTransform = new ScaleTransform(0, 1),
        };
        Grid.SetColumnSpan(fill, 3);
        g.Children.Add(fill);
        string glyph = _tbRunning != null ? "" : _tbError != null ? "\uE7BA" : "\uE73E";
        var mark = new TextBlock { Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 11, Foreground = Frozen(_tbError != null ? TbWarn : TbGood), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(11, 1, glyph.Length > 0 ? 8 : 3, 0) };
        g.Children.Add(mark);
        var text = TbText(_tbError ?? (_tbDone != null ? TbNote(_tbDone) : ""), 11, _tbError != null ? Lighten(TbWarn, 0.25) : TbInk);
        text.TextTrimming = TextTrimming.CharacterEllipsis;
        text.ToolTip = text.Text;
        text.VerticalAlignment = VerticalAlignment.Center;
        System.Windows.Documents.Typography.SetNumeralAlignment(text, FontNumeralAlignment.Tabular);
        Grid.SetColumn(text, 1);
        g.Children.Add(text);
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 0, 4, 0) };
        if (_tbRunning != null) buttons.Children.Add(TbBarButton(Loc.T("Stop"), () => _tbRun?.Cancel()));
        else if (_tbCopyLater is { } later && _tbDone != null)
            buttons.Children.Add(TbBarButton(Loc.T("Copy"), () =>
            {
                try { Clipboard.SetText(later); } catch { return; }
                _tbCopyLater = null;
                _tbDone = _tbDone with { Note = Loc.T("Copied") };
                TbRender();
            }));
        else if (_tbDone is { Files.Length: > 0 } done)
        {
            string first = done.Files[0];
            if (done.Files.Length == 1) buttons.Children.Add(TbBarButton(Loc.T("Open"), () => Launch(first)));
            buttons.Children.Add(TbBarButton(Loc.T("Show"), () => TbShow(first)));
        }
        Grid.SetColumn(buttons, 2);
        g.Children.Add(buttons);
        var bar = new Border
        {
            Child = g, Height = 30, Margin = new Thickness(0, 6, 0, 0), CornerRadius = new CornerRadius(TbR(10)), BorderThickness = new Thickness(1), ClipToBounds = true,
            Background = Frozen(A(TbInk, 0x07)), BorderBrush = Frozen(_tbError != null ? A(TbWarn, 0x40) : A(TbInk, 0x10)),
        };
        if (_tbDone is { Files.Length: > 0 } made)
        {
            bar.ToolTip = Loc.T("Drag it into any app");
            bar.Cursor = Cursors.Hand;
            TbDraggable(bar, made.Files, null);
        }
        _tbBar = bar; _tbBarFill = fill; _tbBarText = text; _tbBarButtons = buttons;
        if (!ReduceMotion && _tbRunning == null)
        {
            // the result arrives: a short rise and fade (one transform, one opacity)
            bar.Opacity = 0;
            bar.RenderTransform = new TranslateTransform(0, 6);
            bar.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(180)));
            bar.RenderTransform.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }
        return bar;
    }

    string TbNote(Toolbox.Done d)
    {
        // the engine's notes are built from a few fixed words around names and numbers: those words are translated
        string n = d.Note;
        if (Loc.T(n) is var whole && whole != n) return whole; // ("Tidy JSON copied" and the like, said whole)
        foreach (var w in new[] { "smaller", "bigger", "pages", "files made", "files", "pictures", "copied", "Copied", "words", "characters", "lines" })
            if (n.Contains(w)) n = n.Replace(w, Loc.T(w));
        return n;
    }

    void TbProgress(string? label, double? value)
    {
        if (_tbBarText == null || _tbBarFill == null || _tbBar == null) return;
        if (label != null) _tbBarText.Tag = label;
        _tbFraction = value;
        string what = _tbBarText.Tag as string ?? "";
        _tbBarText.Text = value is double v ? $"{what}… {v:0%}" : what + "…";
        _tbBarText.ToolTip = _tbBarText.Text;
        if (value is double p)
        {
            double k = Math.Clamp(p, 0, 1);
            if (ReduceMotion) ((ScaleTransform)_tbBarFill.RenderTransform).ScaleX = k;
            else _tbBarFill.RenderTransform.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(k, TimeSpan.FromMilliseconds(240)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        }
    }

    Border TbBarButton(string text, Action click)
    {
        var t = TbText(text, 10.5, TbInk, FontWeights.Medium);
        var b = new Border { Child = t, Padding = new Thickness(9, 3, 9, 4), Margin = new Thickness(2, 0, 0, 0), CornerRadius = new CornerRadius(TbR(7)), Background = Brushes.Transparent, Cursor = Cursors.Hand };
        b.MouseEnter += (_, _) => b.Background = Frozen(A(TbInk, 0x12));
        b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; FeelSound(Services.Sfx.Cue.Tap); click(); };
        return b;
    }

    static void TbShow(string path)
    {
        try { System.Diagnostics.Process.Start("explorer.exe", $"/select,\"{path}\""); } catch { }
    }

    /// <summary>A vertical drag carries the files out (into any app or folder); a sideways one still turns the page;
    /// a plain click does <paramref name="click"/>.</summary>
    void TbDraggable(FrameworkElement el, string[] files, Action? click)
    {
        Point? down = null;
        el.MouseLeftButtonDown += (_, e) => { down = e.GetPosition(el); };
        el.MouseMove += (_, e) =>
        {
            if (down is not Point d || e.LeftButton != MouseButtonState.Pressed) return;
            var p = e.GetPosition(el);
            double dx = Math.Abs(p.X - d.X), dy = Math.Abs(p.Y - d.Y);
            if (dy < 8 || dy <= dx) return;
            down = null;
            _maybeSwipe = false;
            var there = files.Where(f => File.Exists(f) || Directory.Exists(f)).ToArray();
            if (there.Length == 0) return;
            try { DragDrop.DoDragDrop(el, new DataObject(DataFormats.FileDrop, there), DragDropEffects.Copy); } catch { }
        };
        el.MouseLeftButtonUp += (_, e) =>
        {
            if (down == null) return;
            down = null;
            if (click == null || e.Handled) return;
            e.Handled = true;
            FeelSound(Services.Sfx.Cue.Tap);
            click();
        };
    }

    // ───────────────────────────── small parts ─────────────────────────────

    TextBlock TbText(string text, double size, Color color, FontWeight? weight = null) =>
        new() { Text = text, FontFamily = ThemeText, FontSize = _cyber ? Math.Max(8.5, size - 1.5) : size, Foreground = Frozen(color), FontWeight = weight ?? FontWeights.Normal };

    Border TbButton(string text, string glyph, bool primary, Action click)
    {
        bool lightInk = TbInk.R * 0.299 + TbInk.G * 0.587 + TbInk.B * 0.114 > 140;
        Color fg = primary ? (lightInk ? Color.FromRgb(0x14, 0x14, 0x16) : Colors.White) : TbInk;
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        row.Children.Add(new TextBlock { Text = glyph, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = 11, Foreground = Frozen(primary ? fg : TbSoft), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 1, 7, 0) });
        row.Children.Add(TbText(text, 11, fg, FontWeights.Medium).Also(t => t.VerticalAlignment = VerticalAlignment.Center));
        Color rest = primary ? A(TbInk, 0xE6) : A(TbInk, 0x0A), hover = primary ? TbInk : A(TbInk, 0x14);
        var b = new Border
        {
            Child = row, Height = 30, Padding = new Thickness(12, 0, 14, 0), CornerRadius = new CornerRadius(TbR(9)), Cursor = Cursors.Hand,
            Background = Frozen(rest), BorderBrush = Frozen(primary ? Colors.Transparent : A(TbInk, 0x14)), BorderThickness = new Thickness(1),
            RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(),
        };
        if (primary)
        {
            // This button inverts the theme ink. Keep the glyph and label paired with its fill.
            Own(b);
            foreach (TextBlock part in row.Children) Own(part);
        }
        b.MouseEnter += (_, _) => b.Background = Frozen(hover);
        b.MouseLeave += (_, _) => { b.Background = Frozen(rest); Squeeze(b, 1); };
        b.MouseLeftButtonDown += (_, e) => { e.Handled = true; Squeeze(b, 0.96); };
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; Squeeze(b, 1); FeelSound(Services.Sfx.Cue.Tap); click(); };
        return b;
    }

    /// <summary>A part arriving: a short fade with a small rise (none when saving power).</summary>
    void TbEnter(FrameworkElement el)
    {
        if (ReduceMotion) return;
        el.Opacity = 0;
        el.RenderTransform = new TranslateTransform(0, 5);
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        el.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(170)) { EasingFunction = ease });
        el.RenderTransform.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(210)) { EasingFunction = ease });
    }

    // ───────────────────────────── in the drop zone ─────────────────────────────
    // A file dragged to the closed notch opens the drop zone (NotchWindow.Shelf): next to the shelf and Pixo, a place
    // for the Toolbox. Let go there: the notch opens on this page with the file in hand.

    bool _dropTool, _dropLook;
    bool DropToolOn => _settings.ToolboxInDrop && !_settings.HiddenPages.Contains(ToolboxPage);

    void DropToolShow()
    {
        DropTool.Visibility = DropToolOn ? Visibility.Visible : Visibility.Collapsed;
        DropPanel.Width = DropSize.Width;
        _dropTool = false;
        DropToolPaint(false);
    }

    void DropToolOver(Point inPanel)
    {
        if (DropTool.Visibility != Visibility.Visible) return;
        var at = DropTool.TranslatePoint(new Point(0, 0), DropPanel);
        // (Pixo's place, right next to it, wins the few pixels they share)
        bool over = !_dropAsk && inPanel.X >= at.X - 6 && inPanel.X <= at.X + DropTool.ActualWidth + 3 && inPanel.Y >= -6 && inPanel.Y <= DropPanel.ActualHeight + 8;
        if (over == _dropTool) return;
        _dropTool = over;
        DropToolPaint(over);
        if (over)
        {
            if (_dropHot) SetDropHot(false); // one place at a time
            FeelSound(Services.Sfx.Cue.On);
        }
    }

    void DropToolPaint(bool on)
    {
        var acc = _cyber ? CyCyan : PalAccent();
        DropTool.Background = Frozen(on ? A(acc, 0x2E) : Color.FromArgb(0x0D, 0xFF, 0xFF, 0xFF));
        DropTool.BorderBrush = Frozen(on ? acc : Color.FromArgb(0x33, 0xFF, 0xFF, 0xFF));
        DropTool.CornerRadius = new CornerRadius(_cyber ? 0 : 14);
        DropToolTitle.Text = on ? Loc.T("Let go") : Loc.T("Toolbox");
        DropToolSub.Text = on ? Loc.T("to change it") : Loc.T("change it");
        if (!ReduceMotion)
        {
            var st = DropTool.RenderTransform as ScaleTransform ?? new ScaleTransform(1, 1);
            DropTool.RenderTransformOrigin = new Point(0.5, 0.5);
            DropTool.RenderTransform = st;
            var k = new DoubleAnimation(on ? 1.03 : 1, TimeSpan.FromMilliseconds(260)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
            st.BeginAnimation(ScaleTransform.ScaleXProperty, k);
            st.BeginAnimation(ScaleTransform.ScaleYProperty, k);
        }
        if (on) UpdateAura(acc);
    }

    /// <summary>Let go over the Toolbox: the notch opens on the page with it, its actions ready.</summary>
    void DropToolTake(List<string> files, string? text)
    {
        _dropTool = false;
        FeelSound(Services.Sfx.Cue.Eat);
        LeaveDropZone();
        // after the drop's own work is over (Windows is still finishing it), and once the notch has settled
        After(260, () =>
        {
            try
            {
                if (_tbRunning != null) { GoToPage(ToolboxPage, instant: true); Expand(byHotkey: true); return; } // (a job being made isn't dropped from under you)
                _tbBuilt = true;
                TbUse(files, files.Count == 0 ? text : null);
                GoToPage(ToolboxPage, instant: true);
                Expand(byHotkey: true);
            }
            catch (Exception ex) { AppLog.Write("drop to toolbox: " + ex.Message); }
        });
    }

    /// <summary>The developer's look at every state, a picture each (see NotchWindow.Cyber, "toolbox-look:").</summary>
    void TbLook(string dir, string picture, string pdf)
    {
        var steps = new List<(string Name, Action Set)>
        {
            ("1-empty", () => TbClear()),
            ("2-picture", () => TbUse(new[] { picture }, null)),
            ("3-choice", () => { _tbAsking = Toolbox.ActsFor(_tbFiles, null).First(a => a.Key == "resize"); TbRender(); }),
            ("4-working", () => { _tbAsking = null; _tbRunning = "small"; TbRender(); TbProgress(Loc.T("Make smaller"), 0.42); }),
            ("5-done", () => { _tbRunning = null; _tbRun = null; TbStart(Toolbox.ActsFor(_tbFiles, null).First(a => a.Key == "resize"), "50%"); }), // (a real one, through the page)
            ("6-error", () => { _tbDone = null; _tbError = Loc.T("This PDF has a password"); TbRender(); }),
            ("7-pdfs", () => TbUse(Directory.GetFiles(Path.GetDirectoryName(pdf)!, "*.pdf"), null)),
            ("8-text", () => TbUse(Array.Empty<string>(), "{\"name\": \"Pixo\", \"pages\": 16, \"local\": true}")),
            ("9-recent", () => TbClear()),
            ("10-dropzone", () => { Collapse(); _dropLook = true; After(500, () => { RenderDropZone(); SetMode(Mode.Drop); }); }),
            ("11-drop-on-toolbox", () => { _dropTool = true; DropToolPaint(true); }),
            ("12-after-drop", () => { _dropLook = false; _dropTool = false; DropToolTake(new List<string> { picture }, null); }),
        };
        int t = 0;
        foreach (var (name, set) in steps)
        {
            // (each state's drawing timed, layout included: the page has to stay well inside a frame)
            string step = name;
            After(t, () =>
            {
                var sw = System.Diagnostics.Stopwatch.StartNew();
                set();
                _tbPage?.UpdateLayout();
                AppLog.Write($"toolbox look: {step} drawn in {sw.Elapsed.TotalMilliseconds:0.0} ms");
            });
            After(t + 1400, () => SurveyShot(Path.Combine(dir, name + ".png")));
            t += 1600;
        }
        After(t, () => { TbClear(); GoToPage(0, instant: true); Collapse(); AppLog.Write("toolbox look done"); });
    }
}
