using System.Globalization;
using System.IO;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>
/// The Music page's lyrics, from LRCLIB (lrclib.net, an open community database: no account, no key). Only the
/// song's name, artist, album and length are sent, and only when the page shows a song and "Look up lyrics online" is
/// on. Each answer is kept on this PC (Pixo\lyrics), so a song is asked for once, offline after; a song with none
/// found is asked again a day later. Timed lyrics ([mm:ss.xx] lines) are preferred; plain text otherwise.
/// Your sync nudge for a song (earlier / later) is kept with it.
/// </summary>
public static class LyricsService
{
    public sealed record Line(TimeSpan At, string Text);
    public sealed record Lyrics(List<Line>? Synced, string? Plain, bool Instrumental)
    {
        public bool Any => Synced is { Count: > 0 } || !string.IsNullOrWhiteSpace(Plain) || Instrumental;
    }

    static readonly HttpClient Http = MakeClient();
    static HttpClient MakeClient()
    {
        var h = new HttpClient { Timeout = TimeSpan.FromSeconds(9) };
        h.DefaultRequestHeaders.UserAgent.ParseAdd("Pixo/6 (+https://github.com/Prism99-collab/Pixo)"); // (LRCLIB asks apps to name themselves)
        return h;
    }
    static string Folder => Path.Combine(Settings.Folder, "lyrics");
    static readonly Dictionary<string, Lyrics?> Memory = new();
    static readonly object Gate = new();

    sealed class Kept
    {
        public string? Synced { get; set; }
        public string? Plain { get; set; }
        public bool Instrumental { get; set; }
        public bool None { get; set; }
        public DateTime At { get; set; }
        public int OffsetMs { get; set; }
    }

    /// <summary>The song's key: its cleaned names and its length to the second's ten (a remaster or a live take differs).</summary>
    public static string Key(string title, string artist, TimeSpan length) =>
        $"{Clean(artist, artist: true).ToLowerInvariant()}|{Clean(title).ToLowerInvariant()}|{(int)Math.Round(length.TotalSeconds / 10)}";

    /// <summary>The lyrics: from memory, from this PC, else asked online (when allowed). Null: none found (or offline).</summary>
    public static async Task<Lyrics?> GetAsync(string title, string artist, string album, TimeSpan length, bool online, CancellationToken ct)
    {
        if (string.IsNullOrWhiteSpace(title)) return null;
        string key = Key(title, artist, length);
        lock (Gate) if (Memory.TryGetValue(key, out var mem)) return mem;
        var kept = await Task.Run(() => Read(key), ct).ConfigureAwait(false);
        if (kept != null && (!kept.None || (DateTime.UtcNow - kept.At).TotalHours < 24 || !online))
        {
            var fromDisk = kept.None ? null : new Lyrics(kept.Synced is { } sy ? Parse(sy) : null, kept.Plain, kept.Instrumental);
            lock (Gate) Memory[key] = fromDisk;
            return fromDisk;
        }
        if (!online) return null;
        Lyrics? found = null;
        bool answered = false;
        try { (found, answered) = await AskAsync(Clean(title), Clean(artist, artist: true), album, length, ct).ConfigureAwait(false); }
        catch (OperationCanceledException) { throw; }
        catch (Exception ex) { AppLog.Write("lyrics: " + ex.GetType().Name); }
        if (!answered) return null; // (offline, or the site didn't answer: asked again next time)
        var raw = found?.Synced is { Count: > 0 } ? found.Synced.Select(l => $"[{(int)l.At.TotalMinutes:00}:{l.At.Seconds:00}.{l.At.Milliseconds / 10:00}]{l.Text}") : null;
        Write(key, new Kept
        {
            Synced = raw == null ? null : string.Join("\n", raw), Plain = found?.Plain, Instrumental = found?.Instrumental == true,
            None = found == null || !found.Any, At = DateTime.UtcNow, OffsetMs = kept?.OffsetMs ?? 0,
        });
        var result = found is { Any: true } ? found : null;
        lock (Gate) Memory[key] = result;
        return result;
    }

    static async Task<(Lyrics? Found, bool Answered)> AskAsync(string title, string artist, string album, TimeSpan length, CancellationToken ct)
    {
        string q(string s) => Uri.EscapeDataString(s);
        int secs = (int)Math.Round(length.TotalSeconds);
        // the exact song first (its length within a couple of seconds), then a search that takes the closest length
        string url = $"https://lrclib.net/api/get?track_name={q(title)}&artist_name={q(artist)}" + (album.Length > 0 ? $"&album_name={q(album)}" : "") + (secs > 0 ? $"&duration={secs}" : "");
        using (var r = await Http.GetAsync(url, ct).ConfigureAwait(false))
        {
            if (r.IsSuccessStatusCode && JsonNode.Parse(await r.Content.ReadAsStringAsync(ct).ConfigureAwait(false)) is JsonObject o) return (FromJson(o), true);
            if ((int)r.StatusCode != 404) return (null, false);
        }
        using var s = await Http.GetAsync($"https://lrclib.net/api/search?track_name={q(title)}&artist_name={q(artist)}", ct).ConfigureAwait(false);
        if (!s.IsSuccessStatusCode) return (null, false);
        if (JsonNode.Parse(await s.Content.ReadAsStringAsync(ct).ConfigureAwait(false)) is not JsonArray list) return (null, true);
        return (Best(list, length), true);
    }

    /// <summary>From search results: timed ones first, the length closest to the song's (a crossfading player reports a song up to ~14 s short).</summary>
    public static Lyrics? Best(JsonArray list, TimeSpan length)
    {
        double want = length.TotalSeconds;
        var pick = list.OfType<JsonObject>()
            .Select(o => (O: o, Dur: (double?)o["duration"] ?? 0, Timed: !string.IsNullOrWhiteSpace((string?)o["syncedLyrics"])))
            .Where(x => want <= 0 || x.Dur <= 0 || (x.Dur - want >= -5 && x.Dur - want <= 14))
            .OrderByDescending(x => x.Timed).ThenBy(x => want <= 0 ? 0 : Math.Abs(x.Dur - want))
            .FirstOrDefault();
        return pick.O == null ? null : FromJson(pick.O);
    }

    static Lyrics FromJson(JsonObject o)
    {
        string? synced = (string?)o["syncedLyrics"], plain = (string?)o["plainLyrics"];
        bool instrumental = (bool?)o["instrumental"] ?? false;
        return new Lyrics(string.IsNullOrWhiteSpace(synced) ? null : Parse(synced), string.IsNullOrWhiteSpace(plain) ? null : plain.Trim(), instrumental);
    }

    static readonly Regex Stamp = new(@"\[(\d{1,3}):(\d{1,2})(?:[.:](\d{1,3}))?\]", RegexOptions.Compiled);
    static readonly Regex Offset = new(@"^\[offset:\s*([+-]?\d+)\s*\]", RegexOptions.Compiled | RegexOptions.IgnoreCase | RegexOptions.Multiline);

    /// <summary>LRC lines ("[01:02.34]words", several stamps on one line, an [offset:ms] tag) into timed lines, in order.</summary>
    public static List<Line> Parse(string lrc)
    {
        var lines = new List<Line>();
        int shift = Offset.Match(lrc) is { Success: true } m && int.TryParse(m.Groups[1].Value, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out int ms) ? ms : 0;
        foreach (var raw in lrc.Replace("\r", "").Split('\n'))
        {
            var stamps = Stamp.Matches(raw);
            if (stamps.Count == 0) continue;
            string text = Stamp.Replace(raw, "").Trim();
            foreach (Match st in stamps)
            {
                int min = int.Parse(st.Groups[1].Value, CultureInfo.InvariantCulture), sec = int.Parse(st.Groups[2].Value, CultureInfo.InvariantCulture);
                string f = st.Groups[3].Success ? st.Groups[3].Value : "0";
                int frac = int.Parse(f, CultureInfo.InvariantCulture) * (f.Length == 1 ? 100 : f.Length == 2 ? 10 : 1);
                var at = TimeSpan.FromMilliseconds(min * 60_000 + sec * 1000 + frac - shift);
                lines.Add(new Line(at < TimeSpan.Zero ? TimeSpan.Zero : at, text));
            }
        }
        lines.Sort((a, b) => a.At.CompareTo(b.At));
        return lines;
    }

    static readonly Regex Noise = new(
        @"\s*[\(\[](?:official|lyric|lyrics|audio|video|visualizer|hd|4k|explicit|clean|live|remaster|mono|stereo|radio edit|feat\.?|ft\.?|with )[^\)\]]*[\)\]]" +
        @"|\s+-\s+(?:\d{4}\s+)?remaster(?:ed)?(?:\s+\d{4})?.*$|\s+-\s+(?:single|radio) (?:version|edit).*$",
        RegexOptions.Compiled | RegexOptions.IgnoreCase);

    /// <summary>A name as a lyrics site knows it: no "(Official Video)", "- Remastered 2011", "(feat. …)", no "VEVO" or " - Topic".</summary>
    public static string Clean(string s, bool artist = false)
    {
        s = Noise.Replace(s ?? "", "").Trim();
        if (artist)
        {
            s = Regex.Replace(s, @"\s*(?:VEVO|\s-\s*Topic|Official)$", "", RegexOptions.IgnoreCase).Trim();
            int comma = s.IndexOfAny(new[] { ',', '&' });
            if (comma > 0) s = s[..comma].Trim(); // the first artist is how the site lists it
        }
        return s;
    }

    // ───────────── the sync nudge, per song ─────────────

    public static int OffsetMs(string key) => Read(key)?.OffsetMs ?? 0;

    public static void SetOffset(string key, int ms)
    {
        var k = Read(key) ?? new Kept { None = true, At = DateTime.MinValue };
        k.OffsetMs = Math.Clamp(ms, -10_000, 10_000);
        Write(key, k);
    }

    static string PathOf(string key) => Path.Combine(Folder, Convert.ToHexString(SHA1.HashData(Encoding.UTF8.GetBytes(key)))[..20] + ".json");

    static Kept? Read(string key)
    {
        try { var p = PathOf(key); return File.Exists(p) ? JsonSerializer.Deserialize<Kept>(File.ReadAllText(p)) : null; }
        catch { return null; }
    }

    static void Write(string key, Kept k)
    {
        try
        {
            Directory.CreateDirectory(Folder);
            WeatherService.SafeWrite(PathOf(key), JsonSerializer.Serialize(k));
        }
        catch (Exception ex) { AppLog.Write("lyrics: not kept: " + ex.Message); }
    }

    /// <summary>The line playing at this moment (-1: before the first).</summary>
    public static int LineAt(List<Line> lines, TimeSpan at)
    {
        int lo = 0, hi = lines.Count - 1, found = -1;
        while (lo <= hi)
        {
            int mid = (lo + hi) / 2;
            if (lines[mid].At <= at) { found = mid; lo = mid + 1; }
            else hi = mid - 1;
        }
        return found;
    }

    /// <summary>Forgets every song's words kept on this PC (and the sync nudges with them).</summary>
    public static void ClearKept()
    {
        lock (Gate) Memory.Clear();
        try { if (Directory.Exists(Folder)) Directory.Delete(Folder, recursive: true); } catch { }
    }
}
