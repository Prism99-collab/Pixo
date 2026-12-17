using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Windows.Graphics.Imaging;

namespace DynamicNotch.Services;

/// <summary>
/// The Toolbox page's work: what a file (or some copied text) can become, and making it. Everything happens on this
/// PC: pictures through Windows' own image engine (the photo's turn respected, smooth scaling), sound and video
/// through the bundled ffmpeg, PDFs through PdfPig and Windows' PDF reader, QR codes through QRCoder. The original is
/// never changed: each result is a new file beside it (or in Downloads when that folder can't be written), under a
/// name that's free.
/// </summary>
public static class Toolbox
{
    public enum Kind { Image, Video, Audio, Pdf, Text, Zip, Other }

    /// <summary>One thing the page offers: its key, its words, its icon, and (some) a choice to make first.</summary>
    public sealed record Act(string Key, string Label, string Glyph, string[]? Options = null);

    /// <summary>What came out: the new files (or folder), one line about it, and text for the clipboard.</summary>
    public sealed record Done(string[] Files, string Note, string? Copy = null);

    /// <summary>A job that can't be done, said plainly (shown as is).</summary>
    public sealed class Refused(string why) : Exception(why);

    static readonly string[] ImageExt = { ".png", ".jpg", ".jpeg", ".jfif", ".bmp", ".gif", ".tif", ".tiff", ".webp", ".heic", ".heif", ".avif", ".ico" };
    static readonly string[] VideoExt = { ".mp4", ".mkv", ".mov", ".avi", ".webm", ".wmv", ".m4v", ".flv", ".3gp", ".ts", ".mts" };
    static readonly string[] AudioExt = { ".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg", ".opus", ".wma", ".aiff", ".aif" };
    static readonly string[] TextExt = { ".txt", ".json", ".md", ".csv", ".xml", ".log", ".yml", ".yaml", ".ini", ".html", ".htm", ".css", ".js", ".ts", ".cs", ".py" };
    const long TextMax = 4 * 1024 * 1024;

    public static Kind KindOf(string path)
    {
        if (Directory.Exists(path)) return Kind.Other;
        string e = Path.GetExtension(path).ToLowerInvariant();
        return ImageExt.Contains(e) ? Kind.Image : VideoExt.Contains(e) ? Kind.Video : AudioExt.Contains(e) ? Kind.Audio
            : e == ".pdf" ? Kind.Pdf : e == ".zip" ? Kind.Zip : TextExt.Contains(e) ? Kind.Text : Kind.Other;
    }

    /// <summary>What these files have in common (Other when they differ).</summary>
    public static Kind KindOf(IReadOnlyList<string> files) =>
        files.Count == 0 ? Kind.Other : files.Select(KindOf).Distinct().Count() == 1 ? KindOf(files[0]) : Kind.Other;

    static readonly string[] Turns = { "Right", "Left", "Upside down" };

    /// <summary>The actions that fit: for these files, or (no files) for this text.</summary>
    public static List<Act> ActsFor(IReadOnlyList<string> files, string? text)
    {
        var acts = new List<Act>();
        if (files.Count == 0)
        {
            if (string.IsNullOrEmpty(text)) return acts;
            AddTextActs(acts, text);
            return acts;
        }
        var kind = KindOf(files);
        bool one = files.Count == 1;
        string ext = Path.GetExtension(files[0]).ToLowerInvariant();
        switch (kind)
        {
            case Kind.Image:
                acts.Add(new("small", "Make smaller", "\uE740"));
                acts.Add(new("resize", "Resize", "\uE799", new[] { "75%", "50%", "25%", "1920 px", "1280 px", "512 px" }));
                if (ext != ".png") acts.Add(new("png", "To PNG", "\uE8AB"));
                if (ext is not (".jpg" or ".jpeg" or ".jfif")) acts.Add(new("jpg", "To JPG", "\uE8AB"));
                if (ext != ".webp") acts.Add(new("webp", "To WebP", "\uE8AB"));
                if (ext != ".ico") acts.Add(new("ico", "To icon", "\uE8B9"));
                acts.Add(new("rotate", "Rotate", "\uE7AD", Turns));
                if (ext is ".jpg" or ".jpeg" or ".jfif" or ".png" or ".tif" or ".tiff") acts.Add(new("clean", "Remove photo info", "\uE75C"));
                acts.Add(new("pdf", one ? "To PDF" : "Into one PDF", "\uEA90"));
                break;
            case Kind.Video:
                if (ext != ".mp4") acts.Add(new("mp4", "To MP4", "\uE8AB"));
                acts.Add(new("vsmall", "Make smaller", "\uE740"));
                acts.Add(new("mp3", "Sound as MP3", "\uE8D6"));
                acts.Add(new("gif", "To GIF", "\uE786"));
                break;
            case Kind.Audio:
                if (ext != ".mp3") acts.Add(new("mp3", "To MP3", "\uE8D6"));
                if (ext != ".wav") acts.Add(new("wav", "To WAV", "\uE8D6"));
                acts.Add(new("even", "Even volume", "\uE767"));
                break;
            case Kind.Pdf:
                if (!one) acts.Add(new("merge", "Join into one", "\uEA90"));
                acts.Add(new("split", "Page by page", "\uE8A9"));
                acts.Add(new("pages", "Pages as pictures", "\uEB9F"));
                acts.Add(new("protate", "Rotate", "\uE7AD", Turns));
                if (one) acts.Add(new("ptext", "Copy its text", "\uE8C8"));
                break;
            case Kind.Text when one:
                if (new FileInfo(files[0]).Length <= TextMax) AddTextActs(acts, null, json: ext == ".json" || LooksJson(SafeRead(files[0])));
                break;
            case Kind.Zip when one:
                acts.Add(new("unzip", "Unzip", "\uE8B7"));
                break;
        }
        if (!(one && kind == Kind.Zip)) acts.Add(new("zip", "Zip", "\uE7B8"));
        if (one && File.Exists(files[0])) acts.Add(new("hash", "SHA-256", "\uE928"));
        return acts;
    }

    static void AddTextActs(List<Act> acts, string? text, bool? json = null)
    {
        if (json ?? LooksJson(text)) acts.Add(new("json", "Tidy JSON", "\uE943"));
        acts.Add(new("case", "Change case", "\uE8D2", new[] { "UPPER", "lower", "Title Case", "Sentence case" }));
        acts.Add(new("count", "Count", "\uE8EF"));
        acts.Add(new("b64", "Base64", "\uE943", new[] { "Encode", "Decode" }));
        acts.Add(new("qr", "QR code", "\uED14"));
    }

    static bool LooksJson(string? t)
    {
        t = t?.Trim();
        if (string.IsNullOrEmpty(t) || !(t.StartsWith('{') || t.StartsWith('['))) return false;
        try { using var _ = JsonDocument.Parse(t); return true; } catch { return false; }
    }

    static string SafeRead(string path) { try { return File.ReadAllText(path); } catch { return ""; } }

    // ───────────────────────────── running ─────────────────────────────

    /// <summary>Makes it: on a worker thread, with progress (0–1) when it's long, stopped by <paramref name="ct"/>.</summary>
    public static Task<Done> RunAsync(string key, string? option, IReadOnlyList<string> files, string? text, IProgress<double>? progress, CancellationToken ct) =>
        Task.Run(async () =>
        {
            if (files.Count == 0 && (text == null || key is not ("json" or "case" or "count" or "b64" or "qr")))
                throw new Refused("Pick a file first");
            string? body = files.Count == 0 ? text : null;
            if (body == null && key is "json" or "case" or "count" or "b64" or "qr")
            {
                if (new FileInfo(files[0]).Length > TextMax) throw new Refused("This file is too big to read as text");
                body = File.ReadAllText(files[0]);
            }
            return key switch
            {
                "small" or "resize" or "png" or "jpg" or "webp" or "ico" or "rotate" or "clean" => await Each(files, f => Picture(key, option, f, ct), progress, ct),
                "pdf" => await ImagesToPdf(files, ct),
                "mp4" or "vsmall" or "mp3" or "gif" or "wav" or "even" => await Each(files, f => Media(key, f, progress, files.Count, ct), files.Count > 1 ? progress : null, ct),
                "merge" => MergePdfs(files),
                "split" => await Each(files, f => Task.FromResult(SplitPdf(f, ct)), progress, ct),
                "pages" => await Each(files, f => PdfPictures(f, ct), progress, ct),
                "protate" => await Each(files, f => Task.FromResult(RotatePdf(f, option)), progress, ct),
                "ptext" => PdfText(files[0]),
                "json" => Tidy(body!),
                "case" => Case(body!, option),
                "count" => Count(body!),
                "b64" => Base64(body!, option),
                "qr" => Qr(body!, files.Count > 0 ? files[0] : null),
                "zip" => await Zip(files, ct),
                "unzip" => await Unzip(files[0], ct),
                "hash" => await Hash(files[0], ct),
                _ => throw new Refused("Unknown action"),
            };
        }, ct);

    /// <summary>One job per file, one after the other; the notes become one ("4 files made").</summary>
    static async Task<Done> Each(IReadOnlyList<string> files, Func<string, Task<Done>> one, IProgress<double>? progress, CancellationToken ct)
    {
        if (files.Count == 1) return await one(files[0]);
        var made = new List<string>();
        for (int i = 0; i < files.Count; i++)
        {
            ct.ThrowIfCancellationRequested();
            made.AddRange((await one(files[i])).Files);
            progress?.Report((i + 1.0) / files.Count);
        }
        return new Done(made.ToArray(), $"{made.Count} files made");
    }

    // ───────────────────────────── where results go ─────────────────────────────

    /// <summary>The choices from Settings → Toolbox, set by the page before each job (one job at a time).</summary>
    public static string SaveTo = "beside", Folder = "";
    public static int PictureLevel = 1, VideoLevel = 1, GifSeconds = 10, GifFps = 15, GifWidth = 480;

    /// <summary>One of three by the chosen quality: lighter files, balanced, closest to the original.</summary>
    static T Q<T>(int level, T small, T balanced, T best) => level <= 0 ? small : level >= 2 ? best : balanced;

    public static string Downloads => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");

    /// <summary>The source's folder when it can be written in, else Downloads.</summary>
    public static string OutFolder(string? source)
    {
        if (SaveTo == "downloads") { Directory.CreateDirectory(Downloads); return Downloads; }
        if (SaveTo == "folder" && Folder.Length > 0)
        {
            try { Directory.CreateDirectory(Folder); if (Writable(Folder)) return Folder; }
            catch { } // (a folder on a drive that's gone: beside the original instead)
        }
        string? dir = source == null ? null : Path.GetDirectoryName(Path.GetFullPath(source));
        // (a pasted picture, or a file opened from inside a zip, lives in a temporary folder nobody looks in)
        bool temp = dir != null && Path.GetFullPath(dir).StartsWith(Path.GetFullPath(Path.GetTempPath()), StringComparison.OrdinalIgnoreCase);
        if (dir != null && !temp && Writable(dir)) return dir;
        Directory.CreateDirectory(Downloads);
        return Downloads;
    }

    static bool Writable(string dir)
    {
        try
        {
            string probe = Path.Combine(dir, $".pixo-{Guid.NewGuid():N}.tmp");
            using (File.Create(probe, 1, FileOptions.DeleteOnClose)) { }
            return true;
        }
        catch { return false; }
    }

    /// <summary>"photo-small.jpg", or "photo-small (2).jpg" when that's taken: never over a file that's there.</summary>
    public static string FreeName(string folder, string stem, string ext)
    {
        stem = string.Concat(stem.Split(Path.GetInvalidFileNameChars())).Trim();
        if (stem.Length == 0) stem = "Result";
        string path = Path.Combine(folder, stem + ext);
        for (int n = 2; File.Exists(path) || Directory.Exists(path); n++) path = Path.Combine(folder, $"{stem} ({n}){ext}");
        return path;
    }

    static string Out(string source, string suffix, string ext) =>
        FreeName(OutFolder(source), Path.GetFileNameWithoutExtension(source) + suffix, ext);

    public static string Size(long bytes) => bytes switch
    {
        < 1024 => $"{bytes} B",
        < 1024 * 1024 => $"{bytes / 1024.0:0.#} KB",
        < 1024L * 1024 * 1024 => $"{bytes / 1048576.0:0.#} MB",
        _ => $"{bytes / 1073741824.0:0.##} GB",
    };

    /// <summary>"photo-small.jpg · 240 KB · 68% smaller" (the change only when it means something).</summary>
    static string Note(string made, long? before = null)
    {
        long after = new FileInfo(made).Length;
        string note = $"{Path.GetFileName(made)} · {Size(after)}";
        if (before is long b && b > 0)
        {
            double change = 1 - (double)after / b;
            if (change >= 0.01) note += $" · {change:0%} smaller";
            else if (change <= -0.01) note += $" · {-change:0%} bigger";
        }
        return note;
    }

    // ───────────────────────────── pictures ─────────────────────────────

    /// <summary>A picture's pixels, upright (the camera's turn applied), as straight BGRA.</summary>
    sealed record Pixels(byte[] Bgra, int W, int H, double Dpi, bool Scaled = false);

    static async Task<Pixels> Load(string path, CancellationToken ct, uint? fitLongest = null, double scale = 1, BitmapRotation turn = BitmapRotation.None)
    {
        byte[] bytes = await File.ReadAllBytesAsync(path, ct);
        try { return await Decode(bytes, fitLongest, scale, turn); }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            // a format Windows has no reader for here (WebP, HEIC or AVIF without their extension): ffmpeg reads it
            string png = Path.Combine(Path.GetTempPath(), $"pixo-{Guid.NewGuid():N}.png");
            try
            {
                await Ffmpeg(new[] { "-i", path, "-frames:v", "1", png }, null, 0, ct);
                return await Decode(await File.ReadAllBytesAsync(png, ct), fitLongest, scale, turn);
            }
            catch (Exception) when (!ct.IsCancellationRequested) { throw new Refused("This picture can't be read"); }
            finally { try { File.Delete(png); } catch { } }
        }
    }

    static async Task<Pixels> Decode(byte[] bytes, uint? fitLongest, double scale, BitmapRotation turn)
    {
        using var stream = new MemoryStream(bytes).AsRandomAccessStream();
        var dec = await BitmapDecoder.CreateAsync(stream);
        // the upright size (a phone photo is often stored on its side with a note to turn it)
        uint w = dec.OrientedPixelWidth, h = dec.OrientedPixelHeight;
        double k = scale;
        if (fitLongest is uint fit && Math.Max(w, h) > fit) k = (double)fit / Math.Max(w, h);
        k = Math.Min(k, 1); // never bigger than it is
        var t = new BitmapTransform { InterpolationMode = BitmapInterpolationMode.Fant, Rotation = turn };
        uint ow = Math.Max(1, (uint)Math.Round(w * k)), oh = Math.Max(1, (uint)Math.Round(h * k));
        // the transform's size is before its own turn: the stored picture's sides, swapped when the camera turned it
        bool sideways = dec.OrientedPixelWidth != dec.PixelWidth;
        if (k < 1) { t.ScaledWidth = sideways ? oh : ow; t.ScaledHeight = sideways ? ow : oh; }
        var data = await dec.GetPixelDataAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Straight, t, ExifOrientationMode.RespectExifOrientation, ColorManagementMode.ColorManageToSRgb);
        byte[] px = data.DetachPixelData();
        bool quarter = turn is BitmapRotation.Clockwise90Degrees or BitmapRotation.Clockwise270Degrees;
        int W = (int)(quarter ? oh : ow), H = (int)(quarter ? ow : oh);
        if (px.Length != W * H * 4) { (W, H) = (H, W); }
        if (px.Length != W * H * 4) throw new Refused("This picture can't be read");
        return new Pixels(px, W, H, dec.DpiX > 0 ? dec.DpiX : 96, k < 1);
    }

    static bool HasAlpha(Pixels p)
    {
        for (int i = 3; i < p.Bgra.Length; i += 4) if (p.Bgra[i] < 255) return true;
        return false;
    }

    /// <summary>Over white (a JPEG has no see-through): transparent parts become white, not black.</summary>
    static byte[] OnWhite(Pixels p)
    {
        var o = new byte[p.Bgra.Length];
        for (int i = 0; i < o.Length; i += 4)
        {
            int a = p.Bgra[i + 3];
            o[i] = (byte)((p.Bgra[i] * a + 255 * (255 - a)) / 255);
            o[i + 1] = (byte)((p.Bgra[i + 1] * a + 255 * (255 - a)) / 255);
            o[i + 2] = (byte)((p.Bgra[i + 2] * a + 255 * (255 - a)) / 255);
            o[i + 3] = 255;
        }
        return o;
    }

    static async Task<byte[]> Encode(Pixels p, Guid encoder, float? quality = null)
    {
        using var ms = new Windows.Storage.Streams.InMemoryRandomAccessStream();
        BitmapEncoder enc = quality is float q
            ? await BitmapEncoder.CreateAsync(encoder, ms, new[] { new KeyValuePair<string, BitmapTypedValue>("ImageQuality", new BitmapTypedValue(q, Windows.Foundation.PropertyType.Single)) })
            : await BitmapEncoder.CreateAsync(encoder, ms);
        bool jpeg = encoder == BitmapEncoder.JpegEncoderId;
        enc.SetPixelData(BitmapPixelFormat.Bgra8, jpeg ? BitmapAlphaMode.Ignore : BitmapAlphaMode.Straight, (uint)p.W, (uint)p.H, p.Dpi, p.Dpi, jpeg ? OnWhite(p) : p.Bgra);
        await enc.FlushAsync();
        var bytes = new byte[ms.Size];
        ms.Seek(0);
        await ms.ReadAsync(bytes.AsBuffer(), (uint)bytes.Length, Windows.Storage.Streams.InputStreamOptions.None);
        return bytes;
    }

    static async Task<Done> Picture(string key, string? option, string src, CancellationToken ct)
    {
        long before = new FileInfo(src).Length;
        string ext = Path.GetExtension(src).ToLowerInvariant();
        bool jpgIn = ext is ".jpg" or ".jpeg" or ".jfif";
        switch (key)
        {
            case "resize":
            {
                Pixels p = option switch
                {
                    "75%" => await Load(src, ct, scale: 0.75),
                    "50%" => await Load(src, ct, scale: 0.5),
                    "25%" => await Load(src, ct, scale: 0.25),
                    "1920 px" => await Load(src, ct, 1920),
                    "1280 px" => await Load(src, ct, 1280),
                    "512 px" => await Load(src, ct, 512),
                    _ => throw new Refused("Pick a size"),
                };
                if (!p.Scaled) throw new Refused("It's already smaller than that");
                string suffix = option!.EndsWith('%') ? "-" + option.TrimEnd('%') : "-" + option.Replace(" px", "");
                return await SaveLike(p, src, suffix, before, ct);
            }
            case "rotate":
            {
                var turn = option switch { "Right" => BitmapRotation.Clockwise90Degrees, "Left" => BitmapRotation.Clockwise270Degrees, "Upside down" => BitmapRotation.Clockwise180Degrees, _ => throw new Refused("Pick a side") };
                return await SaveLike(await Load(src, ct, turn: turn), src, "-turned", null, ct);
            }
            case "clean":
                // a fresh file holds only the picture: the camera, the place and the date stay behind
                return await SaveLike(await Load(src, ct), src, "-clean", null, ct, keep: 0.95f);
            case "small":
            {
                var p = await Load(src, ct, 3840); // (bigger than a 4K screen is weight nobody sees)
                string made;
                if (HasAlpha(p)) made = await WebP(p, src, "-small", Q(PictureLevel, 70, 80, 88), ct);
                else { made = Out(src, "-small", ".jpg"); await File.WriteAllBytesAsync(made, await Encode(p, BitmapEncoder.JpegEncoderId, Q(PictureLevel, 0.7f, 0.8f, 0.88f)), ct); }
                if (new FileInfo(made).Length >= before)
                {
                    File.Delete(made);
                    throw new Refused("It's already as small as it gets");
                }
                return new Done(new[] { made }, Note(made, before));
            }
            case "png":
            {
                string made = Out(src, "", ".png");
                await File.WriteAllBytesAsync(made, await Encode(await Load(src, ct), BitmapEncoder.PngEncoderId), ct);
                return new Done(new[] { made }, Note(made));
            }
            case "jpg":
            {
                string made = Out(src, "", ".jpg");
                await File.WriteAllBytesAsync(made, await Encode(await Load(src, ct), BitmapEncoder.JpegEncoderId, Q(PictureLevel, 0.85f, 0.92f, 0.97f)), ct);
                return new Done(new[] { made }, Note(made));
            }
            case "webp":
            {
                var p = await Load(src, ct);
                string made = await WebP(p, src, "", Q(PictureLevel, jpgIn ? 75 : 80, jpgIn ? 85 : 90, 95), ct);
                return new Done(new[] { made }, Note(made));
            }
            case "ico":
            {
                string made = Out(src, "", ".ico");
                await File.WriteAllBytesAsync(made, await Icon(src, ct), ct);
                return new Done(new[] { made }, Note(made));
            }
        }
        throw new Refused("Unknown action");
    }

    /// <summary>Saved in the source's own format (JPEG stays JPEG, the rest becomes PNG unless it's a WebP).</summary>
    static async Task<Done> SaveLike(Pixels p, string src, string suffix, long? before, CancellationToken ct, float? keep = null)
    {
        float quality = keep ?? Q(PictureLevel, 0.85f, 0.9f, 0.95f);
        string ext = Path.GetExtension(src).ToLowerInvariant();
        string made;
        if (ext is ".jpg" or ".jpeg" or ".jfif") { made = Out(src, suffix, ".jpg"); await File.WriteAllBytesAsync(made, await Encode(p, BitmapEncoder.JpegEncoderId, quality), ct); }
        else if (ext is ".tif" or ".tiff") { made = Out(src, suffix, ".tif"); await File.WriteAllBytesAsync(made, await Encode(p, BitmapEncoder.TiffEncoderId), ct); }
        else if (ext == ".webp") made = await WebP(p, src, suffix, 90, ct);
        else { made = Out(src, suffix, ".png"); await File.WriteAllBytesAsync(made, await Encode(p, BitmapEncoder.PngEncoderId), ct); }
        return new Done(new[] { made }, Note(made, before));
    }

    /// <summary>WebP through ffmpeg (Windows reads WebP but can't write it), from a lossless copy of the pixels.</summary>
    static async Task<string> WebP(Pixels p, string src, string suffix, int quality, CancellationToken ct)
    {
        string png = Path.Combine(Path.GetTempPath(), $"pixo-{Guid.NewGuid():N}.png");
        string made = Out(src, suffix, ".webp");
        try
        {
            await File.WriteAllBytesAsync(png, await Encode(p, BitmapEncoder.PngEncoderId), ct);
            await Ffmpeg(new[] { "-i", png, "-c:v", "libwebp", "-quality", quality.ToString(), "-map_metadata", "-1", made }, null, 0, ct);
            return made;
        }
        catch { try { File.Delete(made); } catch { } throw; }
        finally { try { File.Delete(png); } catch { } }
    }

    /// <summary>A Windows icon: the picture square (centred, see-through around it) at 16, 32, 48 and 256, each as PNG.</summary>
    static async Task<byte[]> Icon(string src, CancellationToken ct)
    {
        var frames = new List<(int Size, byte[] Png)>();
        foreach (int s in new[] { 16, 32, 48, 256 })
        {
            var p = await Load(src, ct, (uint)s);
            var sq = new byte[s * s * 4];
            int ox = (s - p.W) / 2, oy = (s - p.H) / 2;
            for (int y = 0; y < p.H && y + oy < s; y++)
                Buffer.BlockCopy(p.Bgra, y * p.W * 4, sq, ((y + oy) * s + ox) * 4, Math.Min(p.W, s - ox) * 4);
            frames.Add((s, await Encode(new Pixels(sq, s, s, 96), BitmapEncoder.PngEncoderId)));
        }
        return IcoFile(frames);
    }

    /// <summary>The .ico container: a header, one entry per size, then each PNG as is (Windows Vista and later read them).</summary>
    public static byte[] IcoFile(IReadOnlyList<(int Size, byte[] Png)> frames)
    {
        using var ms = new MemoryStream();
        using var w = new BinaryWriter(ms);
        w.Write((ushort)0); w.Write((ushort)1); w.Write((ushort)frames.Count);
        int offset = 6 + 16 * frames.Count;
        foreach (var (size, png) in frames)
        {
            w.Write((byte)(size >= 256 ? 0 : size)); w.Write((byte)(size >= 256 ? 0 : size)); // (0 means 256)
            w.Write((byte)0); w.Write((byte)0); w.Write((ushort)1); w.Write((ushort)32);
            w.Write(png.Length); w.Write(offset);
            offset += png.Length;
        }
        foreach (var (_, png) in frames) w.Write(png);
        return ms.ToArray();
    }

    /// <summary>Pictures as the pages of one PDF, each page the picture's own size (JPEGs as they are, others as PNG).</summary>
    static async Task<Done> ImagesToPdf(IReadOnlyList<string> files, CancellationToken ct)
    {
        using var b = new UglyToad.PdfPig.Writer.PdfDocumentBuilder();
        foreach (var f in files)
        {
            ct.ThrowIfCancellationRequested();
            var p = await Load(f, ct, 2480); // (an A4 page at 300 dpi at most)
            bool alpha = HasAlpha(p);
            byte[] img = alpha ? await Encode(p, BitmapEncoder.PngEncoderId) : await Encode(p, BitmapEncoder.JpegEncoderId, 0.9f);
            // the page in points (1/72 in): the picture at 150 dpi, so a phone photo makes a page about A4
            double pw = p.W * 72.0 / 150, ph = p.H * 72.0 / 150;
            var page = b.AddPage(pw, ph);
            var rect = new UglyToad.PdfPig.Core.PdfRectangle(0, 0, pw, ph);
            if (alpha) page.AddPng(img, rect); else page.AddJpeg(img, rect);
        }
        string made = FreeName(OutFolder(files[0]), Path.GetFileNameWithoutExtension(files[0]), ".pdf");
        await File.WriteAllBytesAsync(made, b.Build(), ct);
        return new Done(new[] { made }, Note(made) + (files.Count > 1 ? $" · {files.Count} pages" : ""));
    }

    // ───────────────────────────── sound and video ─────────────────────────────

    static string FfmpegExe => Path.Combine(AppContext.BaseDirectory, "Tools", "Downloads", "ffmpeg", "ffmpeg.exe");
    public static bool HasFfmpeg => File.Exists(FfmpegExe);

    static async Task<Done> Media(string key, string src, IProgress<double>? progress, int count, CancellationToken ct)
    {
        string ext = Path.GetExtension(src).ToLowerInvariant();
        (string suffix, string outExt, string[] args, double cap) = key switch
        {
            "mp4" => ("", ".mp4", new[] { "-c:v", "libx264", "-preset", "veryfast", "-crf", Q(VideoLevel, "26", "23", "20"), "-pix_fmt", "yuv420p", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart" }, 0),
            "vsmall" => ("-small", ".mp4", new[] { "-c:v", "libx264", "-preset", "veryfast", "-crf", Q(VideoLevel, "30", "28", "25"), "-pix_fmt", "yuv420p", "-vf", "scale='trunc(min(1280,iw)/2)*2':-2", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart" }, 0),
            "mp3" => ("", ".mp3", new[] { "-vn", "-c:a", "libmp3lame", "-q:a", "2" }, 0),
            "wav" => ("", ".wav", new[] { "-vn", "-c:a", "pcm_s16le" }, 0),
            // a GIF of a whole film would weigh hundreds of MB: the first seconds (10 unless chosen), at a size that shares well
            "gif" => ("", ".gif", new[] { "-t", GifSeconds.ToString(), "-vf", $"fps={GifFps},scale='min({GifWidth},iw)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4", "-loop", "0" }, GifSeconds),
            "even" => ("-even", ext is ".mp3" or ".wav" or ".m4a" or ".flac" or ".ogg" or ".opus" ? ext : ".mp3",
                new[] { "-vn", "-af", "loudnorm=I=-16:TP=-1.5:LRA=11" }.Concat(ext switch
                {
                    ".wav" => new[] { "-c:a", "pcm_s16le" },
                    ".m4a" => new[] { "-c:a", "aac", "-b:a", "192k" },
                    ".flac" => new[] { "-c:a", "flac" },
                    ".ogg" => new[] { "-c:a", "libvorbis", "-q:a", "6" },
                    ".opus" => new[] { "-c:a", "libopus", "-b:a", "160k" },
                    _ => new[] { "-c:a", "libmp3lame", "-q:a", "2" },
                }).ToArray(), 0),
            _ => throw new Refused("Unknown action"),
        };
        if (key == "vsmall" && ext == ".mp4") suffix = "-small";
        string made = Out(src, suffix, outExt);
        long before = new FileInfo(src).Length;
        try
        {
            await Ffmpeg(new[] { "-i", src }.Concat(args).Append(made).ToArray(), count == 1 ? progress : null, cap, ct);
        }
        catch (Refused r) when (r.Message.Contains("does not contain any stream") || r.Message.Contains("matches no streams"))
        {
            throw new Refused(key is "mp3" or "wav" or "even" ? "There's no sound in it" : "There's no picture in it");
        }
        if (key == "vsmall" && new FileInfo(made).Length >= before)
        {
            File.Delete(made);
            throw new Refused("It's already as small as it gets");
        }
        return new Done(new[] { made }, Note(made, key == "vsmall" ? before : null) + (key == "gif" ? $" · {GifSeconds} s" : ""));
    }

    static readonly Regex Duration = new(@"Duration: (\d+):(\d+):(\d+(?:\.\d+)?)"), At = new(@"time=(\d+):(\d+):(\d+(?:\.\d+)?)");

    /// <summary>Runs ffmpeg; its progress read from what it prints. A failure deletes the half-made file.</summary>
    static async Task Ffmpeg(string[] args, IProgress<double>? progress, double cap, CancellationToken ct)
    {
        if (!HasFfmpeg) throw new Refused("The media tools are missing: reinstall Pixo");
        var psi = new ProcessStartInfo(FfmpegExe) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true, RedirectStandardOutput = true };
        foreach (var a in new[] { "-hide_banner", "-nostdin", "-y" }.Concat(args)) psi.ArgumentList.Add(a);
        using var proc = Process.Start(psi) ?? throw new Refused("ffmpeg didn't start");
        try { proc.PriorityClass = ProcessPriorityClass.BelowNormal; } catch { } // (the PC stays quick while it works)
        string made = args[^1];
        double total = cap;
        var tail = new Queue<string>();
        _ = proc.StandardOutput.ReadToEndAsync(ct);
        using var stop = ct.Register(() => { try { proc.Kill(true); } catch { } });
        try
        {
            while (await proc.StandardError.ReadLineAsync(ct) is { } line)
            {
                if (tail.Count > 6) tail.Dequeue();
                tail.Enqueue(line);
                if (total <= 0 && Duration.Match(line) is { Success: true } d) total = Secs(d);
                else if (total > 0 && progress != null && At.Match(line) is { Success: true } t) progress.Report(Math.Clamp(Secs(t) / total, 0, 1));
            }
            await proc.WaitForExitAsync(ct);
        }
        catch (OperationCanceledException)
        {
            // stopped: ffmpeg lets go of the half-made file once it's gone, then the file goes too
            try { proc.Kill(true); proc.WaitForExit(3000); } catch { }
            for (int i = 0; i < 10 && File.Exists(made); i++) { try { File.Delete(made); } catch { Thread.Sleep(100); } }
            throw;
        }
        if (proc.ExitCode != 0 || !File.Exists(made) || new FileInfo(made).Length == 0)
        {
            try { File.Delete(made); } catch { }
            AppLog.Write("toolbox: ffmpeg failed: " + string.Join(" | ", tail));
            throw new Refused(string.Join(" ", tail).Contains("does not contain any stream") || string.Join(" ", tail).Contains("matches no streams")
                ? "does not contain any stream" : "This file couldn't be converted");
        }
        progress?.Report(1);
    }

    static double Secs(Match m) => int.Parse(m.Groups[1].Value) * 3600 + int.Parse(m.Groups[2].Value) * 60 + double.Parse(m.Groups[3].Value, System.Globalization.CultureInfo.InvariantCulture);

    // ───────────────────────────── PDF ─────────────────────────────

    static UglyToad.PdfPig.PdfDocument OpenPdf(string path)
    {
        try { return UglyToad.PdfPig.PdfDocument.Open(path); }
        catch (Exception ex) when (ex.Message.Contains("password", StringComparison.OrdinalIgnoreCase)) { throw new Refused("This PDF has a password"); }
        catch { throw new Refused("This PDF can't be read"); }
    }

    static Done MergePdfs(IReadOnlyList<string> files)
    {
        foreach (var f in files) using (OpenPdf(f)) { } // (a locked or broken one is named before anything is made)
        string made = FreeName(OutFolder(files[0]), Path.GetFileNameWithoutExtension(files[0]) + " + " + (files.Count - 1), ".pdf");
        File.WriteAllBytes(made, UglyToad.PdfPig.Writer.PdfMerger.Merge(files.ToArray()));
        using var doc = UglyToad.PdfPig.PdfDocument.Open(made);
        return new Done(new[] { made }, Note(made) + $" · {doc.NumberOfPages} pages");
    }

    static Done SplitPdf(string src, CancellationToken ct)
    {
        using var doc = OpenPdf(src);
        if (doc.NumberOfPages < 2) throw new Refused("It has only one page");
        string folder = FreeName(OutFolder(src), Path.GetFileNameWithoutExtension(src) + " pages", "");
        Directory.CreateDirectory(folder);
        string stem = Path.GetFileNameWithoutExtension(src);
        int digits = doc.NumberOfPages.ToString().Length;
        for (int n = 1; n <= doc.NumberOfPages; n++)
        {
            ct.ThrowIfCancellationRequested();
            using var b = new UglyToad.PdfPig.Writer.PdfDocumentBuilder();
            b.AddPage(doc, n);
            File.WriteAllBytes(Path.Combine(folder, $"{stem} {n.ToString().PadLeft(digits, '0')}.pdf"), b.Build());
        }
        return new Done(new[] { folder }, $"{Path.GetFileName(folder)} · {doc.NumberOfPages} files");
    }

    static Done RotatePdf(string src, string? option)
    {
        int by = option switch { "Right" => 90, "Left" => 270, "Upside down" => 180, _ => throw new Refused("Pick a side") };
        using var doc = OpenPdf(src);
        using var b = new UglyToad.PdfPig.Writer.PdfDocumentBuilder();
        for (int n = 1; n <= doc.NumberOfPages; n++)
        {
            var page = b.AddPage(doc, n);
            page.SetRotation(new UglyToad.PdfPig.Content.PageRotationDegrees((doc.GetPage(n).Rotation.Value + by) % 360));
        }
        string made = Out(src, "-turned", ".pdf");
        File.WriteAllBytes(made, b.Build());
        return new Done(new[] { made }, Note(made));
    }

    /// <summary>Each page drawn as a PNG (twice its size on screen, so text stays sharp), in a folder of its own.</summary>
    static async Task<Done> PdfPictures(string src, CancellationToken ct)
    {
        Windows.Data.Pdf.PdfDocument pdf;
        try
        {
            var file = await Windows.Storage.StorageFile.GetFileFromPathAsync(Path.GetFullPath(src));
            pdf = await Windows.Data.Pdf.PdfDocument.LoadFromFileAsync(file);
        }
        catch { throw new Refused("This PDF can't be read"); }
        string folder = FreeName(OutFolder(src), Path.GetFileNameWithoutExtension(src) + " pictures", "");
        Directory.CreateDirectory(folder);
        string stem = Path.GetFileNameWithoutExtension(src);
        int digits = pdf.PageCount.ToString().Length;
        for (uint i = 0; i < pdf.PageCount; i++)
        {
            ct.ThrowIfCancellationRequested();
            using var page = pdf.GetPage(i);
            using var ms = new Windows.Storage.Streams.InMemoryRandomAccessStream();
            uint width = (uint)Math.Clamp(page.Size.Width * 2, 200, 4000);
            await page.RenderToStreamAsync(ms, new Windows.Data.Pdf.PdfPageRenderOptions { DestinationWidth = width, BitmapEncoderId = BitmapEncoder.PngEncoderId });
            var bytes = new byte[ms.Size];
            ms.Seek(0);
            await ms.ReadAsync(bytes.AsBuffer(), (uint)bytes.Length, Windows.Storage.Streams.InputStreamOptions.None);
            await File.WriteAllBytesAsync(Path.Combine(folder, $"{stem} {(i + 1).ToString().PadLeft(digits, '0')}.png"), bytes, ct);
        }
        return new Done(new[] { folder }, $"{Path.GetFileName(folder)} · {pdf.PageCount} pictures");
    }

    static Done PdfText(string src)
    {
        using var doc = OpenPdf(src);
        var sb = new StringBuilder();
        foreach (var page in doc.GetPages())
        {
            string t;
            try { t = UglyToad.PdfPig.DocumentLayoutAnalysis.TextExtractor.ContentOrderTextExtractor.GetText(page); } catch { t = page.Text; }
            t = Regex.Replace(t, @"[ \t]+\n", "\n").Trim();
            if (t.Length > 0) sb.AppendLine(t).AppendLine();
        }
        string all = sb.ToString().Trim();
        if (all.Length == 0) throw new Refused("No text in it (it's scanned pictures)");
        return new Done(Array.Empty<string>(), $"Copied · {CountLine(all)}", all);
    }

    // ───────────────────────────── text ─────────────────────────────

    public static Done Tidy(string text)
    {
        try
        {
            using var doc = JsonDocument.Parse(text.Trim(), new JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip });
            string tidy = JsonSerializer.Serialize(doc.RootElement, new JsonSerializerOptions { WriteIndented = true, Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping });
            return new Done(Array.Empty<string>(), "Tidy JSON copied", tidy);
        }
        catch (JsonException ex) { throw new Refused($"Not valid JSON (line {(ex.LineNumber ?? 0) + 1})"); }
    }

    public static Done Case(string text, string? option)
    {
        var culture = System.Globalization.CultureInfo.CurrentCulture;
        string r = option switch
        {
            "UPPER" => text.ToUpper(culture),
            "lower" => text.ToLower(culture),
            "Title Case" => culture.TextInfo.ToTitleCase(text.ToLower(culture)),
            "Sentence case" => Regex.Replace(text.ToLower(culture), @"(^\s*|[.!?]\s+)(\p{Ll})", m => m.Groups[1].Value + m.Groups[2].Value.ToUpper(culture)),
            _ => throw new Refused("Pick a case"),
        };
        return new Done(Array.Empty<string>(), $"{option} copied", r);
    }

    public static string CountLine(string text)
    {
        int words = Regex.Matches(text, @"[\p{L}\p{N}][\p{L}\p{N}'’\-]*").Count;
        int lines = text.Length == 0 ? 0 : text.Split('\n').Length;
        return $"{words:N0} words · {text.Length:N0} characters · {lines:N0} lines";
    }

    static Done Count(string text) => new(Array.Empty<string>(), CountLine(text));

    public static Done Base64(string text, string? option)
    {
        if (option == "Encode") return new Done(Array.Empty<string>(), "Base64 copied", Convert.ToBase64String(Encoding.UTF8.GetBytes(text)));
        if (option != "Decode") throw new Refused("Pick a way");
        try
        {
            string t = Regex.Replace(text, @"\s", "").Replace('-', '+').Replace('_', '/');
            t = t.PadRight(t.Length + (4 - t.Length % 4) % 4, '=');
            string r = new UTF8Encoding(false, true).GetString(Convert.FromBase64String(t));
            return new Done(Array.Empty<string>(), "Decoded text copied", r);
        }
        catch { throw new Refused("This isn't Base64 text"); }
    }

    static Done Qr(string text, string? source)
    {
        text = text.Trim();
        if (text.Length == 0) throw new Refused("There's no text");
        if (Encoding.UTF8.GetByteCount(text) > 1200) throw new Refused("Too long for a QR code a phone can read");
        var data = new QRCoder.QRCodeGenerator().CreateQrCode(text, QRCoder.QRCodeGenerator.ECCLevel.M);
        byte[] png = new QRCoder.PngByteQRCode(data).GetGraphic(12);
        string stem = source != null ? Path.GetFileNameWithoutExtension(source) + "-qr" : "QR " + string.Concat(Regex.Replace(text, @"^https?://(www\.)?", "").Replace('/', ' ').Take(24)).Trim();
        string made = FreeName(OutFolder(source), stem, ".png");
        File.WriteAllBytes(made, png);
        return new Done(new[] { made }, Note(made));
    }

    // ───────────────────────────── any file ─────────────────────────────

    static async Task<Done> Zip(IReadOnlyList<string> files, CancellationToken ct)
    {
        string first = files[0].TrimEnd('\\', '/');
        string stem = Path.GetFileNameWithoutExtension(first) + (files.Count > 1 ? $" + {files.Count - 1}" : "");
        string dir = OutFolder(first);
        string made = FreeName(dir, stem, ".zip");
        string part = Path.Combine(dir, $".pixo-{Guid.NewGuid():N}.part");
        bool owned = false;
        try
        {
            using (var zip = ZipFile.Open(part, ZipArchiveMode.Create))
            {
                owned = true;
                foreach (var f in files)
                {
                    ct.ThrowIfCancellationRequested();
                    string p = Path.TrimEndingDirectorySeparator(Path.GetFullPath(f));
                    if (Directory.Exists(p))
                    {
                        string root = Path.GetDirectoryName(p) ?? p;
                        var options = new EnumerationOptions { RecurseSubdirectories = true, AttributesToSkip = FileAttributes.ReparsePoint, IgnoreInaccessible = false };
                        foreach (var file in Directory.EnumerateFiles(p, "*", options))
                        {
                            ct.ThrowIfCancellationRequested();
                            if (string.Equals(file, part, StringComparison.OrdinalIgnoreCase)) continue;
                            await zip.CreateEntryFromFileAsync(file, Path.GetRelativePath(root, file).Replace('\\', '/'), CompressionLevel.Optimal, ct);
                        }
                    }
                    else await zip.CreateEntryFromFileAsync(p, Path.GetFileName(p), CompressionLevel.Optimal, ct);
                }
            }
            ct.ThrowIfCancellationRequested();
            File.Move(part, made);
        }
        catch { if (owned) try { File.Delete(part); } catch { } throw; }
        return new Done(new[] { made }, Note(made));
    }

    static async Task<Done> Unzip(string src, CancellationToken ct)
    {
        string dir = OutFolder(src);
        string folder = FreeName(dir, Path.GetFileNameWithoutExtension(src), "");
        string staging = Path.Combine(dir, $".pixo-{Guid.NewGuid():N}");
        Directory.CreateDirectory(staging);
        try
        {
            // The framework checks that each entry stays inside the staging folder.
            await ZipFile.ExtractToDirectoryAsync(src, staging, ct);
            int n = Directory.EnumerateFiles(staging, "*", SearchOption.AllDirectories).Count();
            ct.ThrowIfCancellationRequested();
            Directory.Move(staging, folder);
            return new Done(new[] { folder }, $"{Path.GetFileName(folder)} · {n} files");
        }
        catch (InvalidDataException) { throw new Refused("This zip is damaged or locked"); }
        catch (IOException ex) when (ex.Message.Contains("outside")) { throw new Refused("This zip tries to write outside its folder"); }
        finally { if (Directory.Exists(staging)) try { Directory.Delete(staging, true); } catch { } }
    }

    static async Task<Done> Hash(string src, CancellationToken ct)
    {
        using var s = File.OpenRead(src);
        string hex = Convert.ToHexString(await SHA256.HashDataAsync(s, ct)).ToLowerInvariant();
        ct.ThrowIfCancellationRequested();
        return new Done(Array.Empty<string>(), $"SHA-256 {hex[..8]}…{hex[^8..]} copied", hex);
    }
}
