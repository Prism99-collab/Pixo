using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The Phone page: scan the code with your phone's camera, and photos, files, text or a link come from the phone to
/// this PC over your Wi-Fi (Services/PhoneLink); files you drop here (or the clipboard) go the other way, to the phone's
/// page. The code is the page's one bright thing: a white card whose rim breathes while it waits, turns green when a
/// phone is there, and fills like a ring as a file arrives. Each arrival is a row: a picture, its name, a live bar;
/// click opens it, a drag takes it into any app.
/// </summary>
public partial class NotchWindow
{
    const int PhonePage = 15;

    sealed class PhoneItem
    {
        public required string Id;
        public string Name = "";
        public string? Path, Text;
        public long Size, Bytes;
        public bool Incoming = true, Done, Failed;
        public bool Sending, Delivered; // (shared with the phone: on its way, and wholly there)
        public DateTime At = DateTime.Now;
        public ImageSource? Thumb;
        public Border? Row;
        public Border? Fill;
        public TextBlock? Meta, Title;
        public StackPanel? Actions;
    }

    readonly PhoneLink _phone = new();
    readonly List<PhoneItem> _phItems = new();
    Grid? _phPage, _phCard, _phListHost;
    StackPanel? _phList;
    Rectangle? _phRim;
    Border? _phPaused, _phDot;
    TextBlock? _phStatus, _phAddr, _phToggleText;
    Image? _phQr;
    BitmapSource? _phCodeImage;
    int _phGeneration;
    bool _phLooking, _phBreathing;
    long _phCheckedAt;
    string? _phIp;
    string _phQrFor = "", _phPhone = "";
    bool _phWired, _phPhoneHere, _phFake, _phStopArmed;
    bool PhOn => _phone.Running || _phFake; // (_phFake: the developer preview draws it as receiving)
    DispatcherTimer? _phIdle, _phBatch;
    int _phBatchCount;
    string? _phBatchLast;

    Grid BuildPhonePage() => _phPage = new Grid { Width = PageWidth, Height = 216, AllowDrop = true }; // (drawn the first time it's shown)

    string PhoneFolder => string.IsNullOrWhiteSpace(_settings.PhoneFolder)
        ? System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads")
        : _settings.PhoneFolder;

    (string, Color, string)? _phLook;

    void OnPhoneShown()
    {
        PhWire();
        if (_settings.PhoneOn && !_phone.Running) PhStart();
        if (_phCard == null || _phLook != (Skin.Key, _accent, Loc.Lang)) PhRender(); else PhPaintState();
        PhRefreshAddress();
    }

    // ───────────── the link ─────────────

    void PhWire()
    {
        if (_phWired || _phPage == null) return;
        _phWired = true;
        _phPage.IsVisibleChanged += (_, _) => PhBreathe(_phPage.IsVisible && _mode == Mode.Expanded && _page == PhonePage);
        _phone.Folder = () => PhoneFolder;
        _phone.PageHtml = () => Services.PhonePage.Html(Environment.MachineName, Loc.T);
        _phone.Logo = () =>
        {
            try { using var s = Application.GetResourceStream(new Uri("pack://application:,,,/Assets/logo.png"))?.Stream; if (s == null) return null; using var m = new MemoryStream(); s.CopyTo(m); return m.ToArray(); }
            catch { return null; }
        };
        _phone.PhoneSeen += ua => Dispatcher.BeginInvoke(() =>
        {
            _phPhone = ua.Contains("iPhone") ? "iPhone" : ua.Contains("iPad") ? "iPad" : ua.Contains("Android") ? "Android" : Loc.T("Phone");
            bool first = !_phPhoneHere;
            _phPhoneHere = true;
            PhPaintState();
            if (first) { FeelSound(Services.Sfx.Cue.On); PhRimPulse(Color.FromRgb(0x30, 0xD1, 0x58)); }
        });
        _phone.FileStarted += (id, name, size) => Dispatcher.BeginInvoke(() =>
        {
            var it = new PhoneItem { Id = id, Name = name, Size = size };
            _phItems.Insert(0, it);
            PhAddRow(it, animate: true);
            PhPaintState();
        });
        _phone.FileProgress += (id, bytes) => PhProgress(id, bytes, null);
        _phone.FileDone += (id, path) => Dispatcher.BeginInvoke(() =>
        {
            lock (_phPending) _phPending.Remove(id);
            if (_phItems.FirstOrDefault(i => i.Id == id) is not { } it) return;
            it.Path = path; it.Done = true; it.Bytes = it.Size; it.Name = System.IO.Path.GetFileName(path);
            PhPaintRow(it);
            PhThumb(it);
            PhPaintState();
            PhArrived(it);
        });
        _phone.FileFailed += (id, why) => Dispatcher.BeginInvoke(() =>
        {
            lock (_phPending) _phPending.Remove(id);
            if (_phItems.FirstOrDefault(i => i.Id == id) is not { } it) return;
            it.Failed = true;
            PhPaintRow(it);
            PhPaintState();
        });
        // a shared file on its way to the phone, then wholly there: the row says so (and the notch, if you're elsewhere)
        _phone.SharedProgress += (id, sent, size) => PhProgress(id, sent, size);
        _phone.SharedInterrupted += id => Dispatcher.BeginInvoke(() =>
        {
            lock (_phPending) _phPending.Remove(id);
            if (_phItems.FirstOrDefault(i => i.Id == id && !i.Incoming) is not { } it) return;
            it.Sending = false;
            if (!it.Delivered) it.Bytes = 0;
            PhPaintRow(it);
            PhPaintState();
        });
        _phone.SharedDone += id => Dispatcher.BeginInvoke(() =>
        {
            lock (_phPending) _phPending.Remove(id);
            if (_phItems.FirstOrDefault(i => i.Id == id && !i.Incoming) is not { } it) return;
            it.Sending = false; it.Delivered = true; it.Bytes = it.Size; it.At = DateTime.Now;
            PhPaintRow(it);
            PhPaintState();
            FeelSound(Services.Sfx.Cue.Tap);
            if (_settings.PhoneNotify && !(_mode == Mode.Expanded && _page == PhonePage))
                ShowOsd("phone", it.Thumb == null ? "\uE8EA" : null, null, string.Format(Loc.T("{0} is on your phone"), it.Name), Loc.T("Downloaded in full"), null, art: it.Thumb, seconds: 3, onClick: () => ExpandTo(PhonePage));
        });
        _phone.TextArrived += text => Dispatcher.BeginInvoke(() =>
        {
            var it = new PhoneItem { Id = PhoneLink.NewToken()[..10], Name = text, Text = text, Size = text.Length, Done = true };
            _phItems.Insert(0, it);
            PhAddRow(it, animate: true);
            if (_settings.PhoneCopyText) try { Clipboard.SetText(text); } catch { }
            if (_settings.PhoneOpenLinks && PhoneLink.WebLink(text) is { } link) Launch(link); // (Settings → Phone: a web address opens in the browser)
            FeelSound(Services.Sfx.Cue.Tap);
            if (_settings.PhoneNotify && !(_mode == Mode.Expanded && _page == PhonePage))
                ShowOsd("phone", "", null, Loc.T(LooksLikeLink(text) ? "A link from your phone" : "Text from your phone"), text.Length > 70 ? text[..70] + "…" : text, null,
                    seconds: 3.5, onClick: () => ExpandTo(PhonePage));
            PhPaintState();
        });
        // drop files (or text) on the page: they go to the phone's page
        _phPage.DragOver += (_, e) => { e.Effects = e.Data.GetDataPresent(DataFormats.FileDrop) || e.Data.GetDataPresent(DataFormats.UnicodeText) ? DragDropEffects.Copy : DragDropEffects.None; e.Handled = true; };
        _phPage.Drop += (_, e) =>
        {
            if (_dragOut) return; // (one of our own rows, dragged out and back)
            if (e.Data.GetData(DataFormats.FileDrop) is string[] files) foreach (var f in files.Where(File.Exists)) PhShare(f, null);
            else if (e.Data.GetData(DataFormats.UnicodeText) is string t && t.Trim().Length > 0) PhShare(null, t.Trim());
        };
        // quiet for a while (and not looking): it stops, as you chose
        _phIdle = new DispatcherTimer { Interval = TimeSpan.FromSeconds(30) };
        _phIdle.Tick += (_, _) =>
        {
            if (_phone.Running && _mode == Mode.Expanded && _page == PhonePage) PhRefreshAddress();
            if (!_phone.Running || _settings.PhoneStopAfter <= 0 || (_mode == Mode.Expanded && _page == PhonePage)) return;
            if ((DateTime.UtcNow - _phone.LastActivity).TotalMinutes >= _settings.PhoneStopAfter && !_phItems.Any(i => (i.Incoming && !i.Done && !i.Failed) || i.Sending)) PhStop();
        };
        _phIdle.Start();
        // several files in a row: one notice for them all, once they've stopped coming
        _phBatch = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1600) };
        _phBatch.Tick += (_, _) => { _phBatch.Stop(); PhBatchNotice(); };
    }

    // Transfer threads can report several chunks before the next frame.
    // Keep the latest sample per file. Completion events cancel pending samples.
    readonly Dictionary<string, (long Bytes, long? SendSize)> _phPending = new();
    bool _phQueued;

    void PhProgress(string id, long bytes, long? sendSize)
    {
        lock (_phPending)
        {
            _phPending[id] = (bytes, sendSize);
            if (_phQueued) return;
            _phQueued = true;
        }
        _ = QueueFlush();

        async Task QueueFlush()
        {
            await Task.Delay(50).ConfigureAwait(false);
            _ = Dispatcher.BeginInvoke(DispatcherPriority.Background, PhFlushProgress);
        }
    }

    void PhFlushProgress()
    {
        KeyValuePair<string, (long Bytes, long? SendSize)>[] samples;
        lock (_phPending)
        {
            samples = _phPending.ToArray();
            _phPending.Clear();
            _phQueued = false;
        }
        bool beganSending = false, receiving = false;
        foreach (var (id, sample) in samples)
        {
            var it = _phItems.FirstOrDefault(i => i.Id == id);
            if (it == null || it.Failed || (it.Incoming && it.Done)) continue;
            if (sample.SendSize is long size)
            {
                beganSending |= !it.Sending;
                it.Sending = true;
                it.Size = size;
            }
            else receiving = true;
            it.Bytes = sample.Bytes;
            PhPaintRow(it);
        }
        if (beganSending) PhPaintState();
        else if (receiving) PhPaintRim();
    }

    void PhStart()
    {
        string token = _settings.PhoneKeepCode && _settings.PhoneToken.Length >= 16 ? _settings.PhoneToken : PhoneLink.NewToken();
        if (_settings.PhoneKeepCode && token != _settings.PhoneToken) { _settings.PhoneToken = token; _settings.Save(); }
        try { _phone.Start(token, _settings.PhonePort); }
        catch (Exception ex) { AppLog.Write("phone: start: " + ex.Message); Toast(Loc.T("Could not start phone transfers")); return; }
        if (_phone.Port != _settings.PhonePort) { _settings.PhonePort = _phone.Port; _settings.Save(); }
        _phPhoneHere = false;
        PhResetAddress();
        PhRefreshAddress();
        PhPaintState();
    }

    void PhStop()
    {
        _phone.Stop();
        _phStopArmed = false;
        PhResetAddress();
        _phPhoneHere = false;
        PhPaintState();
    }

    internal void PhoneNewCode()
    {
        _settings.PhoneToken = "";
        _settings.Save();
        if (_phone.Running) { PhStop(); PhStart(); }
    }

    void PhShare(string? path, string? text)
    {
        if (!_phone.Running) { _settings.PhoneOn = true; _settings.Save(); PhStart(); }
        if (!_phone.Running) return;
        var s = path != null ? _phone.ShareFile(path) : _phone.ShareText(text!);
        var it = new PhoneItem { Id = s.Id, Name = s.Name, Path = path, Text = text, Size = s.Size, Done = true, Incoming = false };
        _phItems.Insert(0, it);
        if (path != null && PhIsPicture(path)) PhThumb(it);
        PhAddRow(it, animate: true);
        FeelSound(Services.Sfx.Cue.Tap);
        PhPaintState();
    }

    static bool PhIsPicture(string path) => System.IO.Path.GetExtension(path).ToLowerInvariant() is ".jpg" or ".jpeg" or ".png" or ".gif" or ".bmp" or ".webp" or ".heic" or ".tif" or ".tiff";

    // ───────────── arrivals told ─────────────

    void PhArrived(PhoneItem it)
    {
        if (_settings.PhoneOpen == "open" && it.Path != null) DlOpen(it.Path, select: false);
        _phBatchCount++;
        _phBatchLast = it.Path;
        _phBatch?.Stop();
        _phBatch?.Start();
    }

    void PhBatchNotice()
    {
        int n = _phBatchCount;
        string? last = _phBatchLast;
        _phBatchCount = 0;
        if (n == 0 || last == null) return;
        if (_settings.PhoneOpen == "folder") DlOpen(last, select: true);
        if (!_settings.PhoneNotify || (_mode == Mode.Expanded && _page == PhonePage)) return;
        bool pics = _phItems.Take(n).All(i => i.Path != null && PhIsPicture(i.Path));
        string title = n == 1 ? (pics ? Loc.T("A photo from your phone") : Loc.T("A file from your phone"))
            : string.Format(Loc.T(pics ? "{0} photos from your phone" : "{0} files from your phone"), n);
        var thumb = _phItems.FirstOrDefault(i => i.Path == last)?.Thumb;
        ShowOsd("phone", thumb == null ? "" : null, null, title, string.Format(Loc.T("Saved to {0}"), new DirectoryInfo(PhoneFolder).Name), null,
            art: thumb, seconds: 4, prio: Prio.High, onClick: () => DlOpen(last, select: true));
    }

    // ───────────── drawing ─────────────

    static readonly Brush PhInk = Frozen(Colors.White), PhDim = Frozen(Color.FromArgb(0xB8, 0xFF, 0xFF, 0xFF)), PhFaint = Frozen(Color.FromArgb(0x1F, 0xFF, 0xFF, 0xFF)),
        PhCard = Frozen(Color.FromRgb(0xF4, 0xF4, 0xF6));
    static readonly Color PhGreen = Color.FromRgb(0x30, 0xD1, 0x58);

    TextBlock PhText(string text, double size, Brush fg, bool medium = false) => new()
    {
        Text = text, FontSize = size, Foreground = fg, FontWeight = medium ? FontWeights.SemiBold : FontWeights.Normal, TextTrimming = TextTrimming.CharacterEllipsis,
        FontFamily = CallsLook().Font, VerticalAlignment = VerticalAlignment.Center,
    };

    TextBlock PhGlyph(string g, double size, Brush fg) => new() { Text = g, FontFamily = (FontFamily)FindResource("IconFont"), FontSize = size, Foreground = fg, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };

    ScrollViewer? _phScroll;

    void PhRender()
    {
        if (_phPage == null) return;
        _phLook = (Skin.Key, _accent, Loc.Lang);
        _phPage.Children.Clear();
        _phBreathing = false;
        var root = new Grid { Margin = new Thickness(22, 4, 22, 8) };
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(150) });
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
        root.ColumnDefinitions.Add(new ColumnDefinition());

        // ── the code: a white card, its rim (breathing, green, or a ring filling as a file comes) ──
        var left = new Grid();
        left.RowDefinitions.Add(new RowDefinition { Height = new GridLength(158) });
        left.RowDefinitions.Add(new RowDefinition());
        _phCard = new Grid { Width = 150, Height = 150, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 4, 0, 0), Cursor = Cursors.Hand, ToolTip = Loc.T("Scan with your phone's camera") };
        _phRim = new Rectangle { Width = 158, Height = 158, RadiusX = 26, RadiusY = 26, StrokeThickness = 2, Stroke = Frozen(Colors.White), Opacity = 0, Margin = new Thickness(-4), IsHitTestVisible = false, StrokeDashCap = PenLineCap.Round, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
        var plate = new Border { CornerRadius = new CornerRadius(22), Background = PhCard };
        _phQr = new Image { Width = 116, Height = 116, SnapsToDevicePixels = true, Source = _phCodeImage };
        RenderOptions.SetBitmapScalingMode(_phQr, BitmapScalingMode.NearestNeighbor);
        _phPaused = new Border
        {
            CornerRadius = new CornerRadius(22), Background = Frozen(Color.FromArgb(0xE6, 0x16, 0x16, 0x18)), Visibility = Visibility.Collapsed,
            Child = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Children =
            {
                PhGlyph("", 18, PhInk),
                PhText(Loc.T("Paused"), 12, PhInk, medium: true).Also(t => { t.HorizontalAlignment = HorizontalAlignment.Center; t.Margin = new Thickness(0, 6, 0, 0); }),
                PhText(Loc.T("Click to receive again"), 10, PhDim).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center),
            } },
        };
        _phCard.Children.Add(_phRim);
        _phCard.Children.Add(plate);
        _phCard.Children.Add(_phQr);
        _phCard.Children.Add(_phPaused);
        var lift = new ScaleTransform(1, 1);
        _phCard.RenderTransformOrigin = new Point(0.5, 0.5);
        _phCard.RenderTransform = lift;
        void Lift(double to) { var a = new DoubleAnimation(to, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 260)) { EasingFunction = new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.4 } }; lift.BeginAnimation(ScaleTransform.ScaleXProperty, a); lift.BeginAnimation(ScaleTransform.ScaleYProperty, a); }
        _phCard.MouseEnter += (_, _) => Lift(1.025);
        _phCard.MouseLeave += (_, _) => Lift(1);
        _phCard.MouseLeftButtonUp += (_, e) => { if (_swiping) return; e.Handled = true; if (!_phone.Running) { _settings.PhoneOn = true; _settings.Save(); PhStart(); } else PhCopyAddress(); };
        left.Children.Add(_phCard);
        _phAddr = PhText("", 10, PhDim).Also(t => { t.HorizontalAlignment = HorizontalAlignment.Center; t.VerticalAlignment = VerticalAlignment.Top; t.Margin = new Thickness(0, 6, 0, 0); t.Cursor = Cursors.Hand; t.ToolTip = Loc.T("Click to copy the address"); });
        System.Windows.Documents.Typography.SetNumeralAlignment(_phAddr, FontNumeralAlignment.Tabular);
        _phAddr.MouseLeftButtonUp += (_, e) => { e.Handled = true; PhCopyAddress(); };
        Grid.SetRow(_phAddr, 1);
        left.Children.Add(_phAddr);
        root.Children.Add(left);

        // ── the right: the state, what came and went, the actions ──
        var right = new Grid();
        Grid.SetColumn(right, 2);
        right.RowDefinitions.Add(new RowDefinition { Height = new GridLength(26) });
        right.RowDefinitions.Add(new RowDefinition());
        right.RowDefinitions.Add(new RowDefinition { Height = new GridLength(26) });
        var head = new DockPanel();
        _phDot = new Border { Width = 7, Height = 7, CornerRadius = new CornerRadius(3.5), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(1, 0, 8, 0) };
        _phStatus = PhText("", 12, PhInk, medium: true);
        var state = new DockPanel { Children = { _phDot, _phStatus }, Margin = new Thickness(0, 0, 6, 0) };
        var toggle = PhChip(null, "", () =>
        {
            bool moving = _phItems.Any(i => (i.Incoming && !i.Done && !i.Failed) || i.Sending);
            if (_phone.Running && moving && !_phStopArmed)
            {
                // a file is still on its way: a second click stops it, so a long video never gets cut by accident
                _phStopArmed = true;
                if (_phToggleText != null) { _phToggleText.Text = Loc.T("Stop anyway?"); ShowTip(_phToggleText, Loc.T("A file is still on its way · click again to stop")); }
                Tremble(Color.FromRgb(0xFF, 0x9F, 0x0A));
                After(3000, () => { _phStopArmed = false; PhPaintState(); });
                return;
            }
            _phStopArmed = false;
            _settings.PhoneOn = !_phone.Running;
            _settings.Save();
            if (_phone.Running) PhStop(); else PhStart();
            FeelSound(Services.Sfx.Cue.Tap);
        }, quiet: false);
        _phToggleText = (TextBlock)((StackPanel)toggle.Child).Children[^1];
        toggle.HorizontalAlignment = HorizontalAlignment.Right;
        DockPanel.SetDock(toggle, Dock.Right);
        head.Children.Add(toggle);
        head.Children.Add(state);
        right.Children.Add(head);

        _phListHost = new Grid { Margin = new Thickness(0, 4, 0, 4) };
        _phList = new StackPanel();
        _phScroll = new ScrollViewer { Content = _phList, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, PanningMode = PanningMode.VerticalOnly };
        _phListHost.Children.Add(_phScroll);
        Grid.SetRow(_phListHost, 1);
        right.Children.Add(_phListHost);

        var chips = new DockPanel { VerticalAlignment = VerticalAlignment.Center };
        var folder = PhChip("", new DirectoryInfo(PhoneFolder).Name, PhPickFolder, quiet: true);
        folder.ToolTip = string.Format(Loc.T("Saved to {0} · click to change"), PhoneFolder);
        folder.MouseRightButtonUp += (_, e) => { e.Handled = true; DlOpen(PhoneFolder, select: false); };
        var send = PhChip("", Loc.T("Send files"), PhPickToShare, quiet: false).Also(c => { c.Margin = new Thickness(6, 0, 0, 0); c.ToolTip = Loc.T("Files you pick (or drop here) show on your phone's page, ready to save"); });
        var clipboard = PhChip("", Loc.T("Clipboard"), () =>
        {
            try { if (Clipboard.ContainsText() && Clipboard.GetText().Trim() is { Length: > 0 } t) PhShare(null, t); else if (Clipboard.ContainsFileDropList()) foreach (var f in Clipboard.GetFileDropList()) if (f != null && File.Exists(f)) PhShare(f, null); }
            catch (Exception ex) { AppLog.Write("phone: clipboard: " + ex.Message); }
        }, quiet: false).Also(c => { c.Margin = new Thickness(6, 0, 0, 0); c.Padding = new Thickness(7, 0, 7, 0); ((StackPanel)c.Child).Children.RemoveAt(1); ((FrameworkElement)((StackPanel)c.Child).Children[0]).Margin = new Thickness(0); c.ToolTip = Loc.T("What you copied, on your phone's page"); });
        foreach (var chip in new[] { clipboard, send }) { DockPanel.SetDock(chip, Dock.Right); chips.Children.Add(chip); }
        send.MaxWidth = 116;
        send.Padding = new Thickness(6, 0, 6, 0);
        chips.Children.Add(folder);
        Grid.SetRow(chips, 2);
        right.Children.Add(chips);
        root.Children.Add(right);
        _phPage.Children.Add(root);

        _phList.Children.Clear();
        foreach (var it in _phItems) { it.Row = null; it.Actions = null; it.Title = it.Meta = null; it.Fill = null; }
        PhAppendRows();
        _phScroll.ScrollChanged += (_, e) =>
        {
            if (e.VerticalChange > 0 && _phScroll.ScrollableHeight - e.VerticalOffset < 85) PhAppendRows();
        };
        PhPaintState();
    }

    Border PhChip(string? glyph, string text, Action act, bool quiet)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        if (glyph != null) row.Children.Add(PhGlyph(glyph, 10, quiet ? PhDim : PhInk).Also(g => g.Margin = new Thickness(0, 0, 6, 0)));
        var label = PhText(text, 11, quiet ? PhDim : PhInk);
        if (quiet) label.MaxWidth = 58;
        if (glyph == "\uE898")
            row.Children.Add(new Viewbox { MaxWidth = 88, StretchDirection = StretchDirection.DownOnly, Child = label });
        else row.Children.Add(label);
        var rest = quiet ? (Brush)Brushes.Transparent : Frozen(glyph == "\uE898" ? A(BarAccent(), 0x45) : Color.FromArgb(0x1D, 0xFF, 0xFF, 0xFF));
        var chip = new Border { Height = 26, CornerRadius = new CornerRadius(CallsLook().Neon ? 2 : 9), Padding = quiet ? new Thickness(2, 0, 2, 0) : new Thickness(10, 0, 10, 0), Cursor = Cursors.Hand, Child = row, Background = rest };
        chip.MouseEnter += (_, _) => chip.Background = Frozen(Color.FromArgb(0x24, 0xFF, 0xFF, 0xFF));
        chip.MouseLeave += (_, _) => chip.Background = rest;
        chip.MouseLeftButtonDown += (_, e) => { e.Handled = true; _maybeSwipe = false; };
        chip.MouseLeftButtonUp += (_, e) => { e.Handled = true; act(); };
        return chip;
    }

    // The image, label and copy action always refer to one address snapshot.
    // An old scan must never put a stopped or rotated pairing code back.
    void PhResetAddress()
    {
        _phGeneration++;
        _phLooking = false;
        _phCheckedAt = 0;
        _phIp = null;
        _phQrFor = "";
        _phCodeImage = null;
        if (_phQr != null) _phQr.Source = null;
    }

    static BitmapSource PhCodeBitmap(string address)
    {
        using var generator = new QRCoder.QRCodeGenerator();
        using var data = generator.CreateQrCode(address, QRCoder.QRCodeGenerator.ECCLevel.L);
        // A single frozen image replaces hundreds of vector shapes. The card
        // supplies the quiet zone around the matrix.
        const int quiet = 4;
        int n = data.ModuleMatrix.Count - 2 * quiet;
        var pixels = new byte[n * n];
        for (int y = 0; y < n; y++)
            for (int x = 0; x < n; x++)
                pixels[y * n + x] = data.ModuleMatrix[y + quiet][x + quiet] ? (byte)14 : (byte)244;
        var image = BitmapSource.Create(n, n, 96, 96, PixelFormats.Gray8, null, pixels, n);
        image.Freeze();
        return image;
    }

    async void PhRefreshAddress()
    {
        if (!_phone.Running || _phLooking || (_phCheckedAt != 0 && Environment.TickCount64 - _phCheckedAt < 5000)) return;
        _phLooking = true;
        int generation = _phGeneration;
        int port = _phone.Port;
        string token = _phone.Token, previous = _phQrFor;
        try
        {
            var result = await Task.Run(() =>
            {
                string? ip = PhoneLink.LanAddress();
                string url = ip == null ? "" : $"http://{ip}:{port}/{token}";
                return (ip, url, image: url.Length > 0 && url != previous ? PhCodeBitmap(url) : null);
            });
            if (generation != _phGeneration || !_phone.Running) return;
            _phCheckedAt = Environment.TickCount64;
            _phIp = result.ip;
            if (result.url != previous)
            {
                _phQrFor = result.url;
                _phCodeImage = result.image;
                if (_phQr != null) _phQr.Source = result.image;
            }
        }
        catch (Exception ex) { AppLog.Write("phone: address refresh failed " + ex.GetType().Name); }
        finally
        {
            if (generation == _phGeneration)
            {
                _phLooking = false;
                PhPaintState();
            }
        }
    }

    void PhPaintAddress()
    {
        if (_phAddr == null) return;
        string? ip = _phFake ? "192.168.1.23" : _phIp;
        // the address stays hidden unless asked for (Settings → Phone): the QR code carries it, and a stream or a screen share never shows it
        _phAddr.IsHitTestVisible = PhOn;
        _phAddr.Text = !PhOn ? Loc.T("Not receiving") : ip == null ? (_phLooking ? "…" : Loc.T("No Wi-Fi connection"))
            : _settings.PhoneShowAddress ? $"{ip}:{(_phFake ? 48654 : _phone.Port)}" : Loc.T("Copy the address");
    }

    void PhCopyAddress()
    {
        if (!_phone.Running) return;
        if (_phQrFor.Length == 0) { _phCheckedAt = 0; PhRefreshAddress(); return; }
        string url = _phQrFor;
        try { Clipboard.SetText(url); FeelSound(Services.Sfx.Cue.Tap); if (_phAddr != null) ShowTip(_phAddr, Loc.T("Address copied")); } catch { }
    }

    void PhPaintState()
    {
        if (_phStatus == null || _phDot == null || _phPaused == null || _phToggleText == null) return;
        bool on = PhOn;
        int coming = _phItems.Count(i => i.Incoming && !i.Done && !i.Failed);
        int going = _phItems.Count(i => i.Sending);
        _phStatus.Text = !on ? Loc.T("Not receiving")
            : going > 0 && coming == 0 ? Loc.T("Sending to your phone…")
            : coming > 0 ? (coming == 1 ? Loc.T("Receiving…") : string.Format(Loc.T("Receiving {0} files…"), coming))
            : _phPhoneHere ? string.Format(Loc.T("{0} connected"), _phPhone)
            : _phIp == null && !_phFake ? (_phLooking ? "…" : Loc.T("Connect to Wi-Fi first")) : Loc.T("Ready for your phone");
        _phDot.Background = Frozen(!on ? Color.FromArgb(0x55, 0xFF, 0xFF, 0xFF) : _phPhoneHere || coming > 0 || going > 0 ? PhGreen : Color.FromRgb(0xFF, 0x9F, 0x0A));
        if (!_phStopArmed) _phToggleText.Text = on ? Loc.T("Stop") : Loc.T("Start");
        bool show = !on;
        if ((_phPaused.Visibility == Visibility.Visible) != show || (show && _phPaused.Opacity < 1))
        {
            _phPaused.Visibility = Visibility.Visible;
            var a = new DoubleAnimation(show ? 1 : 0, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 240));
            if (!show) a.Completed += (_, _) => { if (PhOn) _phPaused.Visibility = Visibility.Collapsed; };
            _phPaused.BeginAnimation(OpacityProperty, a);
        }

        PhPaintAddress();
        PhPaintRim();
        if (_phList != null && _phItems.Count == 0 && _phList.Children.Count == 0) PhEmpty();
    }

    /// <summary>The rim: a breath while it waits for a phone, a steady green once one is there, a ring filling while a file comes.</summary>
    void PhPaintRim()
    {
        if (_phRim == null) return;
        long size = 0, got = 0;
        bool incoming = false;
        foreach (var item in _phItems)
        {
            if (!item.Incoming || item.Done || item.Failed) continue;
            incoming = true;
            size += item.Size;
            got += item.Bytes;
        }
        if (incoming || !PhOn || _phPhoneHere) _phBreathing = false;
        if (incoming)
        {
            size = Math.Max(1, size);
            double perimeter = 2 * (158 + 158) - (8 - 2 * Math.PI) * 26, k = Math.Clamp((double)got / size, 0, 1);
            _phRim.BeginAnimation(OpacityProperty, null);
            _phRim.Opacity = 1;
            _phRim.Stroke = Frozen(LineInkOr(PhGreen));
            _phRim.StrokeDashArray = new DoubleCollection { Math.Max(0.01, perimeter * k / 2), perimeter };
            return;
        }
        _phRim.StrokeDashArray = null;
        if (!PhOn) { _phRim.BeginAnimation(OpacityProperty, null); _phRim.Opacity = 0; return; }
        if (_phPhoneHere) { _phRim.Stroke = Frozen(PhGreen); _phRim.BeginAnimation(OpacityProperty, null); _phRim.Opacity = 0.55; return; }
        _phRim.Stroke = Frozen(Colors.White);
        PhBreathe(_phPage?.IsVisible == true && _mode == Mode.Expanded && _page == PhonePage);
    }

    Color LineInkOr(Color fallback) => CustomAccent is { } c && c != Colors.White ? c : fallback;

    void PhBreathe(bool on)
    {
        if (_phRim == null || _phPhoneHere || !PhOn || _phItems.Any(i => i.Incoming && !i.Done && !i.Failed)) return;
        if (_phBreathing && on && !ReduceMotion) return;
        _phBreathing = on && !ReduceMotion;
        if (!_phBreathing) { _phRim.BeginAnimation(OpacityProperty, null); _phRim.Opacity = 0.18; return; }
        var a = new DoubleAnimation(0.08, 0.42, TimeSpan.FromMilliseconds(1600)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } };
        Timeline.SetDesiredFrameRate(a, 30);
        _phRim.BeginAnimation(OpacityProperty, a);
    }

    void PhRimPulse(Color c)
    {
        if (_phCard == null || ReduceMotion) return;
        var ring = new Rectangle { Width = 150, Height = 150, RadiusX = 22, RadiusY = 22, Stroke = Frozen(c), StrokeThickness = 2, IsHitTestVisible = false, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(1, 1) };
        _phCard.Children.Add(ring);
        var grow = new DoubleAnimation(1, 1.14, TimeSpan.FromMilliseconds(620)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
        var fade = new DoubleAnimation(0.9, 0, TimeSpan.FromMilliseconds(620));
        fade.Completed += (_, _) => _phCard.Children.Remove(ring);
        ring.RenderTransform.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
        ring.RenderTransform.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
        ring.BeginAnimation(OpacityProperty, fade);
    }

    void PhEmpty()
    {
        if (_phList == null) return;
        _phList.Children.Clear();
        var steps = new StackPanel { Margin = new Thickness(0, 8, 0, 0) };
        foreach (var (n, t) in new[] { ("1", Loc.T("Open your phone's camera, point it at the code")), ("2", Loc.T("Tap the link, choose photos or files")), ("3", Loc.T("They land here, and in your folder")) })
        {
            var row = new Grid { Margin = new Thickness(0, 0, 0, 9) };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(26) });
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.Children.Add(new Border { Width = 18, Height = 18, CornerRadius = new CornerRadius(9), Background = Frozen(A(BarAccent(), 0x26)), BorderBrush = Frozen(A(BarAccent(), 0x65)), BorderThickness = new Thickness(1), HorizontalAlignment = HorizontalAlignment.Left,
                Child = PhText(n, 10, PhInk, medium: true).Also(x => x.HorizontalAlignment = HorizontalAlignment.Center) });
            var words = PhText(t, 11, PhDim);
            words.TextWrapping = TextWrapping.Wrap;
            Grid.SetColumn(words, 1);
            row.Children.Add(words);
            steps.Children.Add(row);
        }
        var drop = PhText(Loc.T("Drop files here to send them to the phone"), 10, Frozen(Color.FromArgb(0x98, 0xFF, 0xFF, 0xFF)));
        drop.TextWrapping = TextWrapping.Wrap;
        drop.Margin = new Thickness(0, 2, 0, 0);
        steps.Children.Add(drop);
        _phList.Children.Add(steps);
    }

    // ───────────── the rows ─────────────

    void PhAppendRows()
    {
        foreach (var item in _phItems.Where(i => i.Row == null).Take(10)) PhAddRow(item, animate: false, atEnd: true);
    }

    void PhAddRow(PhoneItem it, bool animate, bool atEnd = false)
    {
        if (_phList == null) return;
        if (!atEnd && _phList.Children.Count >= 18 && _phScroll?.VerticalOffset <= 0 &&
            _phList.Children[^1] is Border last && last.Tag is PhoneItem remove)
        {
            _phList.Children.Remove(last);
            remove.Row = remove.Fill = null;
            remove.Title = remove.Meta = null;
            remove.Actions = null;
        }
        if (_phItems.Count == 1 || _phList.Children.Count > 0 && _phList.Children[0] is StackPanel) _phList.Children.Clear(); // (the steps go)
        var g = new Grid { Height = 36 };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(34) });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var thumb = new Border { Width = 26, Height = 26, CornerRadius = new CornerRadius(CallsLook().Neon ? 0 : 7), Background = PhFaint, HorizontalAlignment = HorizontalAlignment.Left, ClipToBounds = true };
        thumb.Child = it.Text != null ? PhGlyph(LooksLikeLink(it.Text) ? "" : "", 11, PhDim)
            : it.Incoming ? PhText(System.IO.Path.GetExtension(it.Name).TrimStart('.').ToUpperInvariant() is { Length: > 0 and <= 4 } ext ? ext : "FILE", 7.5, PhDim, medium: true).Also(t => t.HorizontalAlignment = HorizontalAlignment.Center)
            : PhGlyph("", 11, PhDim);
        g.Children.Add(thumb);
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        Grid.SetColumn(words, 1);
        var name = it.Title = PhText(it.Text != null ? it.Text.Replace('\n', ' ') : it.Name, 11.5, PhInk, medium: true);
        it.Meta = PhText("", 10, PhDim);
        words.Children.Add(name);
        words.Children.Add(it.Meta);
        g.Children.Add(words);
        var actions = it.Actions = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Opacity = 0.56 };
        Grid.SetColumn(actions, 2);
        g.Children.Add(actions);
        Border Act(string glyph, string tip, Action act)
        {
            var b = new Border { Width = 24, Height = 24, CornerRadius = new CornerRadius(12), Background = Brushes.Transparent, Cursor = Cursors.Hand, ToolTip = tip, Child = PhGlyph(glyph, 11, PhInk), Margin = new Thickness(2, 0, 0, 0) };
            b.MouseEnter += (_, _) => b.Background = PhFaint;
            b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
            b.MouseLeftButtonDown += (_, e) => { e.Handled = true; _maybeSwipe = false; };
            b.MouseLeftButtonUp += (_, e) => { e.Handled = true; act(); };
            return b;
        }
        if (it.Incoming && it.Text == null)
        {
            actions.Children.Add(Act("", Loc.T("Show in folder"), () => { if (it.Path != null) DlOpen(it.Path, select: true); }));
            actions.Children.Add(Act("", Loc.T("Copy"), () => PhCopy(it)));
        }
        else if (it.Text != null) actions.Children.Add(Act("", Loc.T("Copy"), () => PhCopy(it)));
        actions.Children.Add(Act("", it.Incoming ? Loc.T("Remove from the list (the file stays)") : Loc.T("Stop sharing"), () => PhRemove(it)));
        // the bar under a file on its way
        it.Fill = new Border { Height = 2, CornerRadius = new CornerRadius(1), VerticalAlignment = VerticalAlignment.Bottom, RenderTransform = new ScaleTransform(0, 1), Background = Frozen(LineInkOr(PhGreen)), Margin = new Thickness(34, 0, 0, 2) };
        Grid.SetColumnSpan(it.Fill, 3);
        g.Children.Add(it.Fill);
        var row = new Border { Tag = it, Child = g, CornerRadius = new CornerRadius(CallsLook().Neon ? 0 : 10), Padding = new Thickness(4, 0, 4, 0), Background = Brushes.Transparent, Margin = new Thickness(0, 0, 0, 2), Cursor = Cursors.Hand };
        row.MouseEnter += (_, _) => { row.Background = Frozen(Color.FromArgb(0x0D, 0xFF, 0xFF, 0xFF)); actions.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 120))); };
        row.MouseLeave += (_, _) => { row.Background = Brushes.Transparent; actions.BeginAnimation(OpacityProperty, new DoubleAnimation(0.56, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 160))); };
        // a click opens (text: copies); a drag up or down takes the file into any app
        Point down = default; bool dragged = false;
        row.PreviewMouseLeftButtonDown += (_, e) => { down = e.GetPosition(this); dragged = false; };
        row.PreviewMouseMove += (_, e) =>
        {
            if (it.Path == null || !it.Done || e.LeftButton != MouseButtonState.Pressed || _swiping || _dragOut) return;
            var at = e.GetPosition(this);
            double dx = at.X - down.X, dy = at.Y - down.Y;
            if (Math.Abs(dy) < 8 || Math.Abs(dy) < Math.Abs(dx) || !File.Exists(it.Path)) return;
            _dragOut = true; _maybeSwipe = false; dragged = true;
            try { DragDrop.DoDragDrop(row, new DataObject(DataFormats.FileDrop, new[] { it.Path }), DragDropEffects.Copy | DragDropEffects.Move); } catch { }
            finally { _dragOut = false; }
            e.Handled = true;
        };
        row.MouseLeftButtonUp += (_, e) =>
        {
            if (dragged || _swiping || !it.Done) return;
            e.Handled = true;
            FeelSound(Services.Sfx.Cue.Tap);
            if (it.Text != null) PhCopy(it);
            else if (it.Path != null && File.Exists(it.Path)) DlOpen(it.Path, select: false);
        };
        row.ToolTip = it.Path ?? it.Text;
        it.Row = row;
        if (atEnd) _phList.Children.Add(row); else _phList.Children.Insert(0, row);
        if (it.Thumb != null) PhShowThumb(it);
        PhPaintRow(it);
        if (animate && !ReduceMotion)
        {
            var shift = new TranslateTransform(0, -8);
            row.RenderTransform = shift;
            row.Opacity = 0;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            shift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(300)) { EasingFunction = ease });
            row.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(260)) { EasingFunction = ease });
        }
    }

    void PhPaintRow(PhoneItem it)
    {
        if (it.Meta == null || it.Fill == null || it.Row == null) return;
        if (it.Incoming && it.Text == null && it.Actions != null)
        {
            if (it.Title != null) it.Title.Text = it.Name;
            it.Row.ToolTip = it.Path ?? it.Name;
            // Copy and reveal only have a target once the receiver has committed the file.
            for (int i = 0; i < it.Actions.Children.Count - 1; i++)
                it.Actions.Children[i].Visibility = it.Done && !it.Failed ? Visibility.Visible : Visibility.Collapsed;
        }
        it.Row.Cursor = it.Done ? Cursors.Hand : Cursors.Arrow;
        var fill = it.Fill;
        var scale = (ScaleTransform)fill.RenderTransform;
        void Progress(double fraction)
        {
            fill.BeginAnimation(OpacityProperty, null);
            fill.Opacity = 1;
            if (ReduceMotion || !fill.IsVisible || fraction <= 0)
            {
                scale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                scale.ScaleX = fraction;
            }
            else scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(fraction, TimeSpan.FromMilliseconds(115)));
        }
        void Finish()
        {
            if (ReduceMotion || !fill.IsVisible || scale.ScaleX <= 0) { Progress(0); return; }
            Progress(1);
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(320));
            fade.Completed += (_, _) => Progress(0);
            fill.BeginAnimation(OpacityProperty, fade);
        }
        string when = it.At.ToString("t", CultureInfo.CurrentCulture);
        if (it.Failed) { it.Meta.Text = Loc.T("Didn't arrive"); it.Meta.Foreground = Frozen(Color.FromRgb(0xFF, 0x69, 0x61)); Progress(0); return; }
        if (!it.Incoming)
        {
            if (it.Sending && it.Size > 0)
            {
                double k = Math.Clamp((double)it.Bytes / it.Size, 0, 1);
                it.Meta.Text = string.Format(Loc.T("On its way to your phone · {0}%"), Math.Round(k * 100));
                it.Meta.Foreground = PhDim;
                Progress(k);
                return;
            }
            if (it.Delivered)
            {
                it.Meta.Text = $"{Loc.T("On your phone")} ✓ · {it.At.ToString("t", CultureInfo.CurrentCulture)}";
                it.Meta.Foreground = Frozen(PhGreen);
                Finish();
                return;
            }
            it.Meta.Text = it.Text != null ? Loc.T("Text · on your phone's page") : $"{SystemMonitor.Bytes(it.Size)} · {Loc.T("waiting on your phone's page")}";
            Progress(0);
            return;
        }
        if (it.Text != null) { it.Meta.Text = (_settings.PhoneCopyText ? Loc.T("Text · copied") : Loc.T("Text · click to copy")) + " · " + when; Progress(0); return; }
        if (!it.Done)
        {
            double k = it.Size > 0 ? Math.Clamp((double)it.Bytes / it.Size, 0, 1) : 0;
            it.Meta.Text = $"{k * 100:0}% · {SystemMonitor.Bytes(it.Bytes)} / {SystemMonitor.Bytes(it.Size)}";
            Progress(k);
            return;
        }
        it.Meta.Text = $"{SystemMonitor.Bytes(it.Size)} · {when}";
        Finish();
    }

    /// <summary>A picture's small preview, read off the window's thread.</summary>
    async void PhThumb(PhoneItem it)
    {
        if (it.Path is not { } p || !PhIsPicture(p)) return;
        var img = await Task.Run(() =>
        {
            try
            {
                var b = new BitmapImage();
                b.BeginInit(); b.CacheOption = BitmapCacheOption.OnLoad; b.DecodePixelWidth = 72; b.UriSource = new Uri(p); b.EndInit(); b.Freeze();
                return (ImageSource)b;
            }
            catch { return null; }
        });
        if (img == null) return;
        it.Thumb = img;
        PhShowThumb(it);
    }

    void PhShowThumb(PhoneItem it)
    {
        if (it.Row?.Child is not Grid g || g.Children[0] is not Border thumb || it.Thumb == null) return;
        var pic = new Rectangle { Fill = new ImageBrush(it.Thumb) { Stretch = Stretch.UniformToFill } };
        RenderOptions.SetBitmapScalingMode(pic, BitmapScalingMode.HighQuality);
        thumb.Child = pic;
        if (!ReduceMotion) { pic.Opacity = 0; pic.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(260))); }
    }

    void PhCopy(PhoneItem it)
    {
        try
        {
            if (it.Text != null) Clipboard.SetText(it.Text);
            else if (it.Path != null && PhIsPicture(it.Path) && it.Thumb != null)
            {
                var full = new BitmapImage(); full.BeginInit(); full.CacheOption = BitmapCacheOption.OnLoad; full.UriSource = new Uri(it.Path); full.EndInit();
                Clipboard.SetImage(full);
            }
            else if (it.Path != null) Clipboard.SetFileDropList(new System.Collections.Specialized.StringCollection { it.Path });
            FeelSound(Services.Sfx.Cue.Tap);
            if (it.Row != null) ShowTip(it.Row, Loc.T("Copied"));
        }
        catch (Exception ex) { AppLog.Write("phone: copy: " + ex.Message); }
    }

    void PhRemove(PhoneItem it)
    {
        if (!it.Incoming) _phone.Unshare(it.Id);
        _phItems.Remove(it);
        if (it.Row is { } row && _phList != null)
        {
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(ReduceMotion ? 1 : 180));
            fade.Completed += (_, _) => { _phList.Children.Remove(row); if (_phItems.Count == 0) PhEmpty(); else if (_phList.Children.Count < 6) PhAppendRows(); };
            row.BeginAnimation(OpacityProperty, fade);
        }
        FeelSound(Services.Sfx.Cue.Tap);
    }

    void PhPickFolder()
    {
        FeelSound(Services.Sfx.Cue.Tap);
        var dlg = new Microsoft.Win32.OpenFolderDialog { Title = Loc.T("Where should files from your phone go?"), InitialDirectory = Directory.Exists(PhoneFolder) ? PhoneFolder : Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) };
        _expandedAt = DateTime.UtcNow.AddMinutes(10);
        bool picked = false;
        try { picked = dlg.ShowDialog(this) == true; } catch (Exception ex) { AppLog.Write("phone: folder: " + ex.Message); }
        _expandedAt = DateTime.UtcNow;
        if (!picked) return;
        _settings.PhoneFolder = dlg.FolderName;
        _settings.Save();
        PhRender();
    }

    void PhPickToShare()
    {
        FeelSound(Services.Sfx.Cue.Tap);
        var dlg = new Microsoft.Win32.OpenFileDialog { Title = Loc.T("Send to your phone"), Multiselect = true };
        _expandedAt = DateTime.UtcNow.AddMinutes(10);
        bool picked = false;
        try { picked = dlg.ShowDialog(this) == true; } catch (Exception ex) { AppLog.Write("phone: pick: " + ex.Message); }
        _expandedAt = DateTime.UtcNow;
        if (!picked) return;
        foreach (var f in dlg.FileNames) PhShare(f, null);
    }

    // ───────────── a look at it (developer: DYNAMICNOTCH_OPEN=phone-look:<folder>) ─────────────

    internal void PhoneLook(string dir)
    {
        Directory.CreateDirectory(dir);
        void Save(string name)
        {
            var el = _phPage!;
            for (int i = 0; i < 2; i++) { el.Measure(new Size(PageWidth, 216)); el.Arrange(new Rect(0, 0, PageWidth, 216)); el.UpdateLayout(); foreach (var it in _phItems) PhPaintRow(it); }
            var dv = new DrawingVisual();
            using (var dc = dv.RenderOpen())
            {
                dc.DrawRectangle(Brushes.Black, null, new Rect(0, 0, PageWidth, 216));
                dc.DrawRectangle(new VisualBrush(el) { Stretch = Stretch.None, AlignmentX = AlignmentX.Left, AlignmentY = AlignmentY.Top, ViewboxUnits = BrushMappingMode.Absolute, Viewbox = new Rect(0, 0, PageWidth, 216), ViewportUnits = BrushMappingMode.Absolute, Viewport = new Rect(0, 0, PageWidth, 216) }, null, new Rect(0, 0, PageWidth, 216));
            }
            var rtb = new RenderTargetBitmap((int)PageWidth * 2, 432, 192, 192, PixelFormats.Pbgra32);
            rtb.Render(dv);
            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(rtb));
            using var f = File.Create(System.IO.Path.Combine(dir, name + ".png"));
            enc.Save(f);
        }
        var keep = _phPage;
        try
        {
            _phFake = true;
            _phPage = new Grid { Width = PageWidth, Height = 216 };
            PhRender();
            _phQr!.Source = PhCodeBitmap("http://192.168.1.23:48654/" + PhoneLink.NewToken());
            _phQr!.BeginAnimation(OpacityProperty, null); _phQr.Opacity = 1; // (no time passes here for its fade)
            Save("phone-ready");
            _phItems.AddRange(new[]
            {
                new PhoneItem { Id = "a", Name = "IMG_4821.HEIC", Size = 3_400_000, Bytes = 1_500_000 },
                new PhoneItem { Id = "b", Name = "https://www.youtube.com/watch?v=dQw4w9WgXcQ", Text = "https://www.youtube.com/watch?v=dQw4w9WgXcQ", Size = 43, Done = true },
                new PhoneItem { Id = "c", Name = "IMG_4820.JPG", Size = 2_100_000, Bytes = 2_100_000, Done = true, Path = "x" },
                new PhoneItem { Id = "d", Name = "Report.pdf", Size = 820_000, Done = true, Incoming = false, Path = "y" },
            });
            _phPhoneHere = true; _phPhone = "iPhone";
            PhRender();
            _phQr!.Source = PhCodeBitmap("http://192.168.1.23:48654/" + PhoneLink.NewToken());
            _phQr!.BeginAnimation(OpacityProperty, null); _phQr.Opacity = 1;
            Save("phone-busy");
        }
        catch (Exception ex) { AppLog.Write("phone look: " + ex); }
        finally
        {
            _phFake = false; _phPhoneHere = false; _phItems.Clear(); _phPage = keep; _phCard = null; _phQrFor = "";
            AppLog.Write("phone look done");
        }
    }

    /// <summary>Settings changed (the folder, the code): drawn again.</summary>
    internal void PrefPhoneChanged() { if (_phCard != null) PhRender(); }
}
