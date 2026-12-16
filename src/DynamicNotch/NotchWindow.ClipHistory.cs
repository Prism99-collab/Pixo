using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// Clipboard history (Tools page): the texts and pictures you copied, newest first.
///  • kept across restarts (clipboard.json, pictures as PNGs in the clips folder next to it);
///  • pin an item and it stays at the top, through Clear and through the limit;
///  • a click copies it again; a right-click removes it;
///  • what password managers mark as secret is never kept (checked where the clipboard is read).
/// </summary>
public partial class NotchWindow
{
    sealed class ClipEntry
    {
        public string? Text { get; set; }
        public string? Image { get; set; }   // file name in the clips folder
        public DateTime At { get; set; }
        public bool Pinned { get; set; }
        /// <summary>A picture's fingerprint (its pixels, without transparency): the same picture copied again is the same entry.</summary>
        public string? Hash { get; set; }
    }

    /// <summary>Two copies of the same text: the same entry, even if one app ended lines differently or left spaces at a line's end.</summary>
    static string ClipKey(string text) => string.Join("\n", text.Replace("\r\n", "\n").Replace('\r', '\n').Replace('\u00A0', ' ').Split('\n').Select(l => l.TrimEnd()));

    static string PixelHash(BitmapSource bgra)
    {
        int stride = bgra.PixelWidth * 4;
        var px = new byte[stride * bgra.PixelHeight];
        bgra.CopyPixels(px, stride, 0);
        for (int i = 3; i < px.Length; i += 4) px[i] = 0; // the clipboard often drops transparency: it doesn't count
        return $"{bgra.PixelWidth}x{bgra.PixelHeight}:" + Convert.ToHexString(System.Security.Cryptography.SHA1.HashData(px));
    }

    const int ClipImages = 12;
    int ClipTexts => Math.Clamp(_settings.ClipKeepTexts, 1, 1000); // (Settings → Pages: 40 unless changed)
    readonly List<ClipEntry> _clips = new();
    static string ClipFile => Path.Combine(Settings.Folder, "clipboard.json");
    static string ClipFolder => Path.Combine(Settings.Folder, "clips");
    int _clipSaveVersion;
    bool _clipsUnreadable, _clipsForgetting;

    void LoadClips()
    {
        // a file that's there but can't be read: kept as it is, and nothing (no picture) is cleaned up after it
        var items = SafeFile.Load(ClipFile, t => JsonSerializer.Deserialize<List<ClipEntry>>(t), out _clipsUnreadable, "clipboard");
        if (items != null)
            foreach (var c in items)
                if (c.Text is { Length: > 0 } || c.Image != null && File.Exists(Path.Combine(ClipFolder, c.Image)))
                    _clips.Add(c);
        // texts saved twice before: kept once (the newest place)
        var seen = new HashSet<string>();
        _clips.RemoveAll(c => c.Text != null && !seen.Add(ClipKey(c.Text)));
        FingerprintOldClips();
    }

    async void FingerprintOldClips()
    {
        var old = _clips.Where(c => c.Image != null && c.Hash == null).ToList();
        if (old.Count == 0) return;
        var hashes = await Task.Run(() => old.Select(c =>
        {
            try
            {
                var img = new BitmapImage();
                img.BeginInit();
                img.UriSource = new Uri(Path.Combine(ClipFolder, c.Image!));
                img.CacheOption = BitmapCacheOption.OnLoad;
                img.EndInit();
                var bgra = new FormatConvertedBitmap(img, PixelFormats.Bgra32, null, 0);
                bgra.Freeze();
                return PixelHash(bgra);
            }
            catch { return null; }
        }).ToList());
        for (int i = 0; i < old.Count; i++) old[i].Hash = hashes[i];
        var seen = new HashSet<string>();
        int before = _clips.Count;
        _clips.RemoveAll(c => c.Hash != null && !seen.Add(c.Hash) && !c.Pinned);
        if (_clips.Count != before || hashes.Count > 0) ClipsChanged();
    }

    /// <summary>Saved shortly after the last change, off the UI thread, swapped in whole.</summary>
    async void SaveClips()
    {
        int v = ++_clipSaveVersion;
        await Task.Delay(800);
        if (v != _clipSaveVersion || _clipsUnreadable) return; // (a file that couldn't be read is kept as it is)
        var snapshot = _clips.Select(c => new ClipEntry { Text = c.Text, Image = c.Image, At = c.At, Pinned = c.Pinned, Hash = c.Hash }).ToList();
        long stamp = SafeFile.Stamp();
        bool forgetting = _clipsForgetting;
        _clipsForgetting = false;
        await Task.Run(() =>
        {
            try
            {
                SafeFile.WriteText(ClipFile, JsonSerializer.Serialize(snapshot), stamp, backup: !forgetting);
                // pictures nobody points at any more: only ones older than a few minutes (a picture being added right
                // now is written before it joins the list, and must not be taken for a leftover)
                if (Directory.Exists(ClipFolder))
                {
                    var keep = snapshot.Where(c => c.Image != null).Select(c => c.Image!).ToHashSet(StringComparer.OrdinalIgnoreCase);
                    var settled = DateTime.UtcNow.AddMinutes(-5);
                    foreach (var f in Directory.EnumerateFiles(ClipFolder, "*.png"))
                        if (!keep.Contains(Path.GetFileName(f)) && File.GetLastWriteTimeUtc(f) < settled) { try { File.Delete(f); } catch { } }
                }
            }
            catch (Exception ex) { AppLog.Write("clipboard: " + ex.Message); }
        });
    }

    void AddClipboardText(string text)
    {
        text = text.Trim();
        if (text.Length == 0) return;
        if (text.Length > 4000) text = text[..4000];
        string key = ClipKey(text);
        var same = _clips.FirstOrDefault(c => c.Text != null && (c.Text == text || ClipKey(c.Text) == key));
        bool pinned = same?.Pinned ?? false;
        if (same != null) _clips.Remove(same);
        _clips.Insert(0, new ClipEntry { Text = text, At = DateTime.Now, Pinned = pinned });
        _clipFresh = _clips[0]; _clipFreshAt = DateTime.UtcNow;
        TrimClips();
        ClipsChanged();
    }

    /// <summary>A copied picture: kept as a PNG (at most 2560 px wide), off the UI thread.</summary>
    async void AddClipboardImage(BitmapSource image)
    {
        try
        {
            if (image.PixelWidth < 8 || image.PixelHeight < 8) return;
            BitmapSource src = image;
            if (src.PixelWidth > 2560)
            {
                double k = 2560.0 / src.PixelWidth;
                src = new TransformedBitmap(src, new ScaleTransform(k, k));
            }
            var frozen = new FormatConvertedBitmap(src, PixelFormats.Bgra32, null, 0);
            frozen.Freeze();
            string name = $"{DateTime.Now:yyyyMMdd-HHmmss-fff}.png";
            string hash = await Task.Run(() => PixelHash(frozen));
            // the same picture again (an app announcing it twice, or one of these copied back): it just moves to the top
            if (_clips.FirstOrDefault(c => c.Hash == hash) is { } known) { BumpClip(known); return; }
            if (_pendingClipHashes.Contains(hash)) return;
            _pendingClipHashes.Add(hash);
            bool ok;
            try
            {
                ok = await Task.Run(() =>
                {
                try
                {
                    Directory.CreateDirectory(ClipFolder);
                    var enc = new PngBitmapEncoder();
                    enc.Frames.Add(BitmapFrame.Create(frozen));
                    using var fs = File.Create(Path.Combine(ClipFolder, name));
                    enc.Save(fs);
                    return true;
                }
                catch { return false; }
                });
            }
            finally { _pendingClipHashes.Remove(hash); }
            if (!ok) return;
            if (_clips.FirstOrDefault(c => c.Hash == hash) is { } meanwhile) { BumpClip(meanwhile); return; } // saved twice at once
            _clips.Insert(0, new ClipEntry { Image = name, At = DateTime.Now, Hash = hash });
            TrimClips();
            ClipsChanged();
        }
        catch { }
    }

    readonly HashSet<string> _pendingClipHashes = new();

    /// <summary>Copied again: to the top with the new time (a pinned one keeps its place).</summary>
    void BumpClip(ClipEntry c)
    {
        c.At = DateTime.Now;
        if (!c.Pinned) { _clips.Remove(c); _clips.Insert(0, c); }
        ClipsChanged();
    }

    /// <summary>The newest texts and pictures stay, pinned ones always.</summary>
    void TrimClips()
    {
        int texts = 0, images = 0;
        for (int i = 0; i < _clips.Count; i++)
        {
            var c = _clips[i];
            if (c.Pinned) continue;
            bool drop = c.Image != null ? ++images > ClipImages : ++texts > ClipTexts;
            if (drop) { _clips.RemoveAt(i); i--; }
        }
    }

    void ClipsChanged()
    {
        _clipPainted = null;
        ++_clipRender;
        SaveClips();
        if (_mode == Mode.Expanded && _page == 3) RenderClipboard();
    }

    void ClearClips()
    {
        int gone = _clips.RemoveAll(c => !c.Pinned);
        _clipsForgetting = true; // (the next save keeps no old copy, and the one there goes)
        SafeFile.DeleteBackup(ClipFile);
        ClipsChanged();
        if (gone > 0) FeelIt(Feel.EatAll); // it gulps the lot
    }

    ClipEntry? _clipFresh;
    DateTime _clipFreshAt, _clipCascadeAt, _clipMovedAt; // _clipMovedAt: a click just reordered the list

    string? _clipPainted;
    int _clipRender;

    void RenderClipboard()
    {
        var style = $"{Skin.Key}|{_accent}|{Loc.Lang}|{DateTime.UtcNow.Ticks / TimeSpan.TicksPerMinute}";
        if (_clipPainted == style) return;
        int generation = ++_clipRender;
        ClipList.Children.Clear();
        ClipEmpty.Visibility = Visibility.Collapsed;
        ClipClear.IsEnabled = _clips.Any(c => !c.Pinned);
        if (_clips.Count == 0)
        {
            _clipPainted = style;
            ClipList.Children.Add(ClipEmptyState(Loc.T("Nothing copied yet"), Loc.T("Copy text or a picture and it appears here.")));
            return;
        }
        // pinned first (in the order they were pinned), then the rest, newest first; pictures as a grid of thumbnails
        // on top, the texts as a list under them
        var ordered = _clips.Where(c => c.Pinned).Concat(_clips.Where(c => !c.Pinned)).ToList();
        var pics = ordered.Where(c => c.Image != null).Take(9).ToList();
        if (pics.Count > 0)
        {
            var grid = new System.Windows.Controls.Primitives.UniformGrid { Columns = 3, Margin = new Thickness(0, 0, 0, 4) };
            foreach (var c in pics)
            {
                var tile = ClipTile(c);
                grid.Children.Add(tile);
                if (ReferenceEquals(c, _clipFresh) && (DateTime.UtcNow - _clipFreshAt).TotalSeconds < 3) { _clipFresh = null; ClipGlow(tile); }
            }
            ClipList.Children.Add(grid);
        }
        // Keep only a few rows of work in one dispatcher turn even when
        // history has hundreds of entries. A new list cancels older batches.
        // The grid previews nine pictures. Keep older or pinned ones accessible
        // as compact rows, alongside text, even with a large saved history.
        var texts = ordered.Except(pics).ToArray();
        int index = 0;
        void Append()
        {
            if (generation != _clipRender) return;
            if (index > 0 && (_mode != Mode.Expanded || _page != 3)) return;
            int end = Math.Min(index + 6, texts.Length);
            for (; index < end; index++)
            {
                var c = texts[index];
                var row = ClipRow(c);
                ClipList.Children.Add(row);
                if (ReferenceEquals(c, _clipFresh) && (DateTime.UtcNow - _clipFreshAt).TotalSeconds < 3) { _clipFresh = null; ClipGlow(row); }
            }
            if (index < texts.Length) Dispatcher.InvokeAsync(Append, System.Windows.Threading.DispatcherPriority.Background);
            else _clipPainted = style;
        }
        Append();
        // opening the page: the rows arrive in a quick cascade (not on every small change after)
        if ((DateTime.UtcNow - _clipCascadeAt).TotalSeconds > 4 && !_lateShow) ClipCascade(ClipList); // (after landing: in place)
        _clipCascadeAt = DateTime.UtcNow;
    }

    Button ClipRow(ClipEntry c)
    {
        FrameworkElement lead;
        if (c.Image != null)
        {
            // the thumbnail: from memory when it's been seen, else read off the UI thread (a big PNG takes a while) and
            // shown when ready; a plain tile holds its place meanwhile
            var pic = new Border { Width = 30, Height = 22, CornerRadius = new CornerRadius(_cyber ? 0 : 5), Background = (Brush)FindResource("Tile") };
            string name = c.Image;
            if (_clipThumbs.TryGetValue(name, out var known)) { if (known != null) pic.Background = new ImageBrush(known) { Stretch = Stretch.UniformToFill }; }
            else
                _ = Task.Run(() => LoadThumb(name)).ContinueWith(t =>
                {
                    if (_clipThumbs.Count > 64) _clipThumbs.Clear();
                    _clipThumbs[name] = t.Result;
                    if (t.Result != null) pic.Background = new ImageBrush(t.Result) { Stretch = Stretch.UniformToFill };
                }, TaskScheduler.FromCurrentSynchronizationContext());
            lead = pic;
        }
        else
            lead = new Border
            {
                Width = 22, Height = 22, CornerRadius = new CornerRadius(_cyber ? 0 : 6), Background = (Brush)FindResource("Tile"),
                Child = Glyph(c.Text != null && LooksLikeLink(c.Text.Trim()) ? "\uE71B" : "\uE8C8", 10, DimBrush),
            };
        bool link = c.Text != null && LooksLikeLink(c.Text.Trim());
        if (c.Pinned && lead is Border tile)
        {
            tile.BorderBrush = Frozen(A(PalAccent(), 0x99));
            tile.BorderThickness = new Thickness(1);
        }
        string title = c.Text != null ? NiceClipText(c.Text) : Loc.T("Picture");

        var pin = ClipAction(c.Pinned ? "\uE77A" : "\uE718", c.Pinned ? Loc.T("Unpin") : Loc.T("Pin to keep it at the top"), () =>
        {
            c.Pinned = !c.Pinned;
            ClipsChanged(); // (it draws the list again: once is enough)
            FeelIt(c.Pinned ? Feel.Pin : Feel.Unpin);
        });
        var remove = ClipAction("\uE711", Loc.T("Remove"), () =>
        {
            _clips.Remove(c);
            ClipsChanged(); // (it draws the list again: once is enough)
            FeelIt(Feel.Eat); // nom
        }, DimBrush);
        var row = ClipLine(lead, title, link ? "LINK" : null, c.Pinned ? Loc.T("Pinned") : ShortAgo(c.At), pin, remove);

        var btn = new Button
        {
            Style = (Style)FindResource("RowButton"), Content = row, Height = ClipRowHeight + 2,
            ToolTip = (c.Text != null ? (c.Text.Length > 300 ? c.Text[..300] + "…" : c.Text) + "\n\n" : "") + Loc.T("Click to copy it again"),
        };
        ClipDraggable(btn, c);
        btn.Click += (_, _) => { if (!ClipDragged(btn)) ClipCopyAgain(c, btn); };
        btn.MouseRightButtonUp += (_, e) => { e.Handled = true; ClipRemoveQuick(c); };
        return btn;
    }

    /// <summary>A click on an item: on the clipboard again, and it moves to the top (pinned ones keep their place).</summary>
    void ClipCopyAgain(ClipEntry c, FrameworkElement el)
    {
        // the list just moved under the pointer: the second click of a double-click would land on another item
        if ((DateTime.UtcNow - _clipMovedAt).TotalMilliseconds < 450) return;
        _ignoreClipboardUntil = DateTime.UtcNow.AddMilliseconds(600);
        try
        {
            if (c.Text != null) Clipboard.SetText(c.Text);
            else if (c.Image != null) Clipboard.SetImage(new BitmapImage(new Uri(Path.Combine(ClipFolder, c.Image))));
        }
        catch { }
        FeelIt(Feel.Copy);
        // ClipsChanged draws the list once, with the glow on it: drawing it a second time would throw that row away
        if (!c.Pinned) { c.At = DateTime.Now; _clips.Remove(c); _clips.Insert(0, c); _clipFresh = c; _clipFreshAt = DateTime.UtcNow; _clipMovedAt = DateTime.UtcNow; ClipsChanged(); }
        else ClipGlow(el);
    }

    void ClipRemoveQuick(ClipEntry c)
    {
        if ((DateTime.UtcNow - _clipMovedAt).TotalMilliseconds < 450) return; // a quick second right-click: not the next item too
        _clips.Remove(c);
        _clipMovedAt = DateTime.UtcNow;
        ClipsChanged();
        FeelIt(Feel.Eat);
    }

    /// <summary>
    /// Dragged up or down (sideways turns the page), an item goes into any app: a picture as its file, a text as text.
    /// True once set up; <see cref="ClipDragged"/> says whether the last press became a drag (then it isn't a click).
    /// </summary>
    bool ClipDraggable(FrameworkElement el, ClipEntry c)
    {
        Point down = default;
        el.PreviewMouseLeftButtonDown += (_, e) => { down = e.GetPosition(this); el.Tag = null; };
        el.PreviewMouseMove += (_, e) =>
        {
            if (e.LeftButton != MouseButtonState.Pressed || _swiping || _dragOut) return;
            var at = e.GetPosition(this);
            double dx = at.X - down.X, dy = at.Y - down.Y;
            if (Math.Abs(dy) < 8 || Math.Abs(dy) < Math.Abs(dx)) return;
            DataObject data;
            if (c.Image != null)
            {
                string file = Path.Combine(ClipFolder, c.Image);
                if (!File.Exists(file)) return;
                data = new DataObject(DataFormats.FileDrop, new[] { file });
            }
            else if (c.Text != null) data = new DataObject(DataFormats.UnicodeText, c.Text);
            else return;
            _dragOut = true; _maybeSwipe = false; el.Tag = "dragged";
            try { DragDrop.DoDragDrop(el, data, DragDropEffects.Copy); } catch { }
            finally { _dragOut = false; }
            e.Handled = true;
        };
        return true;
    }

    static bool ClipDragged(FrameworkElement el) => el.Tag is "dragged";

    /// <summary>
    /// A copied picture in the grid: the picture itself, filling its tile. Under the pointer, pin and remove come up in
    /// its corners; a pinned one keeps a small pin. A click copies it again, a drag takes it into any app.
    /// </summary>
    FrameworkElement ClipTile(ClipEntry c)
    {
        double r = _cyber ? 0 : 8;
        var pic = new Border { CornerRadius = new CornerRadius(r), Background = (Brush)FindResource("Tile") };
        string name = c.Image!;
        if (_clipThumbs.TryGetValue(name, out var known)) { if (known != null) pic.Background = new ImageBrush(known) { Stretch = Stretch.UniformToFill }; }
        else
            _ = Task.Run(() => LoadThumb(name)).ContinueWith(t =>
            {
                if (_clipThumbs.Count > 64) _clipThumbs.Clear();
                _clipThumbs[name] = t.Result;
                if (t.Result != null) pic.Background = new ImageBrush(t.Result) { Stretch = Stretch.UniformToFill };
            }, TaskScheduler.FromCurrentSynchronizationContext());
        var shade = new Border { CornerRadius = new CornerRadius(r), Opacity = 0, IsHitTestVisible = false, Background = Frozen(new LinearGradientBrush(Color.FromArgb(0x99, 0, 0, 0), Color.FromArgb(0, 0, 0, 0), 90)) };
        var pin = ClipAction(c.Pinned ? "" : "", c.Pinned ? Loc.T("Unpin") : Loc.T("Pin to keep it at the top"), () =>
        {
            c.Pinned = !c.Pinned;
            ClipsChanged();
            FeelIt(c.Pinned ? Feel.Pin : Feel.Unpin);
        });
        var remove = ClipAction("", Loc.T("Remove"), () => { _clips.Remove(c); ClipsChanged(); FeelIt(Feel.Eat); }, DimBrush);
        foreach (var b in new[] { pin, remove }) { b.Width = b.Height = 18; b.VerticalAlignment = VerticalAlignment.Top; b.Margin = new Thickness(3); }
        pin.HorizontalAlignment = HorizontalAlignment.Left;
        remove.HorizontalAlignment = HorizontalAlignment.Right;
        var acts = new Grid { Opacity = 0, IsHitTestVisible = false, Children = { pin, remove } };
        var badge = new Border
        {
            Width = 14, Height = 14, CornerRadius = new CornerRadius(7), Margin = new Thickness(3), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Bottom,
            Background = Frozen(Color.FromArgb(0xB0, 0, 0, 0)), Child = Glyph("", 7, Brushes.White), Visibility = c.Pinned ? Visibility.Visible : Visibility.Collapsed, IsHitTestVisible = false,
        };
        var tile = new Grid
        {
            Height = 44, Margin = new Thickness(2), Background = Brushes.Transparent, Cursor = Cursors.Hand,
            ToolTip = (c.Pinned ? Loc.T("Pinned") : ShortAgo(c.At)) + " · " + Loc.T("Click to copy it again"),
            Children = { pic, shade, acts, badge },
        };
        tile.MouseEnter += (_, _) => { shade.Opacity = 1; acts.Opacity = 1; acts.IsHitTestVisible = true; };
        tile.MouseLeave += (_, _) => { shade.Opacity = 0; acts.Opacity = 0; acts.IsHitTestVisible = false; };
        ClipDraggable(tile, c);
        tile.MouseLeftButtonUp += (_, e) => { if (ClipDragged(tile) || e.OriginalSource is DependencyObject d && FindParent<Button>(d) != null) return; ClipCopyAgain(c, tile); };
        tile.MouseRightButtonUp += (_, e) => { e.Handled = true; ClipRemoveQuick(c); };
        return tile;
    }

    readonly Dictionary<string, BitmapImage?> _clipThumbs = new(); // (UI thread only)

    static BitmapImage? LoadThumb(string name)
    {
        try
        {
            var img = new BitmapImage();
            img.BeginInit();
            img.UriSource = new Uri(Path.Combine(ClipFolder, name));
            img.DecodePixelWidth = 96; // a thumbnail, not the whole picture in memory
            img.CacheOption = BitmapCacheOption.OnLoad;
            img.EndInit();
            img.Freeze();
            return img;
        }
        catch { return null; }
    }
}
