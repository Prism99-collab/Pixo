using System.IO;

namespace DynamicNotch.Services;

/// <summary>
/// Tells a real call from things that only look like one. A call notice is short and shaped like one: it begins
/// with "Incoming call…", or it says "&lt;who&gt; is calling you" / "&lt;who&gt; started a call" where &lt;who&gt; is the
/// notification's own sender or the app. A friend writing "who is calling you lol" is a message, not a ring.
/// A calling app is known by its program's own name, never by the folder it sits in.
/// </summary>
public static class CallText
{
    const StringComparison Ic = StringComparison.OrdinalIgnoreCase;

    // a notice that begins with these ("Incoming voice call", "Incoming call from Alex")
    static readonly string[] Starts =
    {
        "incoming call", "incoming voice call", "incoming video call", "incoming audio call",
        "appel entrant", "appel vocal entrant", "appel vidéo entrant", "llamada entrante", "chiamata in arrivo",
        "eingehender anruf", "chamada recebida", "مكالمة واردة", "مكالمة صوتية واردة", "مكالمة فيديو واردة",
    };

    // a notice that ends with these, after who is calling ("Alex is calling you", "alex started a call.")
    static readonly string[] Ends =
    {
        "is calling you", "is calling", "wants to call you", "started a call", "started a video call",
        "vous appelle", "a démarré un appel", "a lancé un appel", "a commencé un appel", "te está llamando",
        "inició una llamada", "ha iniziato una chiamata", "hat einen anruf gestartet", "iniciou uma chamada", "يتصل بك",
    };

    /// <summary>A call that is over or was missed: a message, not a ring.</summary>
    public static readonly string[] Over = { "missed", "manqué", "perdida", "persa", "verpasst", "فائتة", "ended", "terminé", "a duré", "lasted" };

    // apps whose use of the microphone means "a call" (by the program's name: Discord, DiscordPTB, ms-teams, Zoom...)
    static readonly string[] Apps = { "discord", "teams", "zoom", "slack", "skype", "whatsapp", "telegram", "signal", "webex", "messenger", "viber", "element" };
    static readonly string[] Browsers = { "chrome", "msedge", "brave", "firefox", "opera", "vivaldi", "arc" };

    /// <summary>Does this notification announce a call? Its title, or one line of its text, must be a call notice.</summary>
    public static bool IsNotice(string? title, string? body, string? app)
    {
        string all = $"{title} {body}";
        if (Over.Any(w => all.Contains(w, Ic))) return false;
        if (IsLine(title, title, app)) return true;
        foreach (var line in (body ?? "").Split('\n'))
            if (IsLine(line, title, app)) return true;
        return false;
    }

    /// <summary>One line: is it a call notice? (The title and the app say who may be named in it.)</summary>
    public static bool IsLine(string? line, string? title, string? app)
    {
        string s = Trim(line);
        if (s.Length == 0 || s.Length > 64 || s.Contains('?')) return false; // a long line or a question is a message that mentions a call
        if (Starts.Any(w => s.StartsWith(w, Ic))) return true;
        string t = Trim(title), a = (app ?? "").Trim();
        foreach (var w in Ends)
        {
            if (!s.EndsWith(w, Ic)) continue;
            string who = s[..^w.Length].Trim();
            if (who.Length == 0 || who.Length > 40) return false;
            // the line is the title itself, the sender is who's calling, or the notice comes from the app (Teams: "Alex is calling you")
            return string.Equals(s, t, Ic) || string.Equals(who, t, Ic) || t.StartsWith(who + " ", Ic) || t.StartsWith(who + "(", Ic)
                || t.Length == 0 || a.Length > 0 && (t.Contains(a, Ic) || a.Contains(t, Ic));
        }
        return false;
    }

    static string Trim(string? s) => (s ?? "").Trim().TrimEnd('.', '…', '!', ' ', ' ').Trim();

    /// <summary>A web browser (Meet, Teams on the web...), by its program.</summary>
    public static bool IsBrowser(string path) => Browsers.Contains(Name(path).ToLowerInvariant());

    /// <summary>
    /// A calling app (or a browser), by its program's own name: a user or a folder called "Zoom" or "Signal" doesn't
    /// make every program in it a calling app, nor does ZoomIt (a screen tool that records the microphone).
    /// </summary>
    public static bool IsCallProgram(string key)
    {
        string name = Name(key);
        if (name.StartsWith("zoomit", Ic)) return false;
        return Apps.Any(x => name.Contains(x, Ic)) || IsBrowser(key);
    }

    // a path's program name; a Store package's name as it is ("MSTeams_8wekyb3d8bbwe")
    static string Name(string key) => key.Contains('\\') ? Path.GetFileNameWithoutExtension(key) : key;
}
