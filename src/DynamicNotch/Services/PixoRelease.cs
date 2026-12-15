using System.Net.Http;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace DynamicNotch.Services;

/// <summary>Only public, stable releases from the official Pixo repository.</summary>
public sealed record PixoRelease(Version Version, string Architecture, string? Installer)
{
    public const string Releases = "https://github.com/Prism99-collab/Pixo/releases";
    const string Feed = "https://api.github.com/repos/Prism99-collab/Pixo/releases/latest";
    static readonly HttpClient Client = new(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false })
    {
        Timeout = TimeSpan.FromSeconds(15),
        MaxResponseContentBufferSize = 1024 * 1024
    };

    public string Notes => $"{Releases}/tag/v{Version}";
    public static Version Installed { get; } = typeof(App).Assembly.GetName().Version!;
    public bool NewerThan(Version current) => Version > new Version(current.Major, current.Minor, Math.Max(0, current.Build));

    public static async Task<PixoRelease> LatestAsync(CancellationToken cancel)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, Feed);
        request.Headers.UserAgent.ParseAdd("Pixo-Update-Check");
        using var response = await Client.SendAsync(request, cancel).ConfigureAwait(false);
        response.EnsureSuccessStatusCode();
        var body = await response.Content.ReadAsStringAsync(cancel).ConfigureAwait(false);
        return Parse(body, RuntimeInformation.OSArchitecture);
    }

    public static PixoRelease Parse(string body, System.Runtime.InteropServices.Architecture os)
    {
        using var json = JsonDocument.Parse(body);
        var root = json.RootElement;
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
        bool ready = root.GetProperty("assets").EnumerateArray().Any(a =>
            a.GetProperty("name").GetString() == file && a.GetProperty("state").GetString() == "uploaded" &&
            a.GetProperty("size").GetInt64() > 0 && a.GetProperty("browser_download_url").GetString() == url);
        return new PixoRelease(version, arch, ready ? url : null);
    }
}
