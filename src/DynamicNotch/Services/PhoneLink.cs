using System.Collections.Concurrent;
using System.IO;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace DynamicNotch.Services;

/// <summary>
/// The Phone page's link: a tiny web server on this PC, reachable only from the same Wi-Fi, at an address with a secret
/// code in it (the QR code). The phone's browser opens it and sends photos, files, text or a link; it also lists what
/// the PC shares back. Nothing leaves the local network, no account, nothing to install on the phone.
///  • only private addresses (192.168.x, 10.x, 172.16–31.x, link-local) are answered, and only with the code;
///  • files stream straight to disk (any size), under a safe name that never overwrites another file;
///  • it stops when you turn it off, or after a quiet while if you chose so.
/// </summary>
public sealed class PhoneLink
{
    public sealed record Shared(string Id, string Name, string? Path, string? Text, long Size, DateTime At, DateTime Made = default);

    public string Token { get; private set; } = "";
    public int Port { get; private set; }
    public bool Running => _listener != null;
    public string? Address => LanAddress() is { } ip ? $"http://{ip}:{Port}/{Token}" : null;
    public DateTime LastActivity { get; private set; } = DateTime.UtcNow;

    /// <summary>A file has begun to arrive (its id, name, size), moved on (id, bytes), arrived (id, path) or failed (id, why).</summary>
    public event Action<string, string, long>? FileStarted;
    public event Action<string, long>? FileProgress;
    public event Action<string, string>? FileDone;
    public event Action<string, string>? FileFailed;
    public event Action<string>? TextArrived;
    /// <summary>A phone opened the page (its browser's own words, roughly "iPhone" / "Android").</summary>
    public event Action<string>? PhoneSeen;
    /// <summary>A shared file on its way to the phone (id, bytes sent, size), and wholly there (id).</summary>
    public event Action<string, long, long>? SharedProgress;
    public event Action<string>? SharedDone;
    public event Action<string>? SharedInterrupted;

    public Func<string> Folder = () => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
    public Func<string> PageHtml = () => "";
    /// <summary>Pixo's logo for the phone's page (and its home-screen icon).</summary>
    public Func<byte[]?> Logo = () => null;

    readonly ConcurrentDictionary<string, Shared> _shared = new();
    public IReadOnlyCollection<Shared> SharedItems => _shared.Values.OrderByDescending(s => s.At).ToList();

    TcpListener? _listener;
    CancellationTokenSource? _cts;

    public void Start(string token, int preferredPort)
    {
        if (_listener != null) return;
        Token = token;
        _cts = new CancellationTokenSource();
        foreach (int p in new[] { preferredPort, 48654, 48655, 48656, 51870, 0 })
        {
            try
            {
                var l = new TcpListener(IPAddress.Any, p);
                l.Start();
                _listener = l;
                Port = ((IPEndPoint)l.LocalEndpoint).Port;
                break;
            }
            catch (SocketException) { }
        }
        if (_listener == null) throw new InvalidOperationException("no free port");
        LastActivity = DateTime.UtcNow;
        var ct = _cts.Token;
        var listener = _listener;
        _ = Task.Run(async () =>
        {
            while (!ct.IsCancellationRequested)
            {
                TcpClient c;
                try { c = await listener.AcceptTcpClientAsync(ct); }
                catch { break; }
                _ = Task.Run(() => Serve(c, ct));
            }
        });
        AppLog.Write($"phone link: on, port {Port}");
    }

    public void Stop()
    {
        try { _cts?.Cancel(); } catch { }
        try { _listener?.Stop(); } catch { }
        _listener = null;
        foreach (var id in _fresh.Keys) Forget(id);
        AppLog.Write("phone link: off");
    }

    /// <summary>A fresh secret for the address: 64 random bits (short, so the code's squares are big and quick to scan).</summary>
    public static string NewToken() => Convert.ToHexString(RandomNumberGenerator.GetBytes(8)).ToLowerInvariant();

    /// <summary>Text from the phone that is one web address (http or https, nothing around it), safe to open; else null.</summary>
    // (what the phone sends is opened by the shell: never a file, a program or another kind of link)
    public static string? WebLink(string text)
    {
        string t = text.Trim();
        if (t.Length == 0 || t.Length > 2048 || t.Any(char.IsWhiteSpace)) return null;
        return Uri.TryCreate(t, UriKind.Absolute, out var u) && (u.Scheme == Uri.UriSchemeHttp || u.Scheme == Uri.UriSchemeHttps) && u.Host.Length > 0 ? u.AbsoluteUri : null;
    }

    static readonly System.Text.RegularExpressions.Regex Guidish = new(@"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$|^(image|img|photo|video|file)$", System.Text.RegularExpressions.RegexOptions.IgnoreCase);

    /// <summary>
    /// A phone's made-up name ("47920045-540E-….jpg", "image.jpg": what an iPhone gives a photo from its library) becomes
    /// "Photo 2026-12-01 20.49.12.jpg", from when it was taken (or now); a real name stays as it is.
    /// </summary>
    public static string NiceName(string safeName, long takenMs)
    {
        string stem = Path.GetFileNameWithoutExtension(safeName), ext = Path.GetExtension(safeName);
        if (!Guidish.IsMatch(stem)) return safeName;
        var when = takenMs > 0 ? DateTimeOffset.FromUnixTimeMilliseconds(takenMs).LocalDateTime : DateTime.Now;
        bool video = ext.ToLowerInvariant() is ".mov" or ".mp4" or ".m4v" or ".3gp" or ".webm";
        return $"{(video ? "Video" : "Photo")} {when:yyyy-MM-dd HH.mm.ss}{ext.ToLowerInvariant()}";
    }

    // ───────────── what the PC shares with the phone ─────────────

    public Shared ShareFile(string path)
    {
        var fi = new FileInfo(path);
        // (when it was made: the phone's Photos files a picture or a video by that day, so the page can say where to look)
        var s = new Shared(NewToken()[..10], fi.Name, path, null, fi.Exists ? fi.Length : 0, DateTime.Now, fi.Exists ? fi.LastWriteTime : default);
        _shared[s.Id] = s;
        _ = Fresh(s, CancellationToken.None); // (its dated-now copy, ready before the phone asks)
        return s;
    }

    public Shared ShareText(string text)
    {
        var s = new Shared(NewToken()[..10], text.Length > 60 ? text[..60] + "…" : text, null, text, Encoding.UTF8.GetByteCount(text), DateTime.Now);
        _shared[s.Id] = s;
        return s;
    }

    public void Unshare(string id) { _shared.TryRemove(id, out _); Forget(id); }
    public void UnshareAll() { foreach (var id in _shared.Keys) Forget(id); _shared.Clear(); }

    // ───────────── sent as new: a photo or a video dated the moment it reaches the phone ─────────────

    static readonly string FreshDir = Path.Combine(Path.GetTempPath(), "pixo-phone");
    readonly ConcurrentDictionary<string, (string Path, DateTime Day)> _fresh = new();
    readonly ConcurrentDictionary<string, SemaphoreSlim> _freshGate = new();

    void Forget(string id)
    {
        if (_fresh.TryRemove(id, out var f)) try { File.Delete(f.Path); } catch { }
    }

    static bool IsVideo(string path) => Path.GetExtension(path).ToLowerInvariant() is ".mp4" or ".mov" or ".m4v";
    static bool IsPhoto(string path) => Path.GetExtension(path).ToLowerInvariant() is ".jpg" or ".jpeg" or ".heic" or ".heif" or ".tif" or ".tiff";

    /// <summary>
    /// What to send for a shared file: a photo or a video as a copy whose own stored date is now (the phone's Photos files
    /// it by that date: so it lands with what's new, not back in the day it was made). Nothing is re-encoded: the video is
    /// copied stream for stream with a new date, the photo has its date fields rewritten in place. The original isn't
    /// touched; anything else goes as it is (it gets the day it's downloaded anyway).
    /// </summary>
    public async Task<string> Fresh(Shared item, CancellationToken ct)
    {
        if (item.Path is not { } src || !(IsVideo(src) || IsPhoto(src))) return item.Path!;
        var gate = _freshGate.GetOrAdd(item.Id, _ => new SemaphoreSlim(1, 1));
        await gate.WaitAsync(ct);
        try
        {
            if (_fresh.TryGetValue(item.Id, out var made) && made.Day == DateTime.Today && File.Exists(made.Path)) return made.Path;
            Directory.CreateDirectory(FreshDir);
            string dst = Path.Combine(FreshDir, item.Id + Path.GetExtension(src).ToLowerInvariant());
            bool ok = IsVideo(src) ? await FreshVideo(src, dst, DateTime.UtcNow, ct) : await Task.Run(() => FreshPhoto(src, dst, DateTime.Now), ct);
            if (!ok) return src;
            if (_fresh.TryGetValue(item.Id, out var old) && old.Path != dst) try { File.Delete(old.Path); } catch { }
            _fresh[item.Id] = (dst, DateTime.Today);
            return dst;
        }
        catch (Exception ex) when (ex is not OperationCanceledException) { AppLog.Write("phone link: fresh: " + ex.Message); return src; }
        finally { gate.Release(); }
    }

    /// <summary>The video, stream for stream (no quality lost, a second or two), its stored dates all set to now.</summary>
    static async Task<bool> FreshVideo(string src, string dst, DateTime nowUtc, CancellationToken ct)
    {
        string ff = Path.Combine(AppContext.BaseDirectory, "Tools", "Downloads", "ffmpeg", "ffmpeg.exe");
        if (!File.Exists(ff)) return false;
        string when = nowUtc.ToString("yyyy-MM-ddTHH:mm:ss.000000Z");
        var psi = new System.Diagnostics.ProcessStartInfo(ff) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true, RedirectStandardOutput = true };
        foreach (var a in new[] { "-hide_banner", "-loglevel", "error", "-y", "-i", src, "-map", "0:v", "-map", "0:a?", "-c", "copy", "-map_metadata", "-1",
            "-metadata", "creation_time=" + when, "-metadata:s", "creation_time=" + when, "-movflags", "+faststart", dst }) psi.ArgumentList.Add(a);
        using var p = System.Diagnostics.Process.Start(psi)!;
        var err = p.StandardError.ReadToEndAsync(ct);
        _ = p.StandardOutput.ReadToEndAsync(ct);
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
        limit.CancelAfter(TimeSpan.FromMinutes(3));
        try { await p.WaitForExitAsync(limit.Token); }
        catch (OperationCanceledException) { try { p.Kill(true); } catch { } try { File.Delete(dst); } catch { } throw; }
        if (p.ExitCode != 0 || !File.Exists(dst) || new FileInfo(dst).Length == 0) { AppLog.Write("phone link: video date: " + (await err).Trim()); try { File.Delete(dst); } catch { } return false; }
        return true;
    }

    static bool FreshPhoto(string src, string dst, DateTime now)
    {
        var data = File.ReadAllBytes(src);
        File.WriteAllBytes(dst, FreshExif(data, now));
        File.SetLastWriteTime(dst, now);
        return true;
    }

    /// <summary>
    /// A photo's stored dates ("2024:05:01 10:20:30", the camera's capture time and its kin, in its first megabyte where
    /// they live) rewritten to now, in place: the same length, nothing else moved, the picture untouched.
    /// </summary>
    public static byte[] FreshExif(byte[] data, DateTime now)
    {
        var stamp = Encoding.ASCII.GetBytes(now.ToString("yyyy:MM:dd HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture));
        int end = Math.Min(data.Length, 1 << 20) - 20;
        for (int i = 0; i <= end; i++)
        {
            // dddd:dd:dd dd:dd:dd followed by a NUL (how EXIF writes a date)
            if (data[i + 19] != 0 || data[i + 4] != ':' || data[i + 7] != ':' || data[i + 10] != ' ' || data[i + 13] != ':' || data[i + 16] != ':') continue;
            bool digits = true;
            foreach (int k in new[] { 0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18 }) digits &= data[i + k] is >= (byte)'0' and <= (byte)'9';
            if (!digits) continue;
            Array.Copy(stamp, 0, data, i, 19);
            i += 19;
        }
        return data;
    }

    // ───────────── the rules ─────────────

    /// <summary>The same network only: private and link-local addresses, and this PC itself.</summary>
    public static bool IsLan(IPAddress ip)
    {
        if (ip.IsIPv4MappedToIPv6) ip = ip.MapToIPv4();
        if (IPAddress.IsLoopback(ip)) return true;
        if (ip.AddressFamily == AddressFamily.InterNetworkV6) return ip.IsIPv6LinkLocal || ip.IsIPv6UniqueLocal || ip.IsIPv6SiteLocal;
        var b = ip.GetAddressBytes();
        return b[0] == 10 || (b[0] == 172 && b[1] >= 16 && b[1] <= 31) || (b[0] == 192 && b[1] == 168) || (b[0] == 169 && b[1] == 254);
    }

    /// <summary>A name that's safe to save under (no folders, no forbidden characters, never empty, not too long).</summary>
    public static string SafeName(string? name)
    {
        string n = Path.GetFileName((name ?? "").Replace('\\', '/').Split('/').Last()).Trim().Trim('.');
        foreach (char c in Path.GetInvalidFileNameChars()) n = n.Replace(c, '_');
        if (n.Length == 0) n = "From phone";
        string stem = Path.GetFileNameWithoutExtension(n) is { Length: > 0 } st ? st : "From phone";
        if (stem.ToUpperInvariant() is "CON" or "PRN" or "AUX" or "NUL" or "COM1" or "LPT1") stem = "_" + stem;
        string ext = Path.GetExtension(n);
        if (ext.Length > 12) ext = "";
        if (stem.Length > 120) stem = stem[..120];
        return stem + ext;
    }

    /// <summary>A free path for a name in a folder: "Photo.jpg", else "Photo (2).jpg"…</summary>
    public static string Free(string dir, string name)
    {
        string p = Path.Combine(dir, name);
        string stem = Path.GetFileNameWithoutExtension(name), ext = Path.GetExtension(name);
        for (int i = 2; File.Exists(p) || Directory.Exists(p) || File.Exists(p + ".part"); i++) p = Path.Combine(dir, $"{stem} ({i}){ext}");
        return p;
    }

    /// <summary>This PC's address on the local network (the adapter that has a way out), or null when it has none.</summary>
    public static string? LanAddress()
    {
        try
        {
            var best = NetworkInterface.GetAllNetworkInterfaces()
                .Where(n => n.OperationalStatus == OperationalStatus.Up && n.NetworkInterfaceType is not (NetworkInterfaceType.Loopback or NetworkInterfaceType.Tunnel)
                    && !n.Description.Contains("Virtual", StringComparison.OrdinalIgnoreCase) && !n.Description.Contains("Hyper-V", StringComparison.OrdinalIgnoreCase)
                    && !n.Description.Contains("VPN", StringComparison.OrdinalIgnoreCase))
                .Select(n => (n, p: n.GetIPProperties()))
                .Where(x => x.p.GatewayAddresses.Any(g => g.Address.AddressFamily == AddressFamily.InterNetwork && !g.Address.Equals(IPAddress.Any)))
                .OrderByDescending(x => x.n.NetworkInterfaceType == NetworkInterfaceType.Wireless80211)
                .SelectMany(x => x.p.UnicastAddresses.Select(u => u.Address))
                .FirstOrDefault(a => a.AddressFamily == AddressFamily.InterNetwork && IsLan(a) && !IPAddress.IsLoopback(a));
            return best?.ToString();
        }
        catch { return null; }
    }

    // ───────────── one request ─────────────

    async Task Serve(TcpClient client, CancellationToken ct)
    {
        using (client)
        {
            try
            {
                if (client.Client.RemoteEndPoint is not IPEndPoint remote || !IsLan(remote.Address)) return; // (not from the same network: no answer at all)
                client.ReceiveTimeout = client.SendTimeout = 30000;
                var net = client.GetStream();
                // the request line and headers (up to 16 KB)
                var head = new MemoryStream();
                var buf = new byte[16384];
                int end = -1, got;
                while (end < 0)
                {
                    got = await net.ReadAsync(buf.AsMemory(0, buf.Length), ct);
                    if (got <= 0) return;
                    head.Write(buf, 0, got);
                    end = IndexOf(head.GetBuffer(), (int)head.Length, "\r\n\r\n"u8);
                    if (head.Length > 16384 && end < 0) return;
                }
                var all = head.GetBuffer();
                string text = Encoding.ASCII.GetString(all, 0, end);
                var lines = text.Split("\r\n");
                var first = lines[0].Split(' ');
                if (first.Length < 2) return;
                string method = first[0], target = first[1];
                var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (var l in lines.Skip(1)) { int c = l.IndexOf(':'); if (c > 0) headers[l[..c].Trim()] = l[(c + 1)..].Trim(); }
                byte[] already = all[(end + 4)..(int)head.Length];

                string path = target.Split('?')[0];
                var query = ParseQuery(target.Contains('?') ? target[(target.IndexOf('?') + 1)..] : "");
                var parts = path.Trim('/').Split('/', StringSplitOptions.RemoveEmptyEntries);
                if (parts.Length == 0 || !CryptographicOperations.FixedTimeEquals(Encoding.ASCII.GetBytes(parts[0]), Encoding.ASCII.GetBytes(Token)))
                {
                    await Respond(net, 404, "text/plain", "Not here"u8.ToArray(), ct);
                    return;
                }
                LastActivity = DateTime.UtcNow;
                string action = parts.Length > 1 ? parts[1] : "";
                if (method == "GET" && action == "")
                {
                    PhoneSeen?.Invoke(headers.GetValueOrDefault("User-Agent", ""));
                    await Respond(net, 200, "text/html; charset=utf-8", Encoding.UTF8.GetBytes(PageHtml()), ct);
                }
                else if (method == "GET" && action == "logo.png" && Logo() is { } logo)
                {
                    await Respond(net, 200, "image/png", logo, ct);
                }
                else if (method == "GET" && action == "shared")
                {
                    var list = SharedItems.Select(s => new { id = s.Id, name = s.Name, size = s.Size, text = s.Text, file = s.Path != null });
                    await Respond(net, 200, "application/json", JsonSerializer.SerializeToUtf8Bytes(list), ct);
                }
                else if (method == "GET" && action == "f" && parts.Length > 2 && _shared.TryGetValue(parts[2], out var item) && item.Path is { } fp && File.Exists(fp))
                {
                    await SendFile(net, await Fresh(item, ct), item.Name, item.Id, ct); // (a photo or video: its copy dated now)
                }
                else if (method == "POST" && action == "up")
                {
                    long length = headers.TryGetValue("Content-Length", out var cl) && long.TryParse(cl, out var n) ? n : -1;
                    if (length < 0) { await Respond(net, 411, "text/plain", "Length needed"u8.ToArray(), ct); return; }
                    string name = NiceName(SafeName(query.GetValueOrDefault("n")), 0); // (named and dated by when it arrives)
                    await ReceiveFileAsync(net, already, name, length, ct);
                    // A lost acknowledgement cannot turn a committed file into a failed transfer.
                    await Respond(net, 200, "application/json", "{\"ok\":true}"u8.ToArray(), ct);
                }
                else if (method == "POST" && action == "text")
                {
                    if (!headers.TryGetValue("Content-Length", out var cl) || !long.TryParse(cl, out var length) || length < 0)
                    { await Respond(net, 411, "text/plain", "Length needed"u8.ToArray(), ct); return; }
                    if (length > MaxTextBytes)
                    { await Respond(net, 413, "text/plain", "Text too long"u8.ToArray(), ct); return; }
                    string said = await ReadTextAsync(net, already, (int)length, ct);
                    if (said.Length > 0) TextArrived?.Invoke(said);
                    await Respond(net, 200, "application/json", "{\"ok\":true}"u8.ToArray(), ct);
                }
                else await Respond(net, 404, "text/plain", "Not here"u8.ToArray(), ct);
            }
            catch (Exception ex) when (ex is not OperationCanceledException) { AppLog.Write("phone link: " + ex.GetType().Name + " " + ex.Message); }
            catch { }
        }
    }

    internal const int MaxTextBytes = 1_000_000;

    internal static async Task<string> ReadTextAsync(Stream input, byte[] initial, int length, CancellationToken ct)
    {
        if (length is < 0 or > MaxTextBytes) throw new InvalidDataException();
        var body = new byte[length];
        int copied = Math.Min(initial.Length, length);
        initial.AsSpan(0, copied).CopyTo(body);
        await input.ReadExactlyAsync(body.AsMemory(copied), ct);
        ct.ThrowIfCancellationRequested();
        return new UTF8Encoding(false, true).GetString(body).Trim();
    }

    internal async Task ReceiveFileAsync(Stream input, byte[] initial, string name, long length, CancellationToken ct)
    {
        string id = NewToken()[..10];
        FileStarted?.Invoke(id, name, length);
        string? owned = null;
        string final;
        try
        {
            string dir = Folder();
            Directory.CreateDirectory(dir);
            // Two clients can upload the same name together. Own a private staging
            // file and claim the final name atomically only after the full body arrives.
            string part = Path.Combine(dir, $".pixo-{Guid.NewGuid():N}.part");
            await using (var file = new FileStream(part, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1 << 16, useAsync: true))
            {
                owned = part;
                long written = Math.Min(initial.Length, length), lastTold = 0;
                await file.WriteAsync(initial.AsMemory(0, (int)written), ct);
                var chunk = new byte[1 << 16];
                while (written < length)
                {
                    int r = await input.ReadAsync(chunk.AsMemory(0, (int)Math.Min(chunk.Length, length - written)), ct);
                    if (r <= 0) throw new EndOfStreamException("The phone stopped sending");
                    await file.WriteAsync(chunk.AsMemory(0, r), ct);
                    written += r;
                    if (written - lastTold > Math.Max(256 * 1024, length / 100))
                    {
                        lastTold = written;
                        LastActivity = DateTime.UtcNow;
                        FileProgress?.Invoke(id, written);
                    }
                }
            }
            while (true)
            {
                ct.ThrowIfCancellationRequested();
                final = Free(dir, name);
                try { File.Move(part, final); break; }
                catch (IOException) when (File.Exists(final) || Directory.Exists(final)) { }
            }
        }
        catch (Exception ex)
        {
            if (owned != null) try { File.Delete(owned); } catch { }
            FileFailed?.Invoke(id, ex.Message);
            throw;
        }
        LastActivity = DateTime.UtcNow;
        FileDone?.Invoke(id, final);
    }

    static async Task Respond(NetworkStream net, int code, string type, byte[] body, CancellationToken ct)
    {
        string reason = code switch { 200 => "OK", 404 => "Not Found", 411 => "Length Required", _ => "Error" };
        var head = Encoding.ASCII.GetBytes($"HTTP/1.1 {code} {reason}\r\nContent-Type: {type}\r\nContent-Length: {body.Length}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n");
        await net.WriteAsync(head, ct);
        await net.WriteAsync(body, ct);
    }

    /// <summary>A file to the phone, telling how far it's got (and keeping the link awake while it goes).</summary>
    async Task SendFile(NetworkStream net, string path, string name, string id, CancellationToken ct)
    {
        var fi = new FileInfo(path);
        string ascii = new string(name.Select(c => c < 128 && c != '"' ? c : '_').ToArray());
        var head = Encoding.ASCII.GetBytes($"HTTP/1.1 200 OK\r\nContent-Type: {MimeOf(name)}\r\nContent-Length: {fi.Length}\r\nContent-Disposition: attachment; filename=\"{ascii}\"; filename*=UTF-8''{Uri.EscapeDataString(name)}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
        await net.WriteAsync(head, ct);
        await using var f = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite, 1 << 16, useAsync: true);
        var chunk = new byte[1 << 16];
        long sent = 0, told = 0;
        int r;
        SharedProgress?.Invoke(id, 0, fi.Length);
        try
        {
            while (sent < fi.Length)
            {
                int wanted = (int)Math.Min(chunk.Length, fi.Length - sent);
                r = await f.ReadAsync(chunk.AsMemory(0, wanted), ct);
                if (r == 0) throw new EndOfStreamException();
                await net.WriteAsync(chunk.AsMemory(0, r), ct);
                sent += r;
                if (sent - told > Math.Max(256 * 1024, fi.Length / 100)) { told = sent; LastActivity = DateTime.UtcNow; SharedProgress?.Invoke(id, sent, fi.Length); }
            }
            await net.FlushAsync(ct);
        }
        catch
        {
            SharedInterrupted?.Invoke(id);
            throw;
        }
        LastActivity = DateTime.UtcNow;
        SharedDone?.Invoke(id);
    }

    /// <summary>What a file is, by its name (so the phone offers "Save Video", "Save Image"…).</summary>
    public static string MimeOf(string name) => Path.GetExtension(name).ToLowerInvariant() switch
    {
        ".jpg" or ".jpeg" => "image/jpeg", ".png" => "image/png", ".gif" => "image/gif", ".webp" => "image/webp", ".heic" => "image/heic", ".bmp" => "image/bmp",
        ".mp4" or ".m4v" => "video/mp4", ".mov" => "video/quicktime", ".webm" => "video/webm", ".mkv" => "video/x-matroska",
        ".mp3" => "audio/mpeg", ".m4a" => "audio/mp4", ".wav" => "audio/wav", ".pdf" => "application/pdf", ".zip" => "application/zip", ".txt" => "text/plain",
        _ => "application/octet-stream",
    };

    static Dictionary<string, string> ParseQuery(string q)
    {
        var d = new Dictionary<string, string>();
        foreach (var kv in q.Split('&', StringSplitOptions.RemoveEmptyEntries))
        {
            int i = kv.IndexOf('=');
            string k = Uri.UnescapeDataString((i < 0 ? kv : kv[..i]).Replace('+', ' ')), v = i < 0 ? "" : Uri.UnescapeDataString(kv[(i + 1)..].Replace('+', ' '));
            d[k] = v;
        }
        return d;
    }

    static int IndexOf(byte[] hay, int len, ReadOnlySpan<byte> needle)
    {
        int i = hay.AsSpan(0, len).IndexOf(needle);
        return i;
    }
}
