using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace DynamicNotch.Services;

/// <summary>Only token counts and model identifiers leave the reader. No prompts, file
/// paths, credentials or conversation text are copied to the usage cache.</summary>
internal sealed class UsageLedger
{
    internal record Entry(string Provider, string Model, DateTime Day, long Tokens, decimal? Usd,
        long Input, long Output, long Cached, long Writes, bool Reported = false);
    internal record Summary(long Tokens, decimal Usd, bool Missing, bool HasPrice)
    {
        public string Amount => !HasPrice ? "—" :
            (Missing ? "≥" : "") + (Usd is > 0 and < .01m ? "<$0.01" : Usd.ToString("$#,0.00", CultureInfo.InvariantCulture));
    }
    internal static Summary Sum(IEnumerable<Entry> rows)
    {
        long count = 0; decimal usd = 0; bool missing = false, priced = false;
        foreach (var row in rows)
        {
            count += row.Tokens;
            if (row.Usd is { } value) { usd += value; priced = true; } else missing = true;
        }
        return new(count, usd, missing, priced);
    }
    internal sealed class Cursor
    {
        public long Offset { get; set; }
        public long Created { get; set; }
        public long Modified { get; set; }
        public string Model { get; set; } = "";
        public long[] Last { get; set; } = [];
    }
    internal static volatile bool Monthly;
    internal sealed class Cache
    {
        public DateTime From { get; set; }
        public Dictionary<string, Cursor> Files { get; set; } = new();
        public Dictionary<string, Entry> Events { get; set; } = new();
    }
    static string Hash(string value) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(value)))[..32];
    static string Name(string value) => value.Length is > 0 and <= 120 && value.All(c =>
        char.IsAsciiLetterOrDigit(c) || c is '.' or '-' or '_' or ':' or '/') ? value : "Unknown model";
    static JsonElement Prop(JsonElement e, string key) => e.ValueKind == JsonValueKind.Object && e.TryGetProperty(key, out var p) ? p : default;
    static string Str(JsonElement e, string key) => Prop(e,key) is { ValueKind: JsonValueKind.String } s ? s.GetString() ?? "" : "";
    static long Number(JsonElement e, string key) => Prop(e,key) is { ValueKind: JsonValueKind.Number } n && n.TryGetInt64(out long v) && v is >= 0 and < 100_000_000_000_000 ? v : 0;
    static Entry? Measure(string provider, string model, DateTime day, long input, long output,
        long cached, long write = 0, long hour = 0, long total = 0, decimal? amount = null)
    {
        long parts = input + output + cached + write + hour;
        if (total == 0) total = parts;
        if (total <= 0 || Math.Min(Math.Min(input,output),Math.Min(cached,write)) < 0) return null;
        var rate = UsageRates.Lookup(provider, model, input + cached + write + hour);
        decimal? estimate = total == parts ? rate?.Price(input, output, cached, write, hour) : null;
        return new(provider, Name(model), day.Date, total, amount ?? estimate, input, output, cached, write + hour, amount.HasValue);
    }

    internal static Entry? ReadEvent(string provider, JsonElement root, Cursor cursor, out string id)
    {
        id = "";
        string type = Str(root, "type");
        var data = Prop(root, "payload");
        if (provider == "chatgpt" && type == "turn_context")
        {
            cursor.Model = Name(Str(data, "model"));
            return null;
        }
        string stamp = Str(root, "timestamp");
        if (!DateTimeOffset.TryParse(stamp, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)) return null;
        DateTime day = at.LocalDateTime.Date;
        if (provider == "chatgpt" && type == "event_msg" && Str(data,"type") == "token_count")
        {
            var info = Prop(data,"info");
            var cumulative = Prop(info,"total_token_usage");
            var last = Prop(info,"last_token_usage");
            // Codex repeats cumulative samples on quota updates. Cached tokens are
            // inside input, and reasoning tokens are already included in output.
            static long[] Counts(JsonElement t) => [Number(t,"input_tokens"), Number(t,"cached_input_tokens"),
                Number(t,"cache_write_input_tokens"), Number(t,"output_tokens"), Number(t,"total_tokens")];
            var all = Counts(cumulative);
            long[] delta = Counts(last);
            if (all[4] > 0)
            {
                var prev = cursor.Last;
                cursor.Last = all;
                if (prev.Length == 5 && all.SequenceEqual(prev)) return null;
                if (prev.Length == 5 && all[4] >= prev[4] && !all.Where((v,i) => v < prev[i]).Any())
                    delta = all.Select((v,i) => v - prev[i]).ToArray();
                else if (delta[4] == 0) delta = all;
            }
            // Forked and archived transcripts can repeat a sample under another path.
            id = stamp + "|" + string.Join(',', all) + "|" + string.Join(',', Counts(last));
            var model = Str(info,"model");
            if (model.Length == 0) model = Str(data,"model");
            if (model.Length == 0) model = cursor.Model;
            return Measure(provider, model, day, delta[0] - delta[1] - delta[2], delta[3], delta[1], delta[2], total:delta[4]);
        }
        if (provider == "claude" && type == "assistant")
        {
            var msg = Prop(root,"message");
            string model = Str(msg,"model");
            if (model.StartsWith('<')) return null;
            var u = Prop(msg,"usage");
            var creation = Prop(u,"cache_creation");
            long hour = Number(creation,"ephemeral_1h_input_tokens");
            long write = Math.Max(Number(creation,"ephemeral_5m_input_tokens"), Number(u,"cache_creation_input_tokens") - hour);
            id = Str(msg,"id") + "|" + Str(root,"requestId");
            if (id == "|") id = Str(root,"uuid");
            return Measure(provider, model, day, Number(u,"input_tokens"), Number(u,"output_tokens"), Number(u,"cache_read_input_tokens"), write, hour);
        }
        if (provider == "gemini" && type == "gemini")
        {
            var u = Prop(root, "tokens");
            id = Str(root,"id");
            long cache = Number(u,"cached");
            return Measure(provider, Str(root,"model"), day, Number(u,"input") + Number(u,"tool") - cache,
                Number(u,"output") + Number(u,"thoughts"), cache, total:Number(u,"total"));
        }
        return null;
    }

    // Pixo's own streaming APIs. Use only the final provider meter, never a tokenizer guess.
    internal static Entry? FromApi(string provider, string model, JsonElement u, DateTime day)
    {
        long input = Number(u,"prompt_tokens"), output = Number(u,"completion_tokens");
        long cached = Number(Prop(u,"prompt_tokens_details"),"cached_tokens");
        decimal? amount = Prop(u,"cost") is { ValueKind: JsonValueKind.Number } c && c.TryGetDecimal(out var usd) && usd >= 0 ? usd : null;
        return Measure(provider, model, day, input - cached, output, cached, total:Number(u,"total_tokens"), amount:amount);
    }

    readonly string cacheFile;
    Cache state;
    bool dirty;
    static readonly EnumerationOptions Options = new() { RecurseSubdirectories = true, IgnoreInaccessible = true, AttributesToSkip = FileAttributes.ReparsePoint };
    public UsageLedger(string path)
    {
        cacheFile = path;
        try { state = JsonSerializer.Deserialize<Cache>(File.ReadAllBytes(path)) ?? new(); }
        catch { state = new(); }
        if (state.Events == null || state.Files == null) state = new();
    }
    internal sealed record Source(string Provider, string Root);
    internal List<Entry> Scan(IEnumerable<Source> sources, DateTime today)
    {
        DateTime from = Spending.Start(today, Monthly);
        // A month alert can extend the scan beyond the usual seven days. Replay
        // older log entries once, with the same deduplication keys.
        if (from < state.From || state.From == default && Monthly) state.Files.Clear();
        if (state.From != from) { dirty = true; state.From = from; }
        var live = new HashSet<string>();
        foreach (var (key, entry) in state.Events.ToArray())
            if (entry == null || entry.Day < from || entry.Day > today.Date) dirty |= state.Events.Remove(key);
        foreach (var source in sources)
        {
            try
            {
                if (!Directory.Exists(source.Root)) continue;
                foreach (var file in new DirectoryInfo(source.Root).EnumerateFiles("*.json*", Options))
                {
                    if (file.LastWriteTime < from.AddDays(-1)) continue;
                    bool gemini = source.Provider == "gemini";
                    if (gemini && file.Directory?.Name != "chats") continue;
                    bool legacy = gemini && file.Extension == ".json";
                    if (!legacy && file.Extension != ".jsonl") continue;
                    var key = Hash(source.Provider + "|" + file.FullName);
                    live.Add(key);
                    try { ReadFile(file, key, source.Provider, legacy, from, today.Date); }
                    catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { }
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
        foreach (var key in state.Files.Keys.Where(k => !live.Contains(k)).ToArray()) dirty |= state.Files.Remove(key);
        if (!dirty) return state.Events.Values.ToList();
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(cacheFile)!);
            WeatherService.SafeWrite(cacheFile, JsonSerializer.Serialize(state));
            dirty = false;
        }
        catch (Exception ex) { AppLog.Write("usage cache: " + ex.GetType().Name); }
        return state.Events.Values.ToList();
    }

    void ReadFile(FileInfo file, string key, string provider, bool legacy, DateTime from, DateTime today)
    {
        long created = file.CreationTimeUtc.Ticks, modified = file.LastWriteTimeUtc.Ticks;
        if (!state.Files.TryGetValue(key, out var cursor) || cursor == null || cursor.Created != created ||
            file.Length < cursor.Offset || cursor.Offset == file.Length && cursor.Modified != modified)
            cursor = new Cursor { Created = created };
        if (cursor.Offset == file.Length && cursor.Modified == modified) return;
        using var fs = new FileStream(file.FullName, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, 65536, FileOptions.SequentialScan);
        void Count(JsonElement root, long index)
        {
            var row = ReadEvent(provider, root, cursor, out var id);
            if (row == null || row.Day < from || row.Day > today) return;
            var hash = Hash(provider + "|" + (id.Length == 0 ? key + ":" + index : id));
            // A final assistant message can replace an earlier partial token count.
            if (!state.Events.TryGetValue(hash, out var old) || row.Tokens >= old.Tokens) state.Events[hash] = row;
        }
        if (legacy)
        {
            using var doc = JsonDocument.Parse(fs);
            int i = 0;
            if (Prop(doc.RootElement,"messages") is {ValueKind:JsonValueKind.Array} messages)
                foreach (var msg in messages.EnumerateArray()) Count(msg, i++);
            cursor.Offset = fs.Position;
        }
        else
        {
            fs.Position = cursor.Offset;
            // Keep byte offsets (UTF-8, including CRLF). A partial last record stays
            // unread until the app finishes it. Skip giant media records as one line.
            var buffer = System.Buffers.ArrayPool<byte>.Shared.Rent(65536);
            using var line = new MemoryStream();
            bool skip = false;
            try
            {
                int length;
                while ((length = fs.Read(buffer,0,buffer.Length)) > 0)
                {
                    int start = 0;
                    while (start < length)
                    {
                        int end = Array.IndexOf(buffer,(byte)'\n',start,length-start);
                        int count = (end < 0 ? length : end) - start;
                        if (line.Length + count > 32 * 1024 * 1024) skip = true;
                        if (!skip) line.Write(buffer,start,count);
                        if (end < 0) break;
                        if (!skip)
                        {
                            var bytes = line.GetBuffer().AsMemory(0,(int)line.Length);
                            if (bytes.Span.StartsWith(Encoding.UTF8.Preamble)) bytes = bytes[Encoding.UTF8.Preamble.Length..];
                            bool candidate = provider switch
                            {
                                "claude" => bytes.Span.IndexOf("\"usage\""u8) >= 0,
                                "chatgpt" => bytes.Span.IndexOf("\"token_count\""u8) >= 0 || bytes.Span.IndexOf("\"turn_context\""u8) >= 0,
                                _ => bytes.Span.IndexOf("\"tokens\""u8) >= 0
                            };
                            if (candidate)
                                try { using var doc = JsonDocument.Parse(bytes); Count(doc.RootElement, cursor.Offset); }
                                catch (JsonException) { }
                        }
                        start = end + 1;
                        cursor.Offset = fs.Position - length + start;
                        line.SetLength(0);
                        skip = false;
                    }
                }
            }
            finally { System.Buffers.ArrayPool<byte>.Shared.Return(buffer, clearArray:true); }
        }
        cursor.Modified = modified;
        state.Files[key] = cursor;
        dirty = true;
    }

    internal static string OpenCodePath => Path.Combine(
        Environment.GetEnvironmentVariable("XDG_DATA_HOME") is { Length: > 0 } home ? home :
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),".local","share"),
        "opencode","opencode.db");

    // Project only metering fields. Both current and previous OpenCode schemas store
    // the assistant counters as JSON, but differ in table name and model path.
    internal static List<Entry> OpenCodeRows(string path, DateTime today)
    {
        long since = new DateTimeOffset(Spending.Start(today, Monthly)).ToUnixTimeMilliseconds();
        var rows = new List<Entry>();
        foreach (var (table, where) in new[]{("session_message","type='assistant'"),("message","json_extract(data,'$.role')='assistant'")})
        {
            try
            {
                string sql = $"""
                    SELECT time_created,
                      coalesce(json_extract(data,'$.model.id'),json_extract(data,'$.modelID')),
                      coalesce(json_extract(data,'$.model.providerID'),json_extract(data,'$.providerID')),
                      json_extract(data,'$.tokens.input'), json_extract(data,'$.tokens.output'),
                      json_extract(data,'$.tokens.reasoning'), json_extract(data,'$.tokens.cache.read'),
                      json_extract(data,'$.tokens.cache.write'),json_extract(data,'$.cost')
                    FROM {table} WHERE time_created>=? AND json_valid(data) AND {where}
                    """;
                foreach (var row in LocalSqlite.Read(path,sql,since))
                {
                    if (!long.TryParse(row[0], out long epoch) || epoch > DateTimeOffset.MaxValue.ToUnixTimeMilliseconds()) continue;
                    var day = DateTimeOffset.FromUnixTimeMilliseconds(epoch).LocalDateTime.Date;
                    if (day > today) continue;
                    long N(int i) => long.TryParse(row[i],out long n) && n >= 0 && n < 100_000_000_000_000 ? n : 0;
                    decimal? cost = decimal.TryParse(row[8],NumberStyles.Float,CultureInfo.InvariantCulture,out var usd) && usd >= 0 ? usd : null;
                    string model = row[2].Length == 0 ? row[1] : row[2] + "/" + row[1];
                    if (Measure("opencode",model,day,N(3),N(4)+N(5),N(6),N(7),amount:cost) is { } item) rows.Add(item);
                }
                break;
            }
            catch (IOException) { }
        }
        return rows;
    }

    static readonly object ApiGate = new();
    static string ApiPath => Path.Combine(Settings.Folder,"ai-model-usage.json");
    static List<Entry>? api;
    internal static List<Entry> ApiRows()
    {
        lock (ApiGate)
        {
            if (api == null)
            {
                try { api = JsonSerializer.Deserialize<List<Entry>>(File.ReadAllBytes(ApiPath)); } catch { }
                api ??= [];
            }
            var from = Spending.Start(DateTime.Today,Monthly);
            if (api.RemoveAll(r => r == null || r.Day < from || r.Day > DateTime.Today) > 0)
                WeatherService.SafeWrite(ApiPath, JsonSerializer.Serialize(api));
            return [..api];
        }
    }
    public static void Record(string provider, string model, JsonNode? usage)
    {
        if (usage == null) return;
        try
        {
            using var doc = JsonDocument.Parse(usage.ToJsonString());
            if (FromApi(provider, model, doc.RootElement, DateTime.Today) is not { } row) return;
            lock (ApiGate)
            {
                var rows = ApiRows();
                int i = rows.FindIndex(r => r.Model == row.Model && r.Provider == provider && r.Day == row.Day &&
                    r.Reported == row.Reported && r.Usd.HasValue == row.Usd.HasValue);
                if (i < 0) rows.Add(row);
                else
                {
                    var r = rows[i];
                    rows[i] = r with { Input = r.Input + row.Input, Output = r.Output + row.Output,
                        Cached = r.Cached + row.Cached, Writes = r.Writes + row.Writes, Tokens = r.Tokens + row.Tokens, Usd = r.Usd + row.Usd };
                }
                api = rows;
                Directory.CreateDirectory(Settings.Folder);
                WeatherService.SafeWrite(ApiPath, JsonSerializer.Serialize(api));
            }
        }
        catch (Exception ex) { AppLog.Write("usage meter: " + ex.GetType().Name); }
    }
}
