using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Text;
using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>
/// The Downloads page's engine: any link in, a file out.
///  • a link straight to a file (a zip, a PDF, an installer, a picture, a video file...): Pixo downloads it itself;
///  • a page with videos or music on it (YouTube, TikTok, Instagram, X, Reddit, SoundCloud and ~1,800 more): yt-dlp,
///    with ffmpeg joining the best picture with its sound (or making the MP3) and QuickJS for YouTube's full list;
///  • any other page: the picture or video it shares (what a link preview shows).
/// The three tools come with Pixo (Tools\Downloads, put there when Pixo is built); nothing is fetched or updated here.
/// </summary>
public static class Grab
{
    static string Dir => Path.Combine(AppContext.BaseDirectory, "Tools", "Downloads");
    static string YtDlp => Path.Combine(Dir, "yt-dlp.exe");
    static string Qjs => Path.Combine(Dir, "qjs.exe");
    static string Ffmpeg => Path.Combine(Dir, "ffmpeg");
    public static bool Ready => File.Exists(YtDlp) && File.Exists(Path.Combine(Ffmpeg, "ffmpeg.exe"));
    public static string Versions { get { try { var f = Path.Combine(Dir, "versions.txt"); return File.Exists(f) ? File.ReadAllText(f).Trim() : ""; } catch { return ""; } } }

    static readonly HttpClient Http = MakeHttp();
    static HttpClient MakeHttp()
    {
        var h = new HttpClient(new HttpClientHandler { AllowAutoRedirect = true, AutomaticDecompression = System.Net.DecompressionMethods.All }) { Timeout = Timeout.InfiniteTimeSpan };
        h.DefaultRequestHeaders.UserAgent.ParseAdd("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36");
        return h;
    }

    /// <summary>How a download is going (each field may be unknown: -1 or empty).</summary>
    public sealed class State
    {
        public string Title = "", Stage = "", File = "";
        public long Done = -1, Total = -1;
        public double Speed = -1, Eta = -1;
        public int Files;
        /// <summary>What the site says about it: its picture's address, how long it lasts (s), its height (px).</summary>
        public string ThumbUrl = "";
        public double Duration = -1;
        public int Height = -1;
        public double Fraction => Total > 0 && Done >= 0 ? Math.Clamp((double)Done / Total, 0, 1) : -1;
    }

    /// <param name="Mode">"auto" (Pixo picks), "video", "audio", "images" (every picture on a page), "page" (the page itself) or "file" (the link as it is).</param>
    /// <param name="PageFormat">A page saved as "pdf" or "html".</param>
    /// <param name="LargeImagesOnly">Pictures: leave out icons and other small ones.</param>
    public sealed record Options(string Folder, bool Audio, string Quality, string AudioFormat, string Mode = "auto", string PageFormat = "pdf", bool LargeImagesOnly = true, bool Playlist = false);

    /// <summary>Sites known to be pages of videos or music: straight to yt-dlp, no need to look first.</summary>
    static readonly string[] MediaHosts =
    {
        "youtube.com", "youtu.be", "tiktok.com", "instagram.com", "x.com", "twitter.com", "facebook.com", "fb.watch", "reddit.com", "redd.it",
        "twitch.tv", "vimeo.com", "dailymotion.com", "soundcloud.com", "bandcamp.com", "bilibili.com", "pinterest.", "tumblr.com", "streamable.com",
        "kick.com", "rumble.com", "mixcloud.com", "threads.net", "snapchat.com", "linkedin.com", "9gag.com", "imgur.com", "vk.com", "ok.ru",
    };

    static bool IsMediaHost(Uri u) => MediaHosts.Any(h => u.Host.EndsWith(h.TrimEnd('.'), StringComparison.OrdinalIgnoreCase) || (h.EndsWith('.') && u.Host.Contains(h, StringComparison.OrdinalIgnoreCase)));

    /// <summary>Downloads whatever the link holds; the path of what was saved comes back.</summary>
    public static async Task<string> RunAsync(string url, Options o, Action<State> report, CancellationToken ct)
    {
        var uri = new Uri(url);
        Directory.CreateDirectory(o.Folder);
        var st = new State();
        switch (o.Mode)
        {
            case "file": return await FileAsync(uri, o.Folder, null, st, report, ct);
            case "images": return await ImagesAsync(uri, o, st, report, ct);
            case "page": return await PageAsync(uri, o, st, report, ct);
            case "video": return await MediaAsync(url, o with { Audio = false }, st, report, ct);
            case "audio": return await MediaAsync(url, o with { Audio = true }, st, report, ct);
        }
        if (!IsMediaHost(uri))
        {
            // a file, or a page? the headers say (a page goes to yt-dlp, then to its shared picture or video)
            var head = await ProbeAsync(uri, ct);
            if (head is { Page: false }) return await FileAsync(uri, o.Folder, head.Value.Name, st, report, ct);
        }
        try { return await MediaAsync(url, o, st, report, ct); }
        catch (GrabException ex) when (ex.NoMedia)
        {
            var shared = await SharedMediaAsync(uri, ct) ?? throw new GrabException("There's nothing to download at this link");
            st.Stage = "";
            return await FileAsync(shared, o.Folder, null, st, report, ct);
        }
    }

    public sealed class GrabException(string message, bool noMedia = false) : Exception(message) { public bool NoMedia { get; } = noMedia; }

    static async Task<(bool Page, string? Name)?> ProbeAsync(Uri uri, CancellationToken ct)
    {
        try
        {
            using var req = new HttpRequestMessage(HttpMethod.Get, uri);
            using var resp = await Http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, ct);
            if (!resp.IsSuccessStatusCode) return null;
            string type = resp.Content.Headers.ContentType?.MediaType ?? "";
            bool attachment = resp.Content.Headers.ContentDisposition?.DispositionType == "attachment";
            bool page = !attachment && type.Contains("html");
            return (page, NameOf(resp, uri));
        }
        catch (Exception ex) when (ex is not OperationCanceledException) { return null; }
    }

    /// <summary>A file's name: the one the server gives, else the link's last part, with an extension from its type.</summary>
    static string NameOf(HttpResponseMessage resp, Uri uri)
    {
        string? name = resp.Content.Headers.ContentDisposition?.FileNameStar ?? resp.Content.Headers.ContentDisposition?.FileName;
        name = name?.Trim('"', ' ');
        if (string.IsNullOrWhiteSpace(name))
        {
            var last = (resp.RequestMessage?.RequestUri ?? uri).AbsolutePath.Split('/', StringSplitOptions.RemoveEmptyEntries).LastOrDefault() ?? "";
            name = Uri.UnescapeDataString(last);
        }
        if (string.IsNullOrWhiteSpace(name)) name = "download";
        if (Path.GetExtension(name).Length is < 2 or > 6)
        {
            string ext = (resp.Content.Headers.ContentType?.MediaType ?? "") switch
            {
                "image/jpeg" => ".jpg", "image/png" => ".png", "image/gif" => ".gif", "image/webp" => ".webp", "image/avif" => ".avif", "image/svg+xml" => ".svg",
                "video/mp4" => ".mp4", "video/webm" => ".webm", "audio/mpeg" => ".mp3", "audio/mp4" => ".m4a", "audio/ogg" => ".ogg", "audio/wav" => ".wav",
                "application/pdf" => ".pdf", "application/zip" => ".zip", "application/x-7z-compressed" => ".7z", "application/x-rar-compressed" => ".rar",
                "application/x-msdownload" or "application/vnd.microsoft.portable-executable" => ".exe", "application/x-msi" => ".msi", "text/plain" => ".txt",
                _ => "",
            };
            name += ext;
        }
        return Safe(name);
    }

    public static string Safe(string name)
    {
        var bad = Path.GetInvalidFileNameChars();
        var s = new string(name.Select(c => bad.Contains(c) ? '_' : c).ToArray()).Trim().TrimEnd('.');
        if (s.Length > 150) s = s[..(150 - Path.GetExtension(s).Length)] + Path.GetExtension(s);
        return s.Length == 0 ? "download" : s;
    }

    /// <summary>A name not taken yet in the folder ("file (2).zip").</summary>
    static string Free(string folder, string name)
    {
        string path = Path.Combine(folder, name), stem = Path.GetFileNameWithoutExtension(name), ext = Path.GetExtension(name);
        for (int i = 2; File.Exists(path) || File.Exists(path + ".part"); i++) path = Path.Combine(folder, $"{stem} ({i}){ext}");
        return path;
    }

    /// <summary>A file straight from its link, written as .part and named when it's whole.</summary>
    static async Task<string> FileAsync(Uri uri, string folder, string? name, State st, Action<State> report, CancellationToken ct, bool oneStream = false)
    {
        var resp = await Http.GetAsync(uri, HttpCompletionOption.ResponseHeadersRead, ct);
        using var _ = resp;
        if (!resp.IsSuccessStatusCode) throw new GrabException($"The site answered {(int)resp.StatusCode} ({resp.ReasonPhrase})");
        name ??= NameOf(resp, uri);
        string path = Free(folder, name), part = path + ".part";
        st.Title = Path.GetFileName(path);
        st.Total = resp.Content.Headers.ContentLength ?? -1;
        st.Done = 0;
        st.Stage = "";
        report(st);
        if (!oneStream && st.Total >= 8L << 20 && resp.Headers.AcceptRanges.Contains("bytes"))
        {
            resp.Dispose();
            try
            {
                await PartsAsync(uri, part, st, report, ct);
                File.Move(part, path);
                st.File = path; st.Files = 1; st.Done = st.Total;
                report(st);
                return path;
            }
            catch (NotSupportedException) { st.Done = 0; try { File.Delete(part); } catch { } } // (it answered a part with the whole file: one stream it is)
            catch { try { File.Delete(part); } catch { } throw; }
            return await FileAsync(uri, folder, Path.GetFileName(path), st, report, ct, oneStream: true);
        }
        try
        {
            await using (var src = await resp.Content.ReadAsStreamAsync(ct))
            await using (var dst = new FileStream(part, FileMode.Create, FileAccess.Write, FileShare.None, 1 << 16, useAsync: true))
            {
                var buf = new byte[1 << 16];
                var clock = Stopwatch.StartNew();
                long lastBytes = 0; double lastT = 0;
                int n;
                while ((n = await src.ReadAsync(buf, ct)) > 0)
                {
                    await dst.WriteAsync(buf.AsMemory(0, n), ct);
                    st.Done += n;
                    double t = clock.Elapsed.TotalSeconds;
                    if (t - lastT >= 0.4)
                    {
                        st.Speed = (st.Done - lastBytes) / (t - lastT);
                        st.Eta = st.Total > 0 && st.Speed > 0 ? (st.Total - st.Done) / st.Speed : -1;
                        lastBytes = st.Done; lastT = t;
                        report(st);
                    }
                }
            }
            File.Move(part, path);
        }
        catch { try { File.Delete(part); } catch { } throw; }
        st.File = path;
        st.Files = 1;
        st.Total = st.Done;
        report(st);
        return path;
    }

    /// <summary>
    /// A file in 2 to 8 parts fetched side by side (a part each 4 MB or more), each written in its place: as fast as the
    /// line allows, where one connection is held back by the server. A part cut off goes on from where it was.
    /// </summary>
    static async Task PartsAsync(Uri uri, string part, State st, Action<State> report, CancellationToken ct)
    {
        long total = st.Total;
        using (var f = new FileStream(part, FileMode.Create, FileAccess.Write, FileShare.ReadWrite)) f.SetLength(total);
        int parts = (int)Math.Clamp(total / (4L << 20), 2, 8);
        long size = total / parts;
        var done = new long[1];
        async Task One(int i)
        {
            long pos = i * size, to = i == parts - 1 ? total - 1 : (i + 1) * size - 1;
            int tries = 0;
            while (pos <= to)
            {
                try
                {
                    using var req = new HttpRequestMessage(HttpMethod.Get, uri);
                    req.Headers.Range = new System.Net.Http.Headers.RangeHeaderValue(pos, to);
                    using var r = await Http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, ct);
                    if (r.StatusCode != System.Net.HttpStatusCode.PartialContent) throw new NotSupportedException();
                    await using var src = await r.Content.ReadAsStreamAsync(ct);
                    await using var f = new FileStream(part, FileMode.Open, FileAccess.Write, FileShare.ReadWrite, 1 << 16, useAsync: true) { Position = pos };
                    var buf = new byte[1 << 16];
                    int n;
                    while (pos <= to && (n = await src.ReadAsync(buf.AsMemory(0, (int)Math.Min(buf.Length, to - pos + 1)), ct)) > 0)
                    {
                        await f.WriteAsync(buf.AsMemory(0, n), ct);
                        pos += n;
                        Interlocked.Add(ref done[0], n);
                    }
                    if (pos <= to && ++tries > 5) throw new IOException("The connection kept dropping");
                }
                catch (Exception ex) when (ex is HttpRequestException or IOException && ++tries <= 5) { await Task.Delay(400 * tries, ct); }
            }
        }
        var all = Task.WhenAll(Enumerable.Range(0, parts).Select(One));
        var clock = Stopwatch.StartNew();
        long lastBytes = 0; double lastT = 0;
        while (!all.IsCompleted)
        {
            await Task.WhenAny(all, Task.Delay(350, ct));
            double t = clock.Elapsed.TotalSeconds;
            st.Done = Interlocked.Read(ref done[0]);
            if (t - lastT > 0.2) { st.Speed = (st.Done - lastBytes) / (t - lastT); lastBytes = st.Done; lastT = t; }
            st.Eta = st.Speed > 0 ? (total - st.Done) / st.Speed : -1;
            report(st);
        }
        await all;
    }

    /// <summary>The picture or video a page shares (its link preview), for pages no tool knows.</summary>
    static async Task<Uri?> SharedMediaAsync(Uri page, CancellationToken ct)
    {
        try
        {
            using var resp = await Http.GetAsync(page, HttpCompletionOption.ResponseHeadersRead, ct);
            if (!resp.IsSuccessStatusCode) return null;
            await using var s = await resp.Content.ReadAsStreamAsync(ct);
            var buf = new byte[2_000_000];
            int got = 0, n;
            while (got < buf.Length && (n = await s.ReadAsync(buf.AsMemory(got), ct)) > 0) got += n;
            string html = Encoding.UTF8.GetString(buf, 0, got);
            foreach (var prop in new[] { "og:video:secure_url", "og:video:url", "og:video", "twitter:player:stream", "og:image:secure_url", "og:image", "twitter:image" })
            {
                var m = Regex.Match(html, $@"<meta[^>]+(?:property|name)\s*=\s*[""']{Regex.Escape(prop)}[""'][^>]*content\s*=\s*[""']([^""']+)[""']", RegexOptions.IgnoreCase)
                     is { Success: true } a ? a : Regex.Match(html, $@"<meta[^>]+content\s*=\s*[""']([^""']+)[""'][^>]*(?:property|name)\s*=\s*[""']{Regex.Escape(prop)}[""']", RegexOptions.IgnoreCase);
                if (m.Success && Uri.TryCreate(page, System.Net.WebUtility.HtmlDecode(m.Groups[1].Value), out var u) && u.Scheme.StartsWith("http")) return u;
            }
        }
        catch (Exception ex) when (ex is not OperationCanceledException) { AppLog.Write("grab: page: " + ex.Message); }
        return null;
    }

    // ───────────── a page's pictures, a page itself ─────────────

    /// <summary>A page's HTML (up to 4 MB), or null when it can't be read.</summary>
    static async Task<string?> HtmlAsync(Uri page, CancellationToken ct)
    {
        try
        {
            using var resp = await Http.GetAsync(page, HttpCompletionOption.ResponseHeadersRead, ct);
            if (!resp.IsSuccessStatusCode) return null;
            await using var s = await resp.Content.ReadAsStreamAsync(ct);
            var buf = new byte[4_000_000];
            int got = 0, n;
            while (got < buf.Length && (n = await s.ReadAsync(buf.AsMemory(got), ct)) > 0) got += n;
            return Encoding.UTF8.GetString(buf, 0, got);
        }
        catch (Exception ex) when (ex is not OperationCanceledException) { AppLog.Write("grab: page: " + ex.Message); return null; }
    }

    static string TitleOf(string? html, Uri page)
    {
        var m = html == null ? null : Regex.Match(html, @"<title[^>]*>([^<]{1,300})</title>", RegexOptions.IgnoreCase);
        string t = m is { Success: true } ? System.Net.WebUtility.HtmlDecode(m.Groups[1].Value).Trim() : "";
        return t.Length > 0 ? t : page.Host.Replace("www.", "");
    }

    /// <summary>Every picture a page holds: its img and source tags (the largest of each srcset), lazy ones too, the
    /// pictures it links to, and the one it shares; in page order, each once.</summary>
    public static List<Uri> PicturesIn(string html, Uri page)
    {
        var found = new List<Uri>();
        void Add(string raw)
        {
            raw = System.Net.WebUtility.HtmlDecode(raw.Trim());
            if (raw.Length == 0 || raw.StartsWith("data:", StringComparison.OrdinalIgnoreCase)) return;
            if (Uri.TryCreate(page, raw, out var u) && u.Scheme.StartsWith("http") && !found.Contains(u)) found.Add(u);
        }
        string? Largest(string srcset)
        {
            string? best = null; double bestW = -1;
            foreach (var part in srcset.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            {
                var bits = part.Split(' ', StringSplitOptions.RemoveEmptyEntries);
                if (bits.Length == 0) continue;
                double w = bits.Length > 1 && double.TryParse(bits[1].TrimEnd('w', 'x'), System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var v) ? v : 0;
                if (w >= bestW) { bestW = w; best = bits[0]; }
            }
            return best;
        }
        string? Attr(string tag, string name)
        {
            var m = Regex.Match(tag, $@"\s{name}\s*=\s*(?:""([^""]*)""|'([^']*)')", RegexOptions.IgnoreCase);
            return m.Success ? (m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value) : null;
        }
        foreach (Match tag in Regex.Matches(html, @"<(?:img|source)\b[^>]*>", RegexOptions.IgnoreCase))
        {
            string t = tag.Value;
            var set = Attr(t, "srcset") ?? Attr(t, "data-srcset");
            if (set != null && Largest(set) is { } big) Add(big);
            foreach (var a in new[] { "data-src", "data-original", "data-lazy-src", "data-full", "src" })
                if (Attr(t, a) is { } v) { Add(v); break; }
        }
        foreach (Match a in Regex.Matches(html, @"<a\b[^>]*href\s*=\s*[""']([^""']+\.(?:jpe?g|png|gif|webp|avif|bmp)(?:\?[^""']*)?)[""']", RegexOptions.IgnoreCase))
            Add(a.Groups[1].Value);
        foreach (Match m in Regex.Matches(html, @"<meta[^>]+(?:og:image|twitter:image)[^>]*>", RegexOptions.IgnoreCase))
            if (Attr(m.Value, "content") is { } v) Add(v);
        return found;
    }

    /// <summary>Every picture on a page, into a folder named after it (small ones left out when asked).</summary>
    static async Task<string> ImagesAsync(Uri page, Options o, State st, Action<State> report, CancellationToken ct)
    {
        st.Stage = "read";
        report(st);
        string html = await HtmlAsync(page, ct) ?? throw new GrabException("This page couldn't be read");
        var urls = PicturesIn(html, page);
        if (urls.Count == 0) throw new GrabException("No pictures found on this page");
        string title = TitleOf(html, page);
        string dir = Path.Combine(o.Folder, Safe(title));
        for (int i = 2; Directory.Exists(dir) || File.Exists(dir); i++) dir = Path.Combine(o.Folder, $"{Safe(title)} ({i})");
        Directory.CreateDirectory(dir);
        st.Title = Path.GetFileName(dir);
        st.Stage = "";
        st.Total = urls.Count;
        st.Done = 0;
        report(st);
        int saved = 0;
        long bytes = 0;
        var clock = Stopwatch.StartNew();
        using var gate = new SemaphoreSlim(4);
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        await Task.WhenAll(urls.Select(async u =>
        {
            await gate.WaitAsync(ct);
            try
            {
                using var resp = await Http.GetAsync(u, HttpCompletionOption.ResponseHeadersRead, ct);
                string type = resp.Content.Headers.ContentType?.MediaType ?? "";
                if (!resp.IsSuccessStatusCode || type.Length > 0 && !type.StartsWith("image/")) return;
                var data = await resp.Content.ReadAsByteArrayAsync(ct);
                if (data.Length == 0 || o.LargeImagesOnly && data.Length < 15_000) return;
                string path;
                lock (names) { path = Free(dir, NameOf(resp, u)); names.Add(path); File.WriteAllBytes(path, data); }
                Interlocked.Increment(ref saved);
                Interlocked.Add(ref bytes, data.Length);
            }
            catch (Exception ex) when (ex is not OperationCanceledException) { }
            finally
            {
                gate.Release();
                lock (st) { st.Done++; st.Speed = bytes / Math.Max(0.5, clock.Elapsed.TotalSeconds); }
                report(st);
            }
        }));
        if (saved == 0)
        {
            try { Directory.Delete(dir, recursive: true); } catch { }
            throw new GrabException(o.LargeImagesOnly ? "No pictures big enough on this page" : "None of its pictures could be downloaded");
        }
        st.File = dir;
        st.Files = saved;
        report(st);
        return dir;
    }

    /// <summary>Microsoft Edge (every Windows 10 and 11 has it) or Chrome: they draw a page as it looks.</summary>
    static string? Browser()
    {
        foreach (var root in new[] { Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData) })
            foreach (var rel in new[] { @"Microsoft\Edge\Application\msedge.exe", @"Google\Chrome\Application\chrome.exe" })
                if (root.Length > 0 && File.Exists(Path.Combine(root, rel))) return Path.Combine(root, rel);
        return null;
    }

    /// <summary>The page itself: drawn by the browser out of sight (scripts run, as you'd see it), saved as a PDF or an HTML file.</summary>
    static async Task<string> PageAsync(Uri page, Options o, State st, Action<State> report, CancellationToken ct)
    {
        st.Stage = "page";
        report(st);
        string? html = await HtmlAsync(page, ct);
        string title = TitleOf(html, page);
        bool pdf = o.PageFormat != "html";
        string path = Free(o.Folder, Safe(title) + (pdf ? ".pdf" : ".html"));
        st.Title = Path.GetFileName(path);
        report(st);
        string? browser = Browser();
        if (browser == null)
        {
            if (pdf) throw new GrabException("Saving a page as PDF needs Microsoft Edge or Chrome");
            if (html == null) throw new GrabException("This page couldn't be read");
            File.WriteAllText(path, WithBase(html, page), Encoding.UTF8);
        }
        else
        {
            string profile = Path.Combine(Path.GetTempPath(), "pixo-page-" + Guid.NewGuid().ToString("N"));
            var psi = new ProcessStartInfo(browser) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, StandardOutputEncoding = Encoding.UTF8 };
            foreach (var a in new[] { "--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--hide-scrollbars", "--user-data-dir=" + profile, "--virtual-time-budget=8000" })
                psi.ArgumentList.Add(a);
            if (pdf) { psi.ArgumentList.Add("--no-pdf-header-footer"); psi.ArgumentList.Add("--print-to-pdf=" + path); }
            else psi.ArgumentList.Add("--dump-dom");
            psi.ArgumentList.Add(page.AbsoluteUri);
            try
            {
                using var p = Process.Start(psi)!;
                var dom = p.StandardOutput.ReadToEndAsync(ct);
                _ = p.StandardError.ReadToEndAsync(ct);
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
                timeout.CancelAfter(TimeSpan.FromSeconds(90));
                try { await p.WaitForExitAsync(timeout.Token); }
                catch (OperationCanceledException) { try { p.Kill(entireProcessTree: true); } catch { } ct.ThrowIfCancellationRequested(); throw new GrabException("The page took too long to draw"); }
                if (!pdf)
                {
                    string drawn = await dom;
                    if (drawn.Trim().Length == 0) drawn = html ?? throw new GrabException("This page couldn't be read");
                    File.WriteAllText(path, WithBase(drawn, page), Encoding.UTF8);
                }
            }
            finally { try { Directory.Delete(profile, recursive: true); } catch { } }
            if (!File.Exists(path) || new FileInfo(path).Length == 0) throw new GrabException("The page couldn't be saved");
        }
        st.Stage = "";
        st.File = path;
        st.Files = 1;
        st.Done = st.Total = new FileInfo(path).Length;
        report(st);
        return path;
    }

    /// <summary>A saved page keeps its pictures and links: a &lt;base&gt; pointing at where it came from.</summary>
    static string WithBase(string html, Uri page)
    {
        if (Regex.IsMatch(html, @"<base\s", RegexOptions.IgnoreCase)) return html;
        string tag = $"<base href=\"{System.Net.WebUtility.HtmlEncode(page.AbsoluteUri)}\">";
        var m = Regex.Match(html, @"<head[^>]*>", RegexOptions.IgnoreCase);
        return m.Success ? html.Insert(m.Index + m.Length, tag) : tag + html;
    }

    // ───────────── videos and music: yt-dlp ─────────────

    static async Task<string> MediaAsync(string url, Options o, State st, Action<State> report, CancellationToken ct)
    {
        if (!Ready) throw new GrabException("The download tools are missing from Pixo's folder: install Pixo again");
        var args = new List<string>
        {
            "--ignore-config", "--no-colors", "--newline", "--encoding", "utf-8", "--no-mtime", "--windows-filenames",
            "--retries", "5", "--fragment-retries", "5", "--concurrent-fragments", "8", "--http-chunk-size", "10M", "--throttled-rate", "100K",
            "--ffmpeg-location", Ffmpeg, "-P", o.Folder, "-o", "%(title).120B [%(id)s].%(ext)s",
            "--progress-template", "download:PIXO|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s",
            "--print", "before_dl:PIXOTITLE|%(title)s", "--print", "before_dl:PIXOINFO|%(thumbnail)s|%(duration)s|%(height)s|%(width)s", "--print", "after_move:PIXOFILE|%(filepath)s", "--no-simulate", "--progress", "--no-quiet", "--embed-metadata",
        };
        // a playlist link: only its one video, or the whole list if chosen in Settings (one that can't be had doesn't stop the rest)
        if (o.Playlist) args.AddRange(new[] { "--yes-playlist", "--ignore-errors" });
        else args.Add("--no-playlist");
        if (File.Exists(Qjs)) { args.Add("--js-runtimes"); args.Add("quickjs:" + Qjs); }
        if (o.Audio)
        {
            args.AddRange(new[] { "-f", "ba/b", "-x", "--audio-format", o.AudioFormat == "m4a" ? "m4a" : "mp3", "--audio-quality", "0", "--embed-thumbnail" });
        }
        else
        {
            // the sharpest picture asked for, in H.264 with AAC sound when there's a choice (it plays everywhere), in an MP4
            string res = o.Quality is "best" or "" ? "res" : "res:" + o.Quality;
            args.AddRange(new[] { "-S", $"{res},fps,vcodec:h264,acodec:aac", "--merge-output-format", "mp4" });
        }
        args.Add(url);

        var psi = new ProcessStartInfo(YtDlp)
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, RedirectStandardInput = true,
            StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8, WorkingDirectory = o.Folder,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);
        psi.Environment["PYTHONIOENCODING"] = "utf-8";
        string lastError = "", lastFile = "";
        void Line(string l)
        {
            if (l.StartsWith("PIXO|"))
            {
                var p = l.Split('|');
                long L(string s) => long.TryParse(s, out var v) ? v : double.TryParse(s, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var d) ? (long)d : -1;
                double D(string s) => double.TryParse(s, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var d) ? d : -1;
                if (p.Length >= 6)
                {
                    st.Done = L(p[1]);
                    st.Total = L(p[2]) > 0 ? L(p[2]) : L(p[3]);
                    st.Speed = D(p[4]);
                    st.Eta = D(p[5]);
                    report(st);
                }
                return;
            }
            if (l.StartsWith("PIXOTITLE|")) { st.Title = CleanTitle(l[10..]); report(st); return; }
            if (l.StartsWith("PIXOINFO|"))
            {
                var p = l.Split('|');
                if (p.Length >= 4)
                {
                    if (p[1].StartsWith("http")) st.ThumbUrl = p[1];
                    if (double.TryParse(p[2], System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var d)) st.Duration = d;
                    // (a video's sharpness is its shorter side: a phone's 1080 × 1920 is "1080p")
                    if (int.TryParse(p[3], out var h)) st.Height = p.Length >= 5 && int.TryParse(p[4], out var w) && w > 0 ? Math.Min(h, w) : h;
                    report(st);
                }
                return;
            }
            if (l.StartsWith("PIXOFILE|")) { lastFile = l[9..].Trim(); st.File = lastFile; st.Files++; report(st); return; }
            if (l.StartsWith("[Merger]") || l.StartsWith("[VideoConvertor]") || l.StartsWith("[FixupM3u8]")) { st.Stage = "join"; st.Done = st.Total; report(st); }
            else if (l.StartsWith("[ExtractAudio]")) { st.Stage = "audio"; st.Done = st.Total; report(st); }
            else if (l.StartsWith("ERROR:")) lastError = l[6..].Trim();
        }
        using var proc = new Process { StartInfo = psi, EnableRaisingEvents = true };
        proc.OutputDataReceived += (_, e) => { if (e.Data != null) Line(e.Data); };
        proc.ErrorDataReceived += (_, e) => { if (e.Data != null) Line(e.Data); };
        proc.Start();
        proc.StandardInput.Close();
        proc.BeginOutputReadLine();
        proc.BeginErrorReadLine();
        using (ct.Register(() => { try { if (!proc.HasExited) proc.Kill(entireProcessTree: true); } catch { } }))
        {
            await proc.WaitForExitAsync(CancellationToken.None);
            proc.WaitForExit();
        }
        ct.ThrowIfCancellationRequested();
        if (proc.ExitCode != 0 && !(o.Playlist && lastFile.Length > 0) || lastFile.Length == 0) // (a list with some saved: done)
        {
            bool noMedia = lastError.Contains("Unsupported URL", StringComparison.OrdinalIgnoreCase) || lastError.Contains("No video", StringComparison.OrdinalIgnoreCase)
                           || lastError.Contains("no media", StringComparison.OrdinalIgnoreCase) || lastError.Contains("There's no video", StringComparison.OrdinalIgnoreCase);
            throw new GrabException(Friendly(lastError), noMedia);
        }
        return Tidy(lastFile, st, report);
    }

    /// <summary>
    /// A title as a person would write it: without a social site's counts in front ("262K views · 1.1K reactions | "),
    /// the hashtags trailing at its end, or "Video by " stand-ins left as they are.
    /// </summary>
    public static string CleanTitle(string title)
    {
        string t = title.Trim();
        var counts = Regex.Match(t, @"^[^|]*\b(views?|reactions?|likes?|comments?|shares?)\b[^|]*\|\s*(.+)$", RegexOptions.IgnoreCase);
        if (counts.Success && counts.Groups[2].Value.Trim().Length > 0) t = counts.Groups[2].Value.Trim();
        t = Regex.Replace(t, @"(\s+#[\p{L}\p{N}_]+)+\s*$", "").Trim();
        t = Regex.Replace(t, @"\s{2,}", " ");
        return t.Length > 0 ? t : title.Trim();
    }

    /// <summary>The downloaded file under its clean title (a number added if that name is taken); the path it ends up at.</summary>
    static string Tidy(string path, State st, Action<State> report)
    {
        try
        {
            if (!File.Exists(path) || st.Title.Length == 0) return path;
            string dir = Path.GetDirectoryName(path)!, ext = Path.GetExtension(path);
            string want = Safe(CleanTitle(st.Title)) + ext;
            if (string.Equals(want, Path.GetFileName(path), StringComparison.OrdinalIgnoreCase)) return path;
            string to = Free(dir, want);
            File.Move(path, to);
            st.File = to;
            report(st);
            return to;
        }
        catch (Exception ex) { AppLog.Write("grab: rename: " + ex.Message); return path; }
    }

    // ───────────── pictures of what was downloaded ─────────────

    static string ThumbDir => Path.Combine(Settings.Folder, "download-thumbs");

    /// <summary>
    /// A small picture for a download (160 px wide, cached): the site's own when it gave one, else a frame of the video,
    /// the song's cover, the picture itself or a page's first picture; ffmpeg reads them all. Null when there's none.
    /// </summary>
    public static async Task<string?> ThumbAsync(string result, string thumbUrl, CancellationToken ct)
    {
        string ff = Path.Combine(Ffmpeg, "ffmpeg.exe");
        if (!File.Exists(ff)) return null;
        Directory.CreateDirectory(ThumbDir);
        string key = Convert.ToHexString(System.Security.Cryptography.SHA1.HashData(Encoding.UTF8.GetBytes(thumbUrl.Length > 0 ? thumbUrl : result)))[..16]; // (the site's picture: the same one during and after)
        string outPath = Path.Combine(ThumbDir, key + ".jpg");
        if (File.Exists(outPath)) return outPath;
        string? src = null, temp = null;
        try
        {
            if (thumbUrl.StartsWith("http"))
            {
                temp = Path.Combine(Path.GetTempPath(), "pixo-thumb-" + key);
                await File.WriteAllBytesAsync(temp, await Http.GetByteArrayAsync(thumbUrl, ct), ct);
                src = temp;
            }
            else if (Directory.Exists(result))
                src = Directory.EnumerateFiles(result).FirstOrDefault();
            else if (File.Exists(result) && !result.EndsWith(".pdf", StringComparison.OrdinalIgnoreCase) && !result.EndsWith(".html", StringComparison.OrdinalIgnoreCase))
                src = result;
            if (src == null) return null;
            string ext = Path.GetExtension(src).ToLowerInvariant();
            bool video = ext is ".mp4" or ".webm" or ".mkv" or ".mov" or ".avi" or ".m4v";
            var psi = new ProcessStartInfo(ff) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true, RedirectStandardOutput = true };
            foreach (var a in new[] { "-hide_banner", "-loglevel", "error", "-y" }) psi.ArgumentList.Add(a);
            if (video) { psi.ArgumentList.Add("-ss"); psi.ArgumentList.Add("1"); }
            psi.ArgumentList.Add("-i"); psi.ArgumentList.Add(src);
            foreach (var a in new[] { "-frames:v", "1", "-an", "-vf", "scale=160:-2", "-q:v", "4", outPath }) psi.ArgumentList.Add(a);
            using var p = Process.Start(psi)!;
            _ = p.StandardError.ReadToEndAsync(ct);
            _ = p.StandardOutput.ReadToEndAsync(ct);
            using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
            limit.CancelAfter(TimeSpan.FromSeconds(20));
            try { await p.WaitForExitAsync(limit.Token); } catch (OperationCanceledException) { try { p.Kill(true); } catch { } return null; }
            return File.Exists(outPath) && new FileInfo(outPath).Length > 0 ? outPath : null;
        }
        catch (Exception ex) when (ex is not OperationCanceledException) { AppLog.Write("grab: thumb: " + ex.Message); return null; }
        finally { if (temp != null) try { File.Delete(temp); } catch { } }
    }

    /// <summary>A video's or a song's length (s) and a video's height (px), read by ffprobe; -1 when unknown.</summary>
    public static async Task<(double Duration, int Height)> MediaInfoAsync(string file, CancellationToken ct)
    {
        string fp = Path.Combine(Ffmpeg, "ffprobe.exe");
        if (!File.Exists(fp) || !File.Exists(file)) return (-1, -1);
        try
        {
            var psi = new ProcessStartInfo(fp) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, StandardOutputEncoding = Encoding.UTF8 };
            foreach (var a in new[] { "-v", "error", "-select_streams", "v:0", "-show_entries", "format=duration:stream=height,width", "-of", "default=noprint_wrappers=1", file }) psi.ArgumentList.Add(a);
            using var p = Process.Start(psi)!;
            string text = await p.StandardOutput.ReadToEndAsync(ct);
            _ = p.StandardError.ReadToEndAsync(ct);
            await p.WaitForExitAsync(ct);
            double d = -1; int h = -1, w = -1;
            foreach (var line in text.Split('\n'))
            {
                var kv = line.Trim().Split('=', 2);
                if (kv.Length < 2) continue;
                if (kv[0] == "duration") double.TryParse(kv[1], System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out d);
                if (kv[0] == "height" && int.TryParse(kv[1], out var hh)) h = hh;
                if (kv[0] == "width" && int.TryParse(kv[1], out var ww)) w = ww;
            }
            return (d, w > 0 && h > 0 ? Math.Min(w, h) : h);
        }
        catch (Exception ex) when (ex is not OperationCanceledException) { return (-1, -1); }
    }

    /// <summary>yt-dlp's error, in a few plain words (without its "[site] id:" prefix).</summary>
    static string Friendly(string e)
    {
        if (e.Length == 0) return "The download didn't finish";
        e = Regex.Replace(e, @"^\[[^\]]+\]\s*[^:]{0,40}:\s*", "");
        if (e.Contains("Sign in to confirm", StringComparison.OrdinalIgnoreCase) || e.Contains("login required", StringComparison.OrdinalIgnoreCase) || e.Contains("log in", StringComparison.OrdinalIgnoreCase))
            return "This one needs you to be signed in on the site";
        if (e.Contains("Private", StringComparison.OrdinalIgnoreCase)) return "This one is private";
        if (e.Contains("not available in your country", StringComparison.OrdinalIgnoreCase) || e.Contains("geo", StringComparison.OrdinalIgnoreCase)) return "This one isn't available in your country";
        if (e.Contains("DRM", StringComparison.OrdinalIgnoreCase)) return "This one is protected (DRM) and can't be saved";
        if (e.Contains("Unable to download", StringComparison.OrdinalIgnoreCase) && e.Contains("HTTP Error", StringComparison.OrdinalIgnoreCase)) return "The site refused the download · try again later";
        return e.Length > 140 ? e[..140] + "…" : e;
    }
}
