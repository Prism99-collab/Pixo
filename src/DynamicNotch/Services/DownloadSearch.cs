using System.IO;
using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

// Downloads use the local arrival time. A server can supply a much older modified date.
internal sealed class DownloadSearch
{
    internal sealed record Result(string Name, string Path, DateTime Arrived, long Size);
    static readonly Regex DownloadWords = new(@"\b(?:downloaded|(?:in|from|under) (?:my )?downloads|téléchargé(?:e|s|es)?|dans (?:mes )?téléchargements)\b",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant | RegexOptions.Compiled);
    internal static bool Requested(string query) => DownloadWords.IsMatch(query) &&
        !Regex.IsMatch(query, @"\b(?:explain|summari[sz]e|install|execute|delete|send|upload|copy|move|safe|dangerous|virus|why|how|translate)\b", RegexOptions.IgnoreCase) &&
        !Regex.IsMatch(query, @"^\s*(?:how|why|what if|can i|explain|delete|move|rename|send|open|play|run|install|remind|note|tell|message|write)\b", RegexOptions.IgnoreCase);

    internal static string Clean(string query)
    {
        string s = DownloadWords.Replace(query, " ").Trim().TrimEnd('?');
        s = Regex.Replace(s, @"^(?:please |can you |could you |where (?:is|are) |where's |look for |show me |find me |retrouve |trouve |montre-moi )+", "", RegexOptions.IgnoreCase);
        s = Regex.Replace(s, @"\b(?:i|we|that|which|named|called|got|have|le|les|la|un|une|des|que|j['’]ai|dans|mes|du)\b"," ",RegexOptions.IgnoreCase);
        return Regex.Replace(s, @"\bhier\b","yesterday",RegexOptions.IgnoreCase).Replace("aujourd’hui","today").Replace("aujourd'hui","today");
    }

    internal static string DefaultFolder()
    {
        try
        {
            if (Microsoft.Win32.Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
                "{374DE290-123F-4565-9164-39C4925E467B}", null) is string path && Path.IsPathFullyQualified(path))
                return Environment.ExpandEnvironmentVariables(path);
        }
        catch { }
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),"Downloads");
    }

    readonly object gate = new();
    readonly Dictionary<string,(long At, DateTime Modified, Result[] Items)> cache = new(StringComparer.OrdinalIgnoreCase);
    Result[] Files(string root)
    {
        try
        {
            var dir = new DirectoryInfo(root);
            if (!dir.Exists) return [];
            lock (gate)
                if (cache.TryGetValue(root,out var known) && known.Modified == dir.LastWriteTimeUtc &&
                    Environment.TickCount64 - known.At < 5000) return known.Items;
            var results = new List<Result>();
            var options = new EnumerationOptions { IgnoreInaccessible = true, AttributesToSkip =
                FileAttributes.Hidden | FileAttributes.System | FileAttributes.ReparsePoint };
            foreach (var f in dir.EnumerateFiles("*",options))
            {
                if (FileIndex.IsJunk(f.Name,false)) continue;
                try { results.Add(new(f.Name,f.FullName,f.CreationTime,f.Length)); }
                catch (IOException) { }
            }
            var items = results.ToArray();
            lock (gate)
            {
                if (cache.Count >= 4) cache.Clear();
                cache[root] = (Environment.TickCount64,dir.LastWriteTimeUtc,items);
            }
            return items;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException) { return []; }
    }

    internal List<Result> Find(IEnumerable<string> roots, string terms, FileFilter filter)
    {
        var words = TextFold.Fold(terms).Split(' ',StringSplitOptions.RemoveEmptyEntries);
        return roots.Where(r => !string.IsNullOrWhiteSpace(r)).Distinct(StringComparer.OrdinalIgnoreCase)
            .SelectMany(Files).Where(f => f.Size >= filter.MinSize && filter.Allows(f.Name,false,f.Arrived)
                && (words.Length == 0 || words.All(TextFold.Fold(f.Name).Contains)))
            .OrderByDescending(f => f.Arrived).Take(40).ToList();
    }
}
