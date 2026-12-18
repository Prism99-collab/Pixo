using System.IO;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Windows.Media.Imaging;

namespace DynamicNotch.Services;

internal static class GeneratedPicture
{
    public const int MaxBytes = 32 * 1024 * 1024;

    public static (int Width, int Height) Size(string shape, string prompt)
    {
        bool Says(string words) => Regex.IsMatch(prompt, words, RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
        return shape.ToLowerInvariant() switch
        {
            "wide" => (1536, 864),
            "tall" => (864, 1536),
            "portrait" => (960, 1280),
            "landscape" => (1280, 960),
            "square" => (1024, 1024),
            _ when Says(@"9\s*:\s*16|phone wallpaper|mobile wallpaper|vertical|story\b") => (864, 1536),
            _ when Says(@"16\s*:\s*9|wide\b|banner|cinematic|desktop") => (1536, 864),
            _ when Says(@"square|1\s*:\s*1\b") => (1024, 1024),
            _ when Says(@"portrait|phone|poster|affiche|3\s*:\s*4") => (960, 1280),
            _ when Says(@"4\s*:\s*3") => (1280, 960),
            _ when Says(@"landscape|wallpaper|fond d.[ée]cran|paysage") => (1536, 864),
            _ => (1024, 1024)
        };
    }

    // Keep the original MIME type. Only use images the user supplied in this conversation.
    public static string? Attachment(JsonArray? messages)
    {
        if (messages == null) return null;
        foreach (var message in messages.Reverse())
            if (message?["role"]?.ToString() == "user" && message["content"] is JsonArray parts)
                foreach (var part in parts)
                    if (part?["type"]?.ToString() == "image_url" && part["image_url"]?["url"]?.ToString() is { } url &&
                        Regex.IsMatch(url, @"^data:image/(?:png|jpeg|jpg|webp|gif);base64,.+", RegexOptions.IgnoreCase))
                        return url;
        return null;
    }

    public static (string Path, int Width, int Height) Save(string folder, string filename, byte[] bytes, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (bytes.Length is 0 or > MaxBytes) throw new InvalidDataException("Invalid picture size.");
        using var stream = new MemoryStream(bytes, writable: false);
        var decoder = BitmapDecoder.Create(stream, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnDemand);
        var frame = decoder.Frames[0];
        int w = frame.PixelWidth, h = frame.PixelHeight;
        if (w < 1 || h < 1 || (long)w * h > 40_000_000) throw new InvalidDataException("Invalid picture dimensions.");
        string native = decoder is JpegBitmapDecoder ? ".jpg" : decoder is PngBitmapDecoder ? ".png" : "";
        string name = Path.GetFileName(filename).Trim().Trim('.');
        string ext = Path.GetExtension(name).ToLowerInvariant() switch
        {
            ".jpg" or ".jpeg" => ".jpg",
            ".png" => ".png",
            _ => native == "" ? ".png" : native
        };
        string stem = Path.GetFileNameWithoutExtension(name);
        foreach (var c in Path.GetInvalidFileNameChars()) stem = stem.Replace(c, '_');
        if (stem.Length > 96) stem = stem[..96];
        stem = stem.TrimEnd(' ', '.');
        if (stem.Length == 0) stem = $"AI {DateTime.Now:yyyy-MM-dd HH.mm.ss}";
        if (Regex.IsMatch(stem, @"^(?:con|prn|nul|aux|com\d|lpt\d)\s*(?:\.|$)", RegexOptions.IgnoreCase)) stem = "_" + stem;
        if (native != ext)
        {
            BitmapEncoder encoder = ext == ".png" ? new PngBitmapEncoder() : new JpegBitmapEncoder { QualityLevel = 95 };
            encoder.Frames.Add(BitmapFrame.Create(frame));
            using var output = new MemoryStream();
            encoder.Save(output);
            bytes = output.ToArray();
        }
        else
        {
            // Force a full decode before publishing the original bytes, including the bottom row.
            int stride = checked((w * frame.Format.BitsPerPixel + 7) / 8);
            var rows = new byte[checked(stride * Math.Min(h, 128))];
            for (int y = 0; y < h; y += 128)
            {
                cancel.ThrowIfCancellationRequested();
                frame.CopyPixels(new System.Windows.Int32Rect(0, y, w, Math.Min(128, h - y)), rows, stride, 0);
            }
        }
        for (int n = 1; ; n++)
        {
            cancel.ThrowIfCancellationRequested();
            string path = Path.Combine(folder, stem + (n == 1 ? "" : $" ({n})") + ext);
            if (File.Exists(path)) continue;
            try { DocWriter.Publish(path, bytes, false, cancel); return (path, w, h); }
            catch (IOException) when (File.Exists(path)) { }
        }
    }
}
