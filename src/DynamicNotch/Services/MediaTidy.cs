using System.Collections.Concurrent;
using System.Net.Http;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace DynamicNotch.Services;

/// <summary>
/// What's playing, read the way a person would say it: a video's "Artist - Song (Official Video)" becomes the song by
/// the artist, a channel's "VEVO" / " - Topic" goes, a tab's " - YouTube" goes; a video thumbnail loses its black bars;
/// and a song that comes with no cover gets its album's, found by name (only when the name matches).
/// </summary>
public static class MediaTidy
{
    static readonly Regex Noise = new(
        @"\s*[\(\[](?:official|lyric|lyrics|audio|video|visuali[sz]er|music video|hd|hq|4k|mv|m/v)\b[^\)\]]*[\)\]]" +
        @"|\s*\|\s*(?:official|lyrics?|audio)\b.*$",
        RegexOptions.Compiled | RegexOptions.IgnoreCase);
    static readonly Regex SiteTail = new(@"\s+[-–—|]\s+(?:YouTube(?: Music)?|SoundCloud|Spotify|Deezer|Vimeo|Twitch|TikTok)\s*$", RegexOptions.Compiled | RegexOptions.IgnoreCase);
    static readonly Regex Count = new(@"^\(\d+\+?\)\s+", RegexOptions.Compiled); // a tab's "(3) " of unread
    static readonly Regex Dash = new(@"^(.{1,60}?)\s+[-–—]\s+(.+)$", RegexOptions.Compiled);
    static readonly Regex ChannelTail = new(@"(?:\s*-\s*Topic|VEVO|\s+Official|\s+Music|\s+Records)$", RegexOptions.Compiled | RegexOptions.IgnoreCase);

    /// <param name="video">From a browser or a video site: its title may carry the artist ("Artist - Song").</param>
    public static (string Title, string Artist) Tidy(string? title, string? artist, bool video)
    {
        string t0 = (title ?? "").Trim(), a0 = (artist ?? "").Trim();
        string t = Count.Replace(SiteTail.Replace(t0, ""), "");
        string a = a0;
        bool channel = ChannelTail.IsMatch(a);
        if (Regex.IsMatch(a, @"(?:\s*-\s*Topic|VEVO)$", RegexOptions.IgnoreCase)) a = Regex.Replace(a, @"(?:\s*-\s*Topic|VEVO)$", "", RegexOptions.IgnoreCase).Trim();
        if (video || a.Length == 0)
        {
            var m = Dash.Match(t);
            if (m.Success)
            {
                string left = m.Groups[1].Value.Trim(), right = m.Groups[2].Value.Trim();
                string l = Key(left), k = Key(a);
                // the artist is in the title when the channel has none, is the same artist, or is the artist's label channel
                if (right.Length > 0 && (a.Length == 0 || channel || l.Contains(k) || k.Contains(l)))
                {
                    a = left;
                    t = right;
                }
            }
        }
        t = Regex.Replace(Noise.Replace(t, ""), @"\s{2,}", " ").Trim();
        return (t.Length > 0 ? t : t0, a.Length > 0 ? a : a0);
    }

    static string Key(string s) => new string(s.Where(char.IsLetterOrDigit).ToArray()).ToLowerInvariant();

    /// <summary>Browsers (their media is a web page's: its title may carry the artist).</summary>
    public static bool IsBrowser(string? app)
    {
        string a = (app ?? "").ToLowerInvariant();
        return a.Contains("chrome") || a.Contains("msedge") || a.Contains("firefox") || a.Contains("brave") || a.Contains("opera") || a.Contains("vivaldi") || a.Contains("arc");
    }

    /// <summary>A picture without the black bars round it (a 4:3 video thumbnail of a 16:9 video, letterboxing); as it was when it has none.</summary>
    public static BitmapSource Unbar(BitmapSource src)
    {
        try
        {
            var conv = new FormatConvertedBitmap(src, PixelFormats.Bgra32, null, 0);
            int w = conv.PixelWidth, h = conv.PixelHeight;
            if (w < 16 || h < 16) return src;
            var px = new byte[w * h * 4];
            conv.CopyPixels(px, w * 4, 0);
            bool DarkRow(int y) { for (int x = 0; x < w; x += 2) { int i = (y * w + x) * 4; if (px[i] > 24 || px[i + 1] > 24 || px[i + 2] > 24) return false; } return true; }
            bool DarkCol(int x) { for (int y = 0; y < h; y += 2) { int i = (y * w + x) * 4; if (px[i] > 24 || px[i + 1] > 24 || px[i + 2] > 24) return false; } return true; }
            int top = 0, bottom = h - 1, left = 0, right = w - 1;
            while (top < h / 3 && DarkRow(top)) top++;
            while (bottom > h * 2 / 3 && DarkRow(bottom)) bottom--;
            while (left < w / 3 && DarkCol(left)) left++;
            while (right > w * 2 / 3 && DarkCol(right)) right--;
            int cw = right - left + 1, ch = bottom - top + 1;
            // only real bars (both sides, over 6% of the picture): a dark cover stays whole
            bool rows = top > h * 0.06 && h - 1 - bottom > h * 0.06, cols = left > w * 0.06 && w - 1 - right > w * 0.06;
            if (!rows && !cols) return src;
            if (!rows) { top = 0; ch = h; }
            if (!cols) { left = 0; cw = w; }
            var cut = new CroppedBitmap(src, new Int32Rect(left, top, cw, ch));
            cut.Freeze();
            return cut;
        }
        catch { return src; }
    }

    static readonly ConcurrentDictionary<string, byte[]?> Covers = new();
    static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(5) };

    /// <summary>
    /// The album cover of a song that came without one, from Apple's public music search (no account): only when the
    /// result is that song by that artist. Kept for the session (a miss too).
    /// </summary>
    public static async Task<byte[]?> CoverAsync(string title, string artist)
    {
        if (title.Length < 2 || artist.Length < 2) return null;
        string key = Key(artist) + "|" + Key(title);
        if (Covers.TryGetValue(key, out var kept)) return kept;
        byte[]? found = null;
        try
        {
            string url = "https://itunes.apple.com/search?entity=song&limit=5&term=" + Uri.EscapeDataString(artist + " " + title);
            using var doc = JsonDocument.Parse(await Http.GetStringAsync(url));
            foreach (var r in doc.RootElement.GetProperty("results").EnumerateArray())
            {
                string rt = Key(r.TryGetProperty("trackName", out var tn) ? tn.GetString() ?? "" : "");
                string ra = Key(r.TryGetProperty("artistName", out var an) ? an.GetString() ?? "" : "");
                string wt = Key(title), wa = Key(artist);
                if (rt.Length == 0 || ra.Length == 0 || !(rt.Contains(wt) || wt.Contains(rt)) || !(ra.Contains(wa) || wa.Contains(ra))) continue;
                if (!r.TryGetProperty("artworkUrl100", out var art) || art.GetString() is not { Length: > 0 } a) continue;
                found = await Http.GetByteArrayAsync(a.Replace("100x100bb", "600x600bb"));
                break;
            }
        }
        catch (Exception ex) { AppLog.Write("cover lookup: " + ex.Message); return null; } // (offline: try again next time)
        Covers[key] = found;
        return found;
    }
}
