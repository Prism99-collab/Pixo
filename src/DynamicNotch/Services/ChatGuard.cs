using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>Exact, testable checks shared by Flow, call replies and the assistant.</summary>
internal static class ChatGuard
{
    static string Normalize(string text) => Regex.Replace(Regex.Replace(text.Trim(), @"\s+", " "), @"\s*,\s*", ", ");

    public static bool AppProcess(string app, string? exe) => (app, exe?.ToLowerInvariant()) switch
    {
        ("discord", "discord" or "discordptb" or "discordcanary") => true,
        ("teams", "teams" or "ms-teams" or "msteams") => true,
        ("whatsapp", "whatsapp" or "whatsapp.root") => true,
        ("telegram", "telegram" or "telegramdesktop") => true,
        ("slack" or "signal" or "messenger" or "skype" or "zoom", var process) => process == app,
        _ => false
    };

    // A self-note needs the app's own self-chat marker. A contact simply named
    // "Me", "You" or "myself" is insufficient. Never guess from the PC username.
    internal static bool Recipient(string app, string label, string recipient)
    {
        if (recipient != "myself") return SameName(label, recipient);
        var name = Normalize(label);
        return app switch
        {
            "whatsapp" or "slack" or "teams" => Regex.IsMatch(name,
                @"^.+\s+\((?:you|vous|toi|tú|você|du|أنت)\)$", RegexOptions.IgnoreCase),
            "telegram" => name.ToLowerInvariant() is "saved messages" or "messages enregistrés" or "الرسائل المحفوظة",
            "signal" => name.ToLowerInvariant() is "note to self" or "notes perso" or "ملاحظة لنفسي",
            _ => false
        };
    }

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

    public static List<string> Handles(IEnumerable<string> values)
    {
        var names = values.ToList();
        if (names.Count is < 2 or > 4 || names.Distinct(StringComparer.OrdinalIgnoreCase).Count() != names.Count ||
            names.Any(s => !Regex.IsMatch(s, @"\A[a-zA-Z0-9_.]{2,32}\z"))) return [];
        return names.Select(s => "@" + s).ToList();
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

    public static bool DiscordConversation(string title, string label, string recipient)
    {
        if (!ComposerMatches(label, recipient)) return false;
        if (DiscordTitle(title, recipient)) return true;
        // Some builds omit @ in the title. Require an explicit @name in the
        // composer as an independent identity check in that case.
        if (recipient.StartsWith('#') || recipient.Contains(',')) return false;
        var named = Regex.Match(label.Trim(), @"^(?:message|envoyer un message à|send a message to|mensaje a|enviar mensaje a|nachricht an|messaggio a)\s+(@.+)$", RegexOptions.IgnoreCase);
        var parts = Regex.Split(Regex.Replace(title.Trim(), @"^\(\d+\)\s*", ""), @"\s+[|\-–—]\s+");
        return named.Success && SameName(named.Groups[1].Value, recipient) && parts.Length == 2 &&
            SameName(parts[0], recipient) && parts[1].Equals("Discord", StringComparison.OrdinalIgnoreCase);
    }

    // Thread panes and the main conversation can have different recipients in the same window.
    public static bool ComposerMatches(string label, string recipient, string app = "")
    {
        var named = Regex.Match(label.Trim(), @"^(?:message\s+([@#].+)|(?:reply to|send a message to|envoyer un message à|mensaje a|enviar mensaje a|nachricht an|messaggio a)\s+(.+))$", RegexOptions.IgnoreCase);
        return !named.Success || Recipient(app, named.Groups[1].Success ? named.Groups[1].Value : named.Groups[2].Value, Destination(recipient).Name);
    }

    public static bool MatchesDraft(string? draft, string text) =>
        draft != null && draft.ReplaceLineEndings("\n").TrimEnd('\n') == text.ReplaceLineEndings("\n");

    public static bool Confirmed(int before, int after, string? draft) =>
        before >= 0 && after > before && MatchesDraft(draft, "");

    public static bool SendRequested(string request) =>
        !Regex.IsMatch(request, @"\b(don['’]?t|do not|never|without|not yet|draft|unsent|how (do|can|to)|ne pas|n['’]envoie pas|brouillon)\b", RegexOptions.IgnoreCase)
        && Regex.IsMatch(request.Trim(), @"(?:^|[.!?,]\s*|\b(?:please|can you|could you|would you|go ahead and|peux-tu|tu peux|and)\s+)(?:send(?!\s+me\b)|message(?!\s+history\b)|msg|dm|text(?!\s+size\b)|tell(?!\s+(?:me|us|a story)\b)|reply|post|ping|envoie|envoyer|envoi|dis[- ]lui|réponds|reponds|b3at|sift|seft|ab3at|siftlo|b3atlo)\b", RegexOptions.IgnoreCase);
}
