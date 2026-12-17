using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>One short-lived, local exchange. Only the user's own turns can fill these fields.
/// A clarification or correction always shows a fresh preview before it can be sent.</summary>
internal static class MessageDialogue
{
    internal sealed record Draft(string App, string To, string Body, bool Web = false);
    internal sealed record Turn(Draft? Pending = null, CommandScope.Message? Send = null, string? Reply = null);
    const RegexOptions Opt = RegexOptions.IgnoreCase | RegexOptions.CultureInvariant;
    const string Apps = @"(?:whats\s*app|discord|(?:microsoft\s+)?teams|slack|telegram|signal|(?:facebook\s+)?messenger|skype)";
    const string NamedApp = @"(?<app>" + Apps + @")\b(?<web>\s+web)?";
    const string Prep = @"(?:on|in|via|using|through|over|sur|dans|f)";
    const string Verb = @"(?:send|message|text|msg|dm|tell|ping|reply|envoie|envoyer|dis|sift|b3at)";
    const string Noun = @"(?:(?:a|an|the|un|une)\s+)?(?:note(?:\s+message)?|message|msg|text|dm)";
    const string Lead = @"^(?:(?:hey\s+pixo[ ,]+|please\s+|pls\s+|(?:can|could|would|will)\s+(?:you|u)\s+|i\s+(?:want|need)\s+(?:you|u)\s+to\s+|peux-tu\s+|tu peux\s+))*";
    static readonly Regex Start = new(Lead + @"(?:(?:(?:open|launch|go to|ouvre)\s+|" + Prep + @"\s+)?" + NamedApp +
        @"(?:\s*,\s*|\s+)(?:(?:and|then|and then|et)\s+)?)?(?<verb>" + Verb + @")\b\s*(?<rest>[\s\S]*)$", Opt);
    static readonly Regex BodyStart = new(@"(?:\s*:\s*|\s+(?:saying|that says|that|disant|with the message|here is (?:it|the message))\s*:?\s*|\s+(?=[""“]))", Opt);
    static readonly Regex Correction = new(@"^(?:(?:no|actually|instead|sorry)[, ]+)?(?:not\s+" + Apps + @"[, ]+)?(?:(?:it['’]?s|i meant|use|switch to|on|via|in)\s+)?" +
        NamedApp + @"(?:\s+instead)?(?:(?:\s*[:,]\s*|\s+to\s+)(?<name>[^:\r\n]*))?[.!?]*$", Opt);
    static readonly Regex Confirm = new(@"^(?:yes|yeah|yep|ok(?:ay)?|confirm|go ahead|oui|نعم|(?:(?:yes|yeah|ok(?:ay)?)[, ]+)?(?:please\s+)?(?:now\s+)?send(?: (?:it|that|the message|me a message|a message))?(?: to (?:him|her|them|myself))?(?: as i told (?:u|you))?(?: now| please)?)\s*[.!]*$", Opt);

    internal static bool SendFollowUp(string text) => !Begins(text) && Confirm.IsMatch(text.Trim()) &&
        Regex.IsMatch(text, @"\b(?:send|confirm)\b", Opt);

    static string App(Match m) => m.Groups["app"].Value.ToLowerInvariant() switch
    {
        string a when a.StartsWith("whats") => "whatsapp",
        string a when a.EndsWith("teams") => "teams",
        string a when a.EndsWith("messenger") => "messenger",
        var a => a
    };
    internal static string Display(string app) => app switch
    {
        "whatsapp" => "WhatsApp", "" => "", _ => char.ToUpperInvariant(app[0]) + app[1..]
    };

    static string Name(string name)
    {
        name = name.Trim().TrimEnd('.', '!', '?').Trim();
        if (Regex.IsMatch(name, @"^(?:me|my\s*self[e]?|my own number|my own chat|moi[- ]même|moi|نفسي)$", Opt)) return "myself";
        if (name.Length is 0 or > 100 || name.Any(char.IsControl) || name.EndsWith('…') ||
            Regex.IsMatch(name, @"\b(and|or|everyone|here|them|him|her|it|me|also|then|to|instead|saying|please|myself)\b|[;&:<>""“”]|^[~]|^[@#]$", Opt) ||
            (name.StartsWith('#') && string.IsNullOrWhiteSpace(ChatGuard.Destination(name).Server))) return "";
        return name;
    }
    static string Literal(string body)
    {
        body = body.Trim();
        if (body.Length >= 2 && (body[0], body[^1]) is ('"', '"') or ('“', '”') or ('\'', '\'')) body = body[1..^1];
        return body.Any(c => char.IsControl(c) && c is not ('\r' or '\n')) ? "" : body;
    }

    // This predicate also keeps drafts out of launcher search providers.
    internal static bool Begins(string text)
    {
        var s = text.Trim();
        if (s.Length == 0 || !char.IsLetter(s[0])) return false;
        var m = Start.Match(s);
        if (!m.Success || Regex.IsMatch(s, Lead + @"(?:tell\s+(?:me|us|a story)|message\s+history|text\s+size)\b", Opt)) return false;
        if (m.Groups["app"].Success || Regex.IsMatch(s, @"\b" + Apps + @"\b", Opt)) return true;
        return Regex.IsMatch(s, Lead + @"(?:(?:send|envoie)\s+(?:" + Noun + @"\b|[""“]|to\b)|(?:message|text|dm|msg|tell)\s+.+?(?:\s*:|\s+saying\b))", Opt);
    }

    static Turn Review(Draft draft)
    {
        string app = Display(draft.App);
        string question = draft.App.Length == 0 ? "Which messaging app should I use?"
            : draft.To.Length == 0 ? $"Who should receive this on {app}? Give the exact chat name, or say “myself”."
            : draft.Body.Length == 0 ? $"What should the message on {app} say?"
            : draft.Web ? $"I can’t verify a recipient in {app} Web. Say “use {app}” to review it for the desktop app, or “cancel”."
            : $"Send to {(draft.To == "myself" ? "yourself" : draft.To)} on {app}?\n\n{draft.Body}\n\nReply “send it” to confirm, change a detail, or say “cancel”.";
        return new(draft, Reply: question);
    }

    static Turn Begin(string s)
    {
        var start = Start.Match(s);
        if (!start.Success) return new(Reply: "Which app and recipient do you mean? Include the message you want to send.");
        string app = App(start);
        bool web = start.Groups["web"].Success;
        string rest = start.Groups["rest"].Value.Trim();
        // Quoted or short unquoted text before the destination, e.g. send "hi" to Mia via Signal.
        var first = Regex.Match(rest, @"^(?<body>[""“].+?[""”]|[^\r\n:]+?)\s+to\s+(?<who>[^:\r\n]+?)(?:\s+" + Prep + @"\s+" + NamedApp + @")?$", Opt);
        if (first.Success && !Regex.IsMatch(first.Groups["body"].Value, "^" + Noun + "$", Opt) &&
            !Regex.IsMatch(first.Groups["body"].Value, @"\b(?:saying|that|disant|to)\b", Opt) &&
            !Regex.IsMatch(first.Groups["body"].Value, @"^(?:a |the )?(?:file|photo|video|attachment|email|link|picture)\b", Opt) &&
            !Regex.IsMatch(first.Groups["body"].Value, @"\b" + Apps + @"\b", Opt))
        {
            if (app.Length > 0 && App(first).Length > 0 && app != App(first))
                return new(Reply: "I found two apps. Please repeat the request with just one.");
            if (App(first).Length > 0) app = App(first);
            return Review(new(app, Name(first.Groups["who"].Value), Literal(first.Groups["body"].Value), web || first.Groups["web"].Success));
        }
        var split = BodyStart.Match(rest);
        string target = split.Success ? rest[..split.Index] : rest;
        string body = split.Success ? Literal(rest[(split.Index + split.Length)..]) : "";
        // "a WhatsApp message to Sam", "a message on Teams to Sam",
        // "Sam a Telegram message", and the usual trailing "on <app>".
        target = Regex.Replace(target, @"^" + Noun + @"\s+(?=" + Prep + @"\s+" + Apps + @"\b)", "", Opt);
        target = Regex.Replace(target, @"^(?:a|an)\s+(?=" + Apps + @"\b)", "", Opt);
        var embedded = Regex.Match(target, @"\s+(?:a\s+)?" + NamedApp + @"\s+" + Noun + @"$", Opt);
        var platform = embedded.Success ? embedded : Regex.Match(target, @"^(?:(?:" + Prep + @"\s+)?" + NamedApp + @"(?:\s+|$))|(?:\s+" + Prep + @"\s+" + NamedApp + @"\s*$)", Opt);
        if (platform.Success)
        {
            if (app.Length != 0 && app != App(platform)) return new(Reply: "I found two apps. Please repeat the request with just one.");
            app = App(platform);
            web |= platform.Groups["web"].Success;
            target = target.Remove(platform.Index, platform.Length).Trim();
        }
        target = Regex.Replace(target, @"^" + Noun + @"(?:\s+|$)", "", Opt);
        target = Regex.Replace(target, @"^(?:to|à)\s+", "", Opt);
        target = Regex.Replace(target, @"\s+" + Noun + @"(?:\s+here is it)?$", "", Opt);
        if (Regex.IsMatch(target, @"^(?:a |the )?(?:file|photo|attachment|video|email|picture)\b", Opt))
            return new(Reply: "I can only send plain text here. Nothing was sent.");
        return Review(new(app, Name(target), body, web));
    }

    internal static Turn? Read(string text, Draft? pending)
    {
        string s = text.Trim();
        if (pending != null)
        {
            if (Regex.IsMatch(s, @"^(?:no|no thanks|cancel|stop|never mind|nevermind|forget it|don['’]?t send(?: it)?|annule|لا)[.!]*$", Opt))
                return new(Reply: "Cancelled. Nothing was sent.");
            if ((Confirm.IsMatch(s) && !Begins(s) && pending.Body != "") || CommandScope.IsRetry(s))
            {
                if (pending.App == "" || pending.To == "" || pending.Body == "" || pending.Web) return Review(pending);
                if (CommandScope.IsRetry(s)) return Review(pending);
                return new(Send: new(pending.App, pending.To, pending.Body));
            }
            // While waiting for the literal body, "hello" or "play music" is text,
            // not a greeting, an app command or permission to send.
            if (pending is { Body: "", App.Length: > 0, To.Length: > 0 } && !s.StartsWith('/') &&
                !Regex.IsMatch(s, @"^(?:(?:no|actually)[, ]+|use |switch to |to |change |i meant )", Opt))
                return Review(pending with { Body = Literal(s) });
            var app = Correction.Match(s);
            if (app.Success && !Start.IsMatch(s))
            {
                string name = app.Groups["name"].Value.Trim();
                return Review(pending with { App = App(app), Web = app.Groups["web"].Success,
                    To = name.Length == 0 ? pending.To : Name(name) });
            }
            var who = Regex.Match(s, @"^(?:(?:no|actually)[, ]+)?(?:to\s+|recipient[: ]\s*|change (?:it|the recipient) to\s+|send (?:it|that) to\s+|i meant\s+)(?<who>.+)$", Opt);
            if (who.Success)
            {
                string name = who.Groups["who"].Value.Trim();
                var on = Regex.Match(name, @"\s+" + Prep + @"\s+" + NamedApp + @"\s*$", Opt);
                if (on.Success) return Review(pending with { App = App(on), Web = on.Groups["web"].Success, To = Name(name[..on.Index]) });
                return Review(pending with { To = Name(name) });
            }
            var edit = Regex.Match(s, @"^(?:say\b|make it say\b|change (?:the )?(?:text|message) to\b|message:|text:|body:)\s*(?<text>[\s\S]+)$", Opt);
            if (edit.Success) return Review(pending with { Body = Literal(edit.Groups["text"].Value) });
        }
        if (Begins(s))
        {
            // The original exact, single-turn format is already an explicit send.
            if (CommandScope.Parse(s) is { } exact && !Regex.IsMatch(exact.To, @"\b(?:my\s*self[e]?|a note|a message|web|a file)\b", Opt))
                return new(Send: exact);
            return Begin(s);
        }
        if (pending == null && SendFollowUp(s)) return new(Reply: "I don’t have a current draft. Please give me the app, recipient and message.");
        if (pending == null || s.Length == 0 || s.StartsWith('/') ||
            Regex.IsMatch(s, @"^(?:what|why|how|where|when|who|open|play|search|launch|remind|show|find|hello|hey)\b", Opt)) return null;
        if (pending.App == "") return Review(pending);
        if (pending.To == "") return Review(pending with { To = Name(s) });
        if (pending.Body == "") return Review(pending with { Body = Literal(s) });
        return null;
    }
}
