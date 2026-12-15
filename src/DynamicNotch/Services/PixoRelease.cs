using System.Net.Http;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace DynamicNotch.Services;

/// <summary>Only public, stable releases from the official Pixo repository.</summary>
public sealed record PixoRelease(Version Version, string Architecture, string? Installer)
{
    public const string Releases = "https://github.com/Prism99-collab/Pixo/releases";
    const string ReleasesApi = "https://api.github.com/repos/Prism99-collab/Pixo/releases";
    const string Feed = ReleasesApi + "/latest";
    static readonly HttpClient Client = new(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false })
    {
        Timeout = TimeSpan.FromSeconds(15),
        MaxResponseContentBufferSize = 4 * 1024 * 1024
    };

    public string? Sha256 { get; private init; }
    public string Notes => $"{Releases}/tag/v{Version}";
    public static Version Installed { get; } = typeof(App).Assembly.GetName().Version!;
    public bool NewerThan(Version current) => Version > new Version(current.Major, current.Minor, Math.Max(0, current.Build));

    public static async Task<PixoRelease> LatestAsync(CancellationToken cancel) =>
        Parse(await ReadFeed(Feed, cancel).ConfigureAwait(false), RuntimeInformation.OSArchitecture);

    public static async Task<PixoRelease?> PreviousAsync(CancellationToken cancel) =>
        Previous(await ReadFeed(ReleasesApi + "?per_page=100", cancel).ConfigureAwait(false),
            RuntimeInformation.OSArchitecture, Installed);

    static async Task<string> ReadFeed(string endpoint, CancellationToken cancel)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, endpoint);
        request.Headers.UserAgent.ParseAdd("Pixo-Update-Check");
        using var response = await Client.SendAsync(request, cancel).ConfigureAwait(false);
        response.EnsureSuccessStatusCode();
        return await response.Content.ReadAsStringAsync(cancel).ConfigureAwait(false);
    }

    public static PixoRelease Parse(string body, System.Runtime.InteropServices.Architecture os)
    {
        using var json = JsonDocument.Parse(body);
        return Parse(json.RootElement, os);
    }

    // Older installers are offered only on request. Ignore malformed or incomplete
    // releases and never treat the installed build's assembly revision as an upgrade.
    public static PixoRelease? Previous(string body, System.Runtime.InteropServices.Architecture os, Version current)
    {
        using var json = JsonDocument.Parse(body);
        var installed = new Version(current.Major, current.Minor, Math.Max(0, current.Build));
        PixoRelease? best = null;
        foreach (var item in json.RootElement.EnumerateArray())
        {
            try
            {
                var candidate = Parse(item, os);
                if (candidate.Installer != null && candidate.Sha256 != null && candidate.Version < installed &&
                    (best == null || candidate.Version > best.Version)) best = candidate;
            }
            catch (Exception e) when (e is JsonException or KeyNotFoundException or InvalidOperationException or FormatException) { }
        }
        return best;
    }

    public async Task<bool> MatchesAsync(System.IO.Stream installer, CancellationToken cancel)
    {
        if (Sha256 == null) return false;
        var actual = await System.Security.Cryptography.SHA256.HashDataAsync(installer, cancel).ConfigureAwait(false);
        return string.Equals(Convert.ToHexString(actual), Sha256, StringComparison.OrdinalIgnoreCase);
    }

    static PixoRelease Parse(JsonElement root, System.Runtime.InteropServices.Architecture os)
    {
        string? tag = root.GetProperty("tag_name").GetString();
        if (root.GetProperty("draft").GetBoolean() || root.GetProperty("prerelease").GetBoolean() ||
            tag is not { Length: > 1 } || !tag.StartsWith('v') || !Version.TryParse(tag[1..], out var version) ||
            version.Build < 0 || version.Revision >= 0 || tag != $"v{version}")
            throw new JsonException("Expected a stable Pixo release.");

        var arch = os switch
        {
            System.Runtime.InteropServices.Architecture.Arm64 => "arm64",
            System.Runtime.InteropServices.Architecture.X64 => "x64",
            _ => throw new PlatformNotSupportedException()
        };
        // Construct the destination locally. An incomplete upload can still link to its release page.
        string file = $"Pixo-Setup-{version}-{arch}.exe";
        string url = $"{Releases}/download/{tag}/{file}";
        var asset = root.GetProperty("assets").EnumerateArray().FirstOrDefault(a =>
            a.GetProperty("name").GetString() == file && a.GetProperty("state").GetString() == "uploaded" &&
            a.GetProperty("size").GetInt64() > 0 && a.GetProperty("browser_download_url").GetString() == url);
        if (asset.ValueKind == JsonValueKind.Undefined) return new PixoRelease(version, arch, null);
        string? digest = asset.TryGetProperty("digest", out var hash) && hash.ValueKind == JsonValueKind.String ? hash.GetString() : null;
        return new PixoRelease(version, arch, url)
        {
            Sha256 = digest is { Length: 71 } && digest.StartsWith("sha256:", StringComparison.Ordinal) &&
                digest[7..].All(char.IsAsciiHexDigit) ? digest[7..] : null
        };
    }
}
