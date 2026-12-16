using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>Only the user's own words can authorize actions. Model replies, tool results,
/// message bodies and remembered recipes are never parsed as additional commands.</summary>
internal static class CommandScope
{
    internal sealed record Message(string App, string To, string Body);
    const RegexOptions Options = RegexOptions.IgnoreCase | RegexOptions.CultureInvariant;
    const string Prefix = @"^\s*(?:(?:please|can you|could you|would you|can u|could u|pls|peux-tu|tu peux)\s+)*";
    const string Verb = @"(?:tell|message|text|msg|dm|send(?:\s+(?:a\s+)?(?:message|dm|text))?|reply|ping|envoie(?:r)?(?:\s+un\s+message)?|dis|sift|b3at)";
    const string App = @"(?<app>discord|whatsapp|teams|slack|telegram|signal|messenger|skype)";
    const string To = @"(?<to>[^:\r\n]{1,100}?)";
    const string In = @"(?:in|on|via|using|sur|dans|f)";
    const string Body = @"(?:\s*:\s*|\s+(?:saying|that says|that|disant)\s+|\s+(?=[""“]))(?<body>[\s\S]+)$";
    static readonly Regex[] Formats =
    [
        new(Prefix + Verb + @"\s+(?:(?:to|à)\s+)?" + To + @"\s+" + In + @"\s+" + App + Body, Options),
        new(Prefix + Verb + @"\s+(?:" + In + @"\s+)?" + App + @"\s+(?:(?:to|à)\s+)?" + To + Body, Options),
        new(Prefix + @"send\s+(?<body>[""“].+[""”])\s+to\s+" + To + @"\s+" + In + @"\s+" + App + @"\s*$", Options)
    ];
    public static Message? Parse(string text)
    {
        if (!IsMessage(text)) return null;
        foreach (var pattern in Formats)
        {
            var m = pattern.Match(text);
            if (!m.Success) continue;
            var who = m.Groups["to"].Value.Trim();
            var body = m.Groups["body"].Value.Trim();
            if (who.Length == 0 || who is "@" or "#" || who.StartsWith('~') || who.Any(char.IsControl) || who.EndsWith('…') ||
                Regex.IsMatch(who, @"\b(and|or|everyone|here|them|him|her|it|me|also|then)\b|[;&]", Options) ||
                (who.StartsWith('#') && string.IsNullOrWhiteSpace(ChatGuard.Destination(who).Server))) return null;
            if (body.Length >= 2 && (body[0], body[^1]) is ('"', '"') or ('“', '”')) body = body[1..^1];
            if (string.IsNullOrWhiteSpace(body) || body.Any(c => char.IsControl(c) && c is not ('\r' or '\n'))) return null;
            return new(m.Groups["app"].Value.ToLowerInvariant(), who, body);
        }
        return null;
    }

    public static bool IsRetry(string text) => Regex.IsMatch(text,
        Prefix + @"(?:try (?:it )?again|retry|re-?try (?:it|that)|send (?:it )?again|do (?:it|that) again|réessaie|reessaie|réessaye|عاود)[.!?\s]*$", Options);

    public static bool IsMessage(string text) => Regex.IsMatch(text, Prefix + Verb + @"\b", Options)
        && !Regex.IsMatch(text, Prefix + @"(?:tell\s+(?:me|us|a story)|message\s+history|text\s+size|send\s+me)\b", Options)
        && Regex.IsMatch(text, @"\b" + App + @"\b", Options);

    // A retry belongs only to the immediately preceding user turn, never to an older
    // message found by searching the transcript. Unknown outcomes cannot be replayed.
    public static (Message? Request, string? Stop) Resolve(string text, JsonObject? previous)
    {
        if (!IsRetry(text)) return (Parse(text), null);
        var request = Parse(previous?["originalSend"]?.ToString() ?? previous?["shown"]?.ToString() ?? "");
        return previous?["dispatch"]?.ToString() switch
        {
            "Failed" when request != null => (request, null),
            "Sent" => (null, "I already saw that message in the chat. I won’t send a duplicate."),
            "Typed" => (null, "There may be a draft in the message box. Check the chat before sending."),
            "Busy" or "Unconfirmed" or "Started" => (null, "Check the chat first. Repeating that send could create a duplicate."),
            _ when request != null => (null, "I can’t verify what happened to that message. Check the chat before sending again."),
            _ => (null, null)
        };
    }

    public static bool MayPlay(string text) => !IsMessage(text) &&
        Regex.IsMatch(text, Prefix + @"(?:play|listen|resume|put on|throw on|start playing|joue|jouer|mets|mettre|lance|écoute|ecoute|reproduce|pon|spiel|suona|blast|queue up|shgel|tla9|chghl|شغل)\b", Options)
        && !Regex.IsMatch(text, @"\b(?:don['’]?t|do not|never|without|avoid|ne pas)\s+(?:play|start|resume|open|launch)\b", Options);

    internal static bool VideoMatches(string query, string title, string channel)
    {
        static IEnumerable<string> Words(string s) => Regex.Matches(TextFold.Fold(s), @"[\p{L}\p{N}]+")
            .Select(m => m.Value).Where(w => w is not ("the" or "a" or "an" or "of" or "for" or "live" or "stream" or "on" or "youtube"));
        var words = Words(query).Distinct().ToList();
        var actual = Words(title + " " + channel).ToHashSet();
        return words.Count > 0 && words.All(actual.Contains);
    }

    internal static bool TrackMatches(string query, string candidate)
    {
        static string Normalize(string s) => Regex.Replace(TextFold.Fold(s), @"[^\p{L}\p{N}]+", " ").Trim();
        var q = Normalize(query);
        var actual = Normalize(candidate);
        if (q.Length == 0 || candidate.EndsWith('…')) return false;
        if (q == actual) return true;
        var parts = Regex.Split(actual, @"\s+(?:by|par|von|por|di)\s+");
        if (parts.Length != 2) return false;
        return parts[0] == q || q == parts[0] + " " + parts[1] || q == parts[1] + " " + parts[0];
    }

    // A tool payload printed as assistant text never ran.
    public static bool ToolPayload(string text) => Regex.IsMatch(text,
        @"^\s*(?:```(?:json)?\s*)?[\[{]\s*(?:\{\s*)?""(?:action|tool|tool_calls|function|arguments|name)""\s*:", Options);

    internal static string AppKey(string name)
    {
        var key = Regex.Replace(name.Trim().ToLowerInvariant(), @"\.exe$", "");
        return key switch
        {
            "google chrome" => "chrome", "microsoft edge" or "edge" => "msedge",
            "mozilla firefox" => "firefox", "microsoft teams" or "ms-teams" => "teams",
            "file explorer" or "windows explorer" => "explorer", "visual studio code" => "code",
            "spotify music" => "spotify", "telegram desktop" => "telegram",
            _ => key
        };
    }

    public static bool ChangesPc(string tool, string action) => tool switch
    {
        "use_app" => action is not ("look" or "read"),
        "clipboard" => action != "read",
        "do_on_pc" or "open" or "manage_window" or "play_music" or "youtube" or "send_message" or
        "run_powershell" or "write_file" or "create_image" or "undo_last" or "add_note" or "notch_page" or
        "notify" or "learn" or "remember" or "forget" => true,
        _ => false
    };
}
