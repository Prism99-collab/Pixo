using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using DynamicNotch.Controls;
using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

/// <summary>
/// The shelf: drag a file (or text, or a link) up to the notch and it keeps it until you drag it out
/// into another app. The notch is click-through, so it only listens for drops while something is being
/// dragged toward it; a normal click on a tab under it never wakes this up.
/// </summary>
public partial class NotchWindow
{
    /// <summary>One thing on the shelf: a file / folder, or a piece of text.</summary>
    sealed record ShelfItem(string? Path, string? Text)
    {
        [JsonIgnore] public string Name => Path != null ? System.IO.Path.GetFileName(Path.TrimEnd('\\')) is { Length: > 0 } n ? n : Path : OneLine(Text ?? "");
        // a file on a network share is taken as there (asking an offline share can keep the notch waiting half a minute)
        [JsonIgnore] public bool Exists => Path == null || OnNetwork(Path) || File.Exists(Path) || Directory.Exists(Path);
        /// <summary>Really gone: its drive is there but the file isn't (one on an unplugged USB stick or network drive stays kept).</summary>
        [JsonIgnore] public bool Gone => Path != null && !Exists && System.IO.Path.GetPathRoot(Path) is { Length: > 0 } root && Directory.Exists(root);

        /// <summary>On a network share or a mapped network drive (Windows answers that at once, without asking the share).</summary>
        public static bool OnNetwork(string path)
        {
            try
            {
                if (path.StartsWith(@"\\")) return true;
                return System.IO.Path.GetPathRoot(path) is { Length: > 0 } root && new DriveInfo(root).DriveType == DriveType.Network;
            }
            catch { return false; }
        }
        static string OneLine(string t) => string.Join(" ", t.Split(new[] { '\r', '\n', '\t' }, StringSplitOptions.RemoveEmptyEntries));
    }

    const int ShelfMax = 12;
    readonly List<ShelfItem> _shelf = new();
    bool _dropArmed, _dropHot, _shelfTab = true;
    DateTime _pressAtTime, _lastDragOver;
    POINT _pressAtPoint;
    bool _leftWasDown;
    static string ShelfFile => Path.Combine(Settings.Folder, "shelf.json");

    void WireShelf()
    {
        LoadShelf();
        LoadClips(); // the clipboard history from last time
        NotifHistory.Preload(); // two weeks of notifications, read in the background (the first one never waits for the disk)
        DragEnter += OnShelfDragEnter;
        DragOver += OnShelfDragOver;
        DragLeave += (_, e) => e.Handled = true; // leaving is decided by the drag going quiet (see UpdateDropArming)
        Drop += OnShelfDrop;
        ShelfTab.Click += (_, _) => { _shelfTab = true; RenderShelfOrRecent(); };
        RecentTab.Click += (_, _) => { _shelfTab = false; RenderShelfOrRecent(); };
        ShelfClear.Click += (_, _) =>
        {
            if (!_shelfTab) { ClearRecent(); return; } // on Recent: hide the list (the files stay)
            foreach (var i in _shelf) Forget(i); _shelf.Clear(); SaveShelf(); RenderShelfOrRecent();
        };

        // the drop zone's life: marching dashed outline and a bobbing arrow (only animate while it's on screen)
        DropPanel.IsVisibleChanged += (_, _) =>
        {
            if (DropPanel.IsVisible && !Eco)
            {
                var march = new DoubleAnimation(0, -10.8, TimeSpan.FromSeconds(0.9)) { RepeatBehavior = RepeatBehavior.Forever };
                Timeline.SetDesiredFrameRate(march, 40);
                DropOutline.BeginAnimation(System.Windows.Shapes.Shape.StrokeDashOffsetProperty, march);
                var bob = new DoubleAnimation(-3, 3, TimeSpan.FromSeconds(0.55))
                { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut } };
                Timeline.SetDesiredFrameRate(bob, 40);
                DropArrowShift.BeginAnimation(TranslateTransform.YProperty, bob);
            }
            else
            {
                DropOutline.BeginAnimation(System.Windows.Shapes.Shape.StrokeDashOffsetProperty, null);
                DropArrowShift.BeginAnimation(TranslateTransform.YProperty, null);
            }
        };
    }

    // ───────────────────────────── catching a drag ─────────────────────────────

    /// <summary>
    /// Arms the drop catcher only for a real drag heading to the notch: left button held for a moment,
    /// the cursor travelled from where it was pressed, and it is now near the notch. Disarms on release.
    /// </summary>
    void UpdateDropArming(POINT p)
    {
        if (_dropLook) return; // (the developer's picture of the drop zone holds it open without a drag)
        bool left = (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0;
        var now = DateTime.UtcNow;
        if (left && !_leftWasDown) { _pressAtTime = now; _pressAtPoint = p; }
        _leftWasDown = left;

        if (!left || !_settings.ShelfDrop || _settings.Locked)
        {
            if (_dropArmed) SetDropArmed(false);
            if (_mode == Mode.Drop) LeaveDropZone();
            return;
        }
        double cx = _winLeft + _winW / 2.0;
        // it wakes only when the dragged thing is on the notch itself (a few pixels of slack), never just
        // because something is being dragged somewhere near the top of the screen (desktop icons, tabs...)
        double halfW = (Math.Max(_sw.Value, IdleSize.Width) / 2 + 12) * _scale;
        double bottom = _mon.Top + (Math.Max(_sh.Value, IdleSize.Height) + 10) * _scale;
        bool onNotch = p.Y >= _mon.Top && Math.Abs(p.X - cx) <= halfW && p.Y <= bottom;
        // once it's a drop zone, it stays while the cursor is over that bigger shape
        bool overZone = p.Y >= _mon.Top && Math.Abs(p.X - cx) <= (DropSize.Width / 2 + 30) * _scale && p.Y - _mon.Top <= (DropSize.Height + 30) * _scale;
        // dragged away: the cursor left the zone and the drag stopped reaching us (holding still over it is fine)
        if (_mode == Mode.Drop && !overZone && (now - _lastDragOver).TotalMilliseconds > 350) { LeaveDropZone(); return; }
        if (_dropArmed && !onNotch && _mode != Mode.Drop) { SetDropArmed(false); return; } // passed over it and went on
        if (_dropArmed || _hidden || _mode is Mode.Expanded or Mode.Game) return;

        double dx = p.X - _pressAtPoint.X, dy = p.Y - _pressAtPoint.Y;
        bool travelled = dx * dx + dy * dy > 60 * 60 * _scale * _scale;
        bool held = (now - _pressAtTime).TotalMilliseconds > 220;
        if (travelled && held && onNotch) SetDropArmed(true);
    }

    void SetDropArmed(bool on)
    {
        _dropArmed = on;
        // the catcher covers the notch and a few pixels around it, nothing more
        DropCatcher.Width = Math.Max(_sw.Value, IdleSize.Width) + 24;
        DropCatcher.Height = Math.Max(_sh.Value, IdleSize.Height) + 10;
        DropCatcher.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        RefreshClickThrough();
    }

    static bool HasShelfData(IDataObject d) =>
        d.GetDataPresent(DataFormats.FileDrop) || d.GetDataPresent(DataFormats.UnicodeText) || d.GetDataPresent(DataFormats.Text) ||
        d.GetDataPresent(DataFormats.Bitmap) || d.GetDataPresent("PNG") || d.GetDataPresent("FileGroupDescriptorW");

    void OnShelfDragEnter(object sender, DragEventArgs e)
    {
        // our own drag (a file taken out of the shelf or the lists): the open notch stays open, it isn't a drop zone
        if (_dragOut || !HasShelfData(e.Data) || !_settings.ShelfDrop || _settings.Locked) { e.Effects = DragDropEffects.None; e.Handled = true; return; }
        _lastDragOver = DateTime.UtcNow;
        e.Effects = DragDropEffects.Copy;
        e.Handled = true;
        if (_mode == Mode.Drop) return;
        if (_mode == Mode.Expanded) Collapse();
        _osdTimer.Stop();
        _osd = null;
        RenderDropZone();
        SetMode(Mode.Drop);
    }

    void OnShelfDragOver(object sender, DragEventArgs e)
    {
        if (_dragOut || !HasShelfData(e.Data)) { e.Effects = DragDropEffects.None; e.Handled = true; return; }
        _lastDragOver = DateTime.UtcNow;
        e.Effects = DragDropEffects.Copy;
        e.Handled = true;
        if (_mode != Mode.Drop) { OnShelfDragEnter(sender, e); return; }
        // "hot" once the file is over the receptacle itself, not just near it
        var pos = e.GetPosition(Pill);
        DropAskOver(e.GetPosition(DropPanel)); // over Pixo, to ask about it (NotchWindow.DropAsk)
        DropToolOver(e.GetPosition(DropPanel)); // over the Toolbox, to change it (NotchWindow.Toolbox)
        bool hot = !_dropAsk && !_dropTool && pos.X >= 0 && pos.Y >= 0 && pos.X <= Pill.ActualWidth && pos.Y <= Pill.ActualHeight + 8;
        if (hot != _dropHot) SetDropHot(hot);
    }

    void SetDropHot(bool hot)
    {
        _dropHot = hot;
        ApplyShape();
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        DropFill.BeginAnimation(OpacityProperty, new DoubleAnimation(hot ? 0.16 : 0, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease });
        DropOutline.Stroke = hot ? Blue : new SolidColorBrush(Color.FromArgb(0x66, 0xFF, 0xFF, 0xFF));
        DropOutline.StrokeDashArray = hot ? null : new DoubleCollection { 3, 2.4 };
        DropTitle.Text = hot ? "Let go to keep it" : "Drop to keep it here";
        UpdateAura(hot ? ((SolidColorBrush)Blue).Color : null);
        if (hot) FlashRim(((SolidColorBrush)Blue).Color);
    }

    void CopyShelfItem(ShelfItem item, Button row)
    {
        _ignoreClipboardUntil = DateTime.UtcNow.AddMilliseconds(800);
        try { ShelfTransfer.CopyToClipboard(item.Path, item.Text); } catch { }
        FlashRow(row);
        FeelIt(Feel.Copy);
        ShowOsd("copied", "\uE8C8", null, "Copied", item.Path != null ? $"{item.Name} · Ctrl+V to paste" : "Ctrl+V to paste", null, glyphBrush: Blue, seconds: 1.6, prio: Prio.Low);
    }

    /// <summary>A picture the shelf saved itself is deleted with it; your own files are never touched.</summary>
    static void Forget(ShelfItem item)
    {
        if (item.Path == null || !ShelfTransfer.IsOwned(item.Path)) return;
        try { File.Delete(item.Path); } catch { }
    }

    void LeaveDropZone()
    {
        if (_mode != Mode.Drop) return;
        _dropHot = false;
        _dropTool = false;
        DropFill.BeginAnimation(OpacityProperty, null);
        DropFill.Opacity = 0;
        _lean.Target = 0;
        SetMode(BaseMode);
    }

    // ───────────────────────────── the drop ─────────────────────────────

    async void OnShelfDrop(object sender, DragEventArgs e)
    {
        e.Handled = true;
        if (_dragOut) { e.Effects = DragDropEffects.None; return; } // our own drag let go over the notch: nothing to keep
        var added = new List<ShelfItem>();
        // files as they are; a picture or a file that only lives inside the app is saved as a real file first
        var (files, text) = ShelfTransfer.Capture(e.Data);
        added.AddRange(files.Select(f => new ShelfItem(f, null)));
        // from a web page: an image, a download link, an inline picture is fetched as the real file (read now,
        // while the drop lasts; fetched just after). A plain page link stays a link.
        var web = added.Count == 0 ? ShelfTransfer.WebSource(e.Data) : null;
        e.Effects = added.Count > 0 || web != null || text != null ? DragDropEffects.Copy : DragDropEffects.None;
        SetDropArmed(false);
        if (added.Count == 0 && web is { } w)
        {
            try
            {
                if (await ShelfTransfer.DownloadAsync(w.Url, w.Name) is { } got) added.Add(new ShelfItem(got, null));
            }
            catch (Exception ex) { AppLog.Write("shelf web drop: " + ex.Message); }
        }
        if (added.Count == 0 && text != null) added.Add(new ShelfItem(null, text));
        if (added.Count == 0) { LeaveDropZone(); return; }
        if (_dropTool) { DropToolTake(added.Where(a => a.Path != null).Select(a => a.Path!).ToList(), added.FirstOrDefault(a => a.Text != null)?.Text); return; }
        if (_dropAsk) { DropAskTake(added.Where(a => a.Path != null).Select(a => a.Path!).ToList(), added.FirstOrDefault(a => a.Text != null)?.Text); return; }

        foreach (var item in added)
        {
            _shelf.RemoveAll(s => s.Path != null && string.Equals(s.Path, item.Path, StringComparison.OrdinalIgnoreCase) || s.Text != null && s.Text == item.Text);
            _shelf.Insert(0, item);
            if (item.Path != null) { _shelfFacts.Remove(item.Path); _shelfIcons.Remove(item.Path); } // the same file dropped again: asked afresh
        }
        while (_shelf.Count > ShelfMax) { Forget(_shelf[^1]); _shelf.RemoveAt(_shelf.Count - 1); }
        SaveShelf();
        Gulp(added);
    }

    /// <summary>The notch swallows the drop: a quick squash, then it springs back into the "kept" pop-up with a shine.</summary>
    async void Gulp(List<ShelfItem> added)
    {
        _dropHot = false;
        _sw.Configure(SpringStyle.Press);
        _sh.Configure(SpringStyle.Press);
        _sw.Target = DropSize.Width - 40;
        _sh.Target = DropSize.Height - 26;
        StartAnimating();
        DropFill.BeginAnimation(OpacityProperty, new DoubleAnimation(0.3, 0, TimeSpan.FromMilliseconds(320)));
        await Task.Delay(150);

        var first = added[0];
        ImageSource? art = first.Path != null ? await Task.Run(() => IconHelper.ForFile(first.Path)) : null;
        string title = added.Count == 1 ? "Kept on the shelf" : $"Kept {added.Count} things on the shelf";
        string sub = (added.Count == 1 ? first.Name : $"{first.Name} + {added.Count - 1} more") + " · open the notch to drag out";
        _lean.Target = 0;
        ShowOsd("shelf", art == null ? (first.Path == null ? "" : "") : null, null, title, sub, $"{_shelf.Count}",
            art: art, glyphBrush: Blue, seconds: 3, force: true, motion: Motion.Pulse,
            onClick: () => { _shelfTab = true; ExpandTo(3); });
    }

    // ───────────────────────────── what's shown ─────────────────────────────

    /// <summary>The drop zone's text and the fanned-out cards of what's already kept.</summary>
    void RenderDropZone()
    {
        DropAskShow();
        DropToolShow();
        DropTitle.Text = "Drop to keep it here";
        bool narrow = DropTool.Visibility == Visibility.Visible && DropAsk.Visibility == Visibility.Visible; // (three places share the zone)
        DropSub.Text = _shelf.Count == 0 ? (narrow ? "Kept on the shelf" : "On the shelf until you drag it out") : $"Shelf · {_shelf.Count} kept";
        DropOutline.Stroke = new SolidColorBrush(Color.FromArgb(0x66, 0xFF, 0xFF, 0xFF));
        DropOutline.StrokeDashArray = new DoubleCollection { 3, 2.4 };
        DropStack.Children.Clear();
        var items = _shelf.Take(3).Reverse().ToList();
        double[] angles = { -10, 4, 14 }, xs = { 6, 16, 26 };
        for (int i = 0; i < items.Count; i++)
        {
            var it = items[i];
            var card = new Border
            {
                Width = 28, Height = 28, CornerRadius = new CornerRadius(7),
                Background = new SolidColorBrush(Color.FromRgb(0x2A, 0x2A, 0x2E)),
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x55, 0xFF, 0xFF, 0xFF)), BorderThickness = new Thickness(1),
                RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(angles[3 - items.Count + i]),
                Child = it.Path == null ? Glyph("", 12, DimBrush) : null,
            };
            Canvas.SetLeft(card, xs[3 - items.Count + i]);
            Canvas.SetTop(card, 6);
            DropStack.Children.Add(card);
            if (it.Path is { } path) ShelfIconInto(card, path);
        }
    }

    // what the disk last said about each kept file: gone or not, and its size (-1: a folder, or not asked).
    // Asked off the UI thread, since a sleeping USB stick or network drive can take seconds to answer; the
    // shelf draws from this at once and is drawn again when a new answer changes it.
    readonly Dictionary<string, (bool Gone, long Size)> _shelfFacts = new(StringComparer.OrdinalIgnoreCase);
    // the shelf's icons, read once per file (not again each time the page opens)
    readonly Dictionary<string, ImageSource?> _shelfIcons = new(StringComparer.OrdinalIgnoreCase);
    bool _shelfLooking, _shelfLookAgain;

    static (bool Gone, long Size) ShelfFactsOf(string path)
    {
        bool gone = new ShelfItem(path, null).Gone;
        long size = !gone && !ShelfItem.OnNetwork(path) && File.Exists(path) ? SafeLength(path) : -1;
        return (gone, size);
    }

    bool ShelfFactsKnown => _shelf.All(s => s.Path == null || _shelfFacts.ContainsKey(s.Path));

    /// <summary>Asks the disk about the kept files in the background; one look at a time, again if the shelf changed meanwhile.</summary>
    async void LookAtShelfFiles()
    {
        if (_shelfLooking) { _shelfLookAgain = true; return; }
        _shelfLooking = true;
        bool changed = false;
        try
        {
            do
            {
                _shelfLookAgain = false;
                var paths = _shelf.Where(s => s.Path != null).Select(s => s.Path!).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
                var answers = await Task.Run(() => paths.Select(p => (Where: p, Facts: ShelfFactsOf(p))).ToList());
                foreach (var (where, facts) in answers)
                    if (!_shelfFacts.TryGetValue(where, out var old) || old != facts) { _shelfFacts[where] = facts; changed = true; }
            } while (_shelfLookAgain);
        }
        catch (Exception ex) { AppLog.Write("shelf look: " + ex.Message); }
        finally { _shelfLooking = false; }
        if (!changed) return;
        if (_shelfTab) RenderShelfOrRecent(look: false);
        else { PruneGoneShelf(); ShelfTab.Content = ShelfTabText; } // on Recent: only the tab's count can change
    }

    /// <summary>Moved or deleted elsewhere since (one on an unplugged drive stays), as the last look at the disk said.</summary>
    void PruneGoneShelf()
    {
        _shelf.RemoveAll(s => s.Path != null && _shelfFacts.TryGetValue(s.Path, out var f) && f.Gone);
        // only the kept files' answers are worth keeping (a file dropped again later is asked afresh)
        var kept = new HashSet<string>(_shelf.Where(s => s.Path != null).Select(s => s.Path!), StringComparer.OrdinalIgnoreCase);
        foreach (var p in _shelfFacts.Keys.Where(k => !kept.Contains(k)).ToList()) _shelfFacts.Remove(p);
        foreach (var p in _shelfIcons.Keys.Where(k => !kept.Contains(k)).ToList()) _shelfIcons.Remove(p);
    }

    string ShelfTabText => _shelf.Count > 0 ? string.Format(Loc.T("Shelf · {0}"), _shelf.Count) : Loc.T("Shelf");

    /// <summary>A kept file's icon: at once if it was read before, else read in the background and put in when it's there.</summary>
    void ShelfIconInto(Border box, string path)
    {
        if (_shelfIcons.TryGetValue(path, out var known)) { if (known != null) box.Background = IconBrush(known); return; }
        _ = Task.Run(() => IconHelper.ForFile(path)).ContinueWith(t => Dispatcher.InvokeAsync(() =>
        {
            var img = t.IsCompletedSuccessfully ? t.Result : null;
            _shelfIcons[path] = img;
            if (img != null) box.Background = IconBrush(img);
        }));
    }

    /// <summary>The right column of the Clipboard &amp; Files page: the shelf, or the newest files.</summary>
    void RenderShelfOrRecent(bool look = true)
    {
        PruneGoneShelf(); // moved or deleted elsewhere since (one on an unplugged drive stays)
        ShelfTab.Content = ShelfTabText;
        StyleTab(ShelfTab, _shelfTab);
        StyleTab(RecentTab, !_shelfTab);
        ShelfScroll.Visibility = _shelfTab ? Visibility.Visible : Visibility.Collapsed;
        FilesScroll.Visibility = _shelfTab ? Visibility.Collapsed : Visibility.Visible;
        ShelfClear.Visibility = _shelfTab && _shelf.Count > 0 ? Visibility.Visible : Visibility.Collapsed; // Recent: shown once its list is in
        // on Recent the clear button sits just left of the Downloads folder
        ShelfClear.Margin = _shelfTab ? new Thickness(0) : new Thickness(0, 0, 28, 0);
        ShelfClear.ToolTip = _shelfTab ? Loc.T("Clear the shelf") : Loc.T("Clear the Recent list (the files stay)");
        OpenDownloads.Visibility = _shelfTab ? Visibility.Collapsed : Visibility.Visible;
        if (_shelfTab)
        {
            // a file the disk hasn't been asked about yet (just dropped, or the first open): the list is drawn
            // when the answer comes, so a size never shows as "Folder" for a moment
            ++_recentRender;
            if (ShelfFactsKnown) RenderShelf();
            else look = true;
        }
        else _ = RenderFilesAsync();
        if (look && _shelf.Count != 0) LookAtShelfFiles();
    }

    void RenderShelf()
    {
        ShelfList.Children.Clear();
        if (_shelf.Count == 0)
        {
            ShelfList.Children.Add(ClipEmptyState(Loc.T("Your shelf is empty"), Loc.T("Drop a file, a picture or text on the notch to keep it here.")));
            return;
        }
        foreach (var item in _shelf.ToList())
        {
            var icon = new Border { Width = 20, Height = 20, CornerRadius = new CornerRadius(4),
                Background = (Brush)FindResource("Tile"), Child = item.Path == null ? Glyph("\uE8C8", 9, DimBrush) : null };
            if (item.Path is { } p) ShelfIconInto(icon, p);
            // the size the last look at the disk found (never asked here: a sleeping drive would hold the page)
            long size = item.Path != null && _shelfFacts.TryGetValue(item.Path, out var facts) ? facts.Size : -1;
            var (nice, tag) = item.Path != null ? NiceFileName(item.Name, DateTime.Now) : (item.Name, (string?)null);
            Button btn = null!;
            // copy (for Ctrl+V into anything that pastes) and remove: under the pointer
            var copy = ClipAction("\uE8C8", Loc.T("Copy, then paste anywhere with Ctrl+V"), () => CopyShelfItem(item, btn));
            var remove = ClipAction("\uE711", Loc.T("Remove from the shelf"), () => { Forget(item); _shelf.Remove(item); SaveShelf(); RenderShelfOrRecent(); FeelIt(Feel.Eat); }, DimBrush);
            var row = ClipLine(icon, nice, item.Path == null ? "TEXT" : tag, item.Path == null ? "" : size >= 0 ? SystemMonitor.Bytes(size) : Loc.T("Folder"), copy, remove);

            btn = new Button { Style = (Style)FindResource("RowButton"), Content = row, Height = ClipRowHeight + 2,
                ToolTip = item.Name + "\n" + (item.Path != null ? Loc.T("Click to open, or drag it into any app") : Loc.T("Click to copy, or drag it into any app")) };
            btn.Click += (_, _) =>
            {
                if (_dragOut) return;
                if (item.Path != null) OpenPath(item.Path);
                else CopyShelfItem(item, btn);
            };
            btn.PreviewMouseLeftButtonDown += (_, e) => _fileDown = e.GetPosition(this);
            btn.PreviewMouseMove += (_, e) =>
            {
                if (e.LeftButton != MouseButtonState.Pressed || _swiping || _dragOut) return;
                var pos = e.GetPosition(this);
                double dx = pos.X - _fileDown.X, dy = pos.Y - _fileDown.Y;
                if (Math.Abs(dy) < 8 || Math.Abs(dy) < Math.Abs(dx)) return;
                _dragOut = true;
                _maybeSwipe = false;
                try
                {
                    // the data answers each app in the shape it takes: a picture for Excel / Word, the file for a folder
                    var data = new DataObject(new ShelfTransfer.AdaptiveData(item.Path, item.Text));
                    // pictures we saved ourselves are copied, never moved away from the shelf
                    var allowed = item.Path != null && ShelfTransfer.IsOwned(item.Path) ? DragDropEffects.Copy : DragDropEffects.Copy | DragDropEffects.Move;
                    DragDrop.DoDragDrop(btn, data, allowed);
                }
                catch { }
                finally { _dragOut = false; }
                // moved into a folder: it isn't here any more, so it leaves the shelf too
                if (!item.Exists) { _shelf.Remove(item); SaveShelf(); RenderShelfOrRecent(); }
                e.Handled = true;
            };
            ShelfList.Children.Add(btn);
        }
    }

    // ───────────────────────────── kept across restarts ─────────────────────────────

    bool _shelfUnreadable;

    void LoadShelf()
    {
        var items = SafeFile.Load(ShelfFile, t => JsonSerializer.Deserialize<List<ShelfItem>>(t), out _shelfUnreadable, "shelf");
        if (items != null) _shelf.AddRange(items.Where(i => (i.Path != null || i.Text != null) && !i.Gone).Take(ShelfMax));
    }

    void SaveShelf()
    {
        if (_shelfUnreadable) return; // the file couldn't be read: it's kept as it is, never saved over
        var snapshot = _shelf.ToList();
        long stamp = SafeFile.Stamp();
        _ = Task.Run(() =>
        {
            try { SafeFile.WriteText(ShelfFile, JsonSerializer.Serialize(snapshot), stamp); }
            catch (Exception ex) { AppLog.Write("shelf: " + ex.Message); }
        });
    }
}
