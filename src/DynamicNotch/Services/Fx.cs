using System.IO;
using System.Net.Http;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace DynamicNotch.Services;

/// <summary>
/// Currency rates for the Converter page: ExchangeRate-API's open rates (free, no key, refreshed every day, about 160
/// currencies with the Moroccan dirham), or the European Central Bank's through Frankfurter when that one can't be
/// reached. Kept in fx.json, so the last rates (and their date) still work offline. Asked when the Currency side is
/// opened, and every few hours in the background once someone has used it (never for someone who hasn't).
/// </summary>
public static class Fx
{
    /// <param name="Source">"er" (ExchangeRate-API) or "ecb" (the European Central Bank, through Frankfurter).</param>
    public sealed record Rates(string Date, Dictionary<string, double> PerEur, DateTime FetchedUtc, string Source = "ecb");

    static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(8) };
    static readonly (string Url, string Source)[] Sources =
    {
        ("https://open.er-api.com/v6/latest/EUR", "er"),
        ("https://api.frankfurter.dev/v1/latest?base=EUR", "ecb"),
        ("https://api.frankfurter.app/latest", "ecb"),
    };
    public const string SourcePage = "https://www.exchangerate-api.com";
    static string FilePath => Path.Combine(Settings.Folder, "fx.json");
    static Rates? _rates;
    static Task<Rates?>? _asking;
    static DateTime _triedUtc;
    static Timer? _keep;

    public static Rates? Known => _rates ??= Load();

    /// <summary>Fires when new rates arrive (on a worker thread).</summary>
    public static event Action<Rates>? Updated;

    static Rates? Load()
    {
        try { return File.Exists(FilePath) ? JsonSerializer.Deserialize<Rates>(File.ReadAllText(FilePath)) : null; }
        catch (Exception ex) { AppLog.Write("fx: saved rates unreadable: " + ex.Message); return null; }
    }

    /// <summary>Fresh: asked less than 6 hours ago, from the wide list (the ECB's has no dirham, among others).</summary>
    static bool Fresh(Rates r) => DateTime.UtcNow - r.FetchedUtc < TimeSpan.FromHours(6) && r.Source == "er";

    /// <summary>The rates: the saved ones while fresh, otherwise asked again (the saved ones if that fails).</summary>
    public static Task<Rates?> GetAsync()
    {
        if (Known is { } k && (Fresh(k) || DateTime.UtcNow - _triedUtc < TimeSpan.FromMinutes(20))) return Task.FromResult<Rates?>(k);
        if (_asking is { IsCompleted: true }) _asking = null; // (a finished ask: the next one asks again)
        return _asking ??= Task.Run(async () => { _triedUtc = DateTime.UtcNow; return await AskAsync() ?? Known; });
    }

    /// <summary>Keeps the rates current while Pixo runs (a look every 3 hours; the list itself changes once a day),
    /// only for someone who has used currencies before: nothing is asked for anyone else.</summary>
    public static void KeepFresh()
    {
        _keep ??= new Timer(_ => { if (Known != null) _ = GetAsync(); }, null, TimeSpan.FromMinutes(1), TimeSpan.FromHours(3));
    }

    static async Task<Rates?> AskAsync()
    {
        foreach (var (url, source) in Sources)
        {
            try
            {
                var j = JsonNode.Parse(await Http.GetStringAsync(url));
                if (j?["rates"] is not JsonObject list || list.Count == 0) continue;
                if (source == "er" && j["result"]?.GetValue<string>() != "success") continue;
                var per = new Dictionary<string, double> { ["EUR"] = 1 };
                foreach (var (code, value) in list)
                    if (code.Length == 3 && value?.GetValue<double>() is double d && d > 0) per[code] = d;
                string date = source == "er" && j["time_last_update_unix"]?.GetValue<long>() is long unix
                    ? DateTimeOffset.FromUnixTimeSeconds(unix).UtcDateTime.ToString("yyyy-MM-dd")
                    : j["date"]?.GetValue<string>() ?? "";
                var r = new Rates(date, per, DateTime.UtcNow, source);
                _rates = r;
                try { WeatherService.SafeWrite(FilePath, JsonSerializer.Serialize(r)); } catch { }
                try { Updated?.Invoke(r); } catch { }
                return r;
            }
            catch (Exception ex) { AppLog.Write($"fx: {new Uri(url).Host}: {ex.Message}"); }
        }
        return null;
    }

    /// <summary>An amount from one currency to another, through the euro (null: a code it has no rate for).</summary>
    public static double? Convert(Rates r, string from, string to, double v) =>
        r.PerEur.TryGetValue(from, out var f) && r.PerEur.TryGetValue(to, out var t) ? v / f * t : null;

    static Dictionary<string, string>? _names;

    /// <summary>A currency's name ("MAD" → "Moroccan Dirham"), from Windows' own list of regions; "" when unknown.</summary>
    public static string NameOf(string code)
    {
        if (_names == null)
        {
            var n = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { ["EUR"] = "Euro", ["USD"] = "US Dollar", ["GBP"] = "British Pound" };
            foreach (var c in System.Globalization.CultureInfo.GetCultures(System.Globalization.CultureTypes.SpecificCultures))
            {
                try { var r = new System.Globalization.RegionInfo(c.Name); if (r.ISOCurrencySymbol.Length == 3) n.TryAdd(r.ISOCurrencySymbol, r.CurrencyEnglishName); }
                catch { }
            }
            _names = n;
        }
        return _names.TryGetValue(code, out var name) ? name : "";
    }
}
