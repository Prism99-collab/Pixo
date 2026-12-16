using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>Exact, testable checks shared by Flow, call replies and the assistant.</summary>
internal static class ChatGuard
{
    static string Normalize(string text) => Regex.Replace(Regex.Replace(text.Trim(), @"\s+", " "), @"\s*,\s*", ", ");

    public static bool SameName(string actual, string expected)
    {
        string a = Normalize(actual), b = Normalize(expected);
        if (a.StartsWith('#') != b.StartsWith('#') || a.EndsWith('…') || b.EndsWith('…')) return false;
        a = a.TrimStart('@', '~');
        b = b.TrimStart('@', '~');
        return b.Length > 0 && b != "#" && a.Equals(b, StringComparison.OrdinalIgnoreCase);
    }

    public static (string Name, string? Server) Destination(string recipient)
    {
        string value = recipient.Trim();
        if (!value.StartsWith('#')) return (value, null);
        var parts = Regex.Split(value, @"\s*[,|(]\s*");
        return (parts[0], parts.Length == 2 ? parts[1].TrimEnd(')').Trim() : parts.Length > 2 ? "" : null);
    }

    public static bool DiscordTitle(string title, string recipient)
    {
        var parts = Regex.Split(Regex.Replace(title.Trim(), @"^\(\d+\)\s*", ""), @"\s+[|\-–—]\s+");
        if (parts.Length < 2 || !parts[^1].Equals("Discord", StringComparison.OrdinalIgnoreCase)) return false;
        var (name, server) = Destination(recipient);
        if (!SameName(parts[0], name)) return false;
        if (name.StartsWith('#'))
            return parts.Length == 3 && server != null && SameName(parts[1], server);
        return parts.Length == 2 && (parts[0].StartsWith('@') || name.Contains(','));
    }

    // Thread panes and the main conversation can have different recipients in the same window.
    public static bool ComposerMatches(string label, string recipient)
    {
        var named = Regex.Match(label.Trim(), @"^(?:message\s+([@#].+)|(?:reply to|send a message to|envoyer un message à)\s+(.+))$", RegexOptions.IgnoreCase);
        return !named.Success || SameName(named.Groups[1].Success ? named.Groups[1].Value : named.Groups[2].Value, Destination(recipient).Name);
    }

    public static bool MatchesDraft(string? draft, string text) =>
        draft != null && draft.ReplaceLineEndings("\n").TrimEnd('\n') == text.ReplaceLineEndings("\n");

    public static bool Confirmed(int before, int after, string? draft) =>
        before >= 0 && after > before && MatchesDraft(draft, "");

    public static bool SendRequested(string request) =>
        !Regex.IsMatch(request, @"\b(don['’]?t|do not|never|without|not yet|draft|unsent|how (do|can|to)|ne pas|n['’]envoie pas|brouillon)\b", RegexOptions.IgnoreCase)
        && Regex.IsMatch(request.Trim(), @"(?:^|[.!?,]\s*|\b(?:please|can you|could you|would you|go ahead and|peux-tu|tu peux|and)\s+)(?:send|message|msg|dm|text|tell|reply|post|ping|envoie|envoyer|envoi|dis[- ]lui|réponds|reponds|b3at|sift|seft|ab3at|siftlo|b3atlo)\b", RegexOptions.IgnoreCase);
}
