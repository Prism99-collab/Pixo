using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Automation;
using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

/// <summary>
/// Flow, call and AI replies share one dispatch gate. Only type in an identified empty
/// composer, then recheck its focus and the exact draft before pressing Enter.
/// An app accepting Enter is not evidence of delivery.
/// </summary>
public partial class NotchWindow
{
    enum SendResult { Sent, Unconfirmed, Typed, Copied, Failed, Busy }

    static string ChatAppKey(string app)
    {
        string a = app.ToLowerInvariant();
        foreach (var k in new[] { "discord", "slack", "teams", "whatsapp", "telegram", "signal", "messenger", "zoom", "skype" })
            if (a.Contains(k)) return k;
        return a;
    }

    /// <summary>What's typed in Discord's quick switcher: the plain name (its search reads no "@" or "#"); a channel without its server.</summary>
    static string DiscordQuery(string who)
    {
        string t = who.Trim();
        if (t.StartsWith('#')) t = Regex.Split(t, @"\s*[,(|]\s*")[0];
        return t.Trim().TrimStart('@', '#', '~').Trim();
    }

    // How Discord's quick switcher names each result (read through accessibility, in the languages Discord speaks most):
    // "alex, User, alex_92" a person (name, then username) · "Alex, Lina, Omar, Group Message" a group ·
    // "general, Text Channel, Server" a channel · "…, Server" · "Star Racer Game Profile Desktop" a game
    static readonly Regex SwitcherPerson = new(@"^(?<n>.+?), (?:User|Utilisateur|Usuario|Usuário|Benutzer|Utente|Gebruiker|Użytkownik|Kullanıcı|Пользователь|Uživatel|Användare|Bruger|Bruker|Käyttäjä)(?:, (?<u>.+))?$", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    static readonly Regex SwitcherGroup = new(@"^(?<n>.+), (?:Group Message|Group DM|Message de groupe|MP de groupe|Mensaje de grupo|Mensagem de grupo|Gruppennachricht|Messaggio di gruppo|Groepsbericht|Wiadomość grupowa|Grup Mesajı|Групповое сообщение)$", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    static readonly Regex SwitcherChannel = new(@"^#?(?<n>.+?), (?:Text Channel|Channel|Salon textuel|Salon|Canal de texto|Canal|Textkanal|Kanal|Canale testuale|Canale|Tekstkanaal|Kanał tekstowy|Metin Kanalı|Текстовый канал)(?:, (?<server>.+))?$", RegexOptions.IgnoreCase | RegexOptions.Compiled);

    sealed record DiscordHit(Point At, string Handle);

    async Task<(Point? At,string Recipient)> DiscordResultAsync(IntPtr hwnd, string who, bool assistant,
        Func<bool> present, CancellationToken cancel)
    {
        var target = DiscordQuery(who);
        bool channel = who.StartsWith('#'), group = !channel && target.Contains(',');
        bool Same(string value) => ChatGuard.SameName(value,target);
        Task<List<DiscordHit>> Read() => InspectChat(() =>
        {
            var options = new List<DiscordHit>();
            foreach (var (el,kind,name) in Elements(hwnd, fullNames:true))
            {
                if (kind is not ("list item" or "data item") || !el.Cached.IsEnabled) continue;
                string handle = "";
                if (channel)
                {
                    var c = SwitcherChannel.Match(name);
                    if (!c.Success || !Same(c.Groups["n"].Value) ||
                        !ChatGuard.SameName(c.Groups["server"].Value,ChatGuard.Destination(who).Server ?? "")) continue;
                }
                else if (group)
                {
                    var g = SwitcherGroup.Match(name);
                    if (!g.Success || !Same(g.Groups["n"].Value)) continue;
                }
                else
                {
                    var p = SwitcherPerson.Match(name);
                    if (!p.Success) continue;
                    handle = p.Groups["u"].Value.Trim().TrimStart('@');
                    if (!Same(handle) && (who.StartsWith('@') || !Same(p.Groups["n"].Value))) continue;
                }
                var r = el.Cached.BoundingRectangle;
                if (!r.IsEmpty) options.Add(new(new Point(r.Left + r.Width/2,r.Top + r.Height/2),handle));
            }
            return options;
        }, new List<DiscordHit>());

        for (int i = 0; i < 3 && present(); i++)
        {
            var hits = await Read();
            if (hits.Count == 0) { await Task.Delay(350, cancel); continue; }
            if (hits.Count == 1) return (hits[0].At,who);
            // Resolve duplicate names locally. Re-read positions and handles after the
            // choice, as the quick switcher can reorder or close while Pixo has focus.
            if (!assistant || channel || group || _chatStack == null || !present()) break;
            var labels = ChatGuard.Handles(hits.Select(h => h.Handle));
            if (labels.Count == 0) break;
            if (!ChatOnScreen) ReopenChat();
            var selected = await AskChoicesInChat("Which Discord account should receive this message?",labels,cancel,explicitChoice:true);
            if (!labels.Contains(selected) || cancel.IsCancellationRequested || !await Front(hwnd) || !present()) break;
            if (!await SearchFocused(hwnd,target)) break;
            var current = (await Read()).Where(h => "@"+h.Handle == selected).ToList();
            return (current.Count == 1 ? current[0].At : null,selected);
        }
        return (null,who);
    }

    /// <summary>The app's main window, in front: restored if it was minimized, started (or brought back from the tray) if no window was showing.</summary>
    async Task<IntPtr> AppWindowAsync(string app, string key, Func<bool>? ready = null)
    {
        IntPtr Find()
        {
            if (ready == null) return FindUiWindow(key);
            var windows = RunningWindows(key).Where(w => ChatGuard.AppProcess(key,
                System.IO.Path.GetFileNameWithoutExtension(w.Path))).ToList();
            return windows.Count == 1 ? windows[0].Hwnd : IntPtr.Zero;
        }
        var hwnd = Find();
        bool waking = false;
        if (hwnd == IntPtr.Zero)
        {
            // closed to the tray, or not running: starting it brings its window back
            if (ready != null)
            {
                if (!ready() || RunningWindows(key).Count != 0) return IntPtr.Zero;
                // Never use fuzzy launcher ranking or the web to choose a messaging app.
                var targets = _index.Entries.Where(e => e.Kind == LauncherIndex.Kind.App &&
                    (e.Name.Equals(key, StringComparison.OrdinalIgnoreCase) ||
                    CommandScope.AppKey(e.Name) == key))
                    .Select(e => e.Target).Distinct(StringComparer.OrdinalIgnoreCase).Take(2).ToList();
                if (targets.Count != 1) return IntPtr.Zero;
                if (!StartTarget(targets[0])) return IntPtr.Zero;
            }
            else try { await ToolDo("open " + app); } catch { }
            for (int i = 0; i < 40 && hwnd == IntPtr.Zero; i++)
            {
                await Task.Delay(250);
                if (ready != null && !ready()) return IntPtr.Zero;
                hwnd = Find();
            }
            waking = true;
        }
        if (hwnd == IntPtr.Zero) return IntPtr.Zero;
        waking |= IsIconic(hwnd);
        if (!await Front(hwnd)) return IntPtr.Zero;
        // a window coming back from the taskbar or the tray needs a moment before it takes keys (they'd be lost)
        await Task.Delay(waking ? 1100 : 300);
        return hwnd;
    }

    static bool AtChat(IntPtr hwnd) => hwnd != IntPtr.Zero && GetForegroundWindow() == hwnd;

    // UI Automation queries run off the dispatcher. Never queue clicks or keys on
    // the worker: a timed out provider could otherwise act minutes later.
    static async Task<T> InspectChat<T>(Func<T> read, T fallback)
    {
        try { return await Limited(read, fallback, 3); }
        catch { return fallback; }
    }

    static string? DraftOf(AutomationElement el)
    {
        if (el.Current.IsPassword || !el.Current.IsEnabled) return null;
        if (el.TryGetCurrentPattern(ValuePattern.Pattern, out var value) && value is ValuePattern v && !v.Current.IsReadOnly)
            return v.Current.Value;
        if (el.TryGetCurrentPattern(TextPattern.Pattern, out var text) && text is TextPattern t)
            return t.DocumentRange.GetText(32768);
        return null;
    }

    static bool FocusInside(IntPtr hwnd, AutomationElement el)
    {
        if (!AtChat(hwnd) || !el.Current.HasKeyboardFocus) return false;
        var root = AutomationElement.FromHandle(hwnd);
        for (AutomationElement? current = el; current != null; current = TreeWalker.RawViewWalker.GetParent(current))
            if (Automation.Compare(root, current)) return true;
        return false;
    }

    static Task<bool> SearchFocused(IntPtr hwnd, string expected) => InspectChat(() =>
    {
        var el = AutomationElement.FocusedElement;
        return el != null && FocusInside(hwnd, el) &&
            (SearchBoxName.IsMatch(el.Current.Name ?? "") || Regex.IsMatch(el.Current.Name ?? "", @"^(where would you like to go|quick switcher|jump to|où (?:veux-tu|voulez-vous|souhaites-tu|souhaitez-vous) aller|aller à|sélecteur rapide)", RegexOptions.IgnoreCase))
            && ChatGuard.MatchesDraft(DraftOf(el), expected);
    }, false);

    sealed record Composer(AutomationElement Element, Point Center, string? Draft, int Matches);
    static Task<Composer?> ComposerAsync(IntPtr hwnd, string key, string? who, string text, bool focused)
        => InspectChat<Composer?>(() =>
        {
            if (!AtChat(hwnd) || !GetWindowRect(hwnd, out var wr)) return null;
            double w = wr.Right - wr.Left, h = wr.Bottom - wr.Top;
            var els = Elements(hwnd, fullNames: true);
            var fields = els.Where(e => e.Kind is "edit" or "document" && MessageBoxName.IsMatch(e.Name)
                && e.El.Cached.IsEnabled && e.El.Cached.BoundingRectangle is var r
                && r.Height < h * .4 && r.Width > w * .08 && r.Top > wr.Top + h * .35
                && r.Left >= wr.Left && r.Right <= wr.Right && r.Bottom <= wr.Bottom).ToList();
            if (fields.Count != 1) return null;
            var (el, _, label) = fields[0];
            if (focused && !FocusInside(hwnd, el)) return null;
            var r = el.Cached.BoundingRectangle;
            if (who != null)
            {
                string title = WindowTitle(hwnd);
                if (who == "myself" && key == "discord") return null;
                if (!ChatGuard.ComposerMatches(label, who, key)) return null;
                if (key == "discord")
                {
                    if (!ChatGuard.DiscordConversation(title, label, who)) return null;
                }
                else
                {
                    var name = Regex.Replace(label, @"^(message|send a message to|envoyer un message à|reply to)\s+", "", RegexOptions.IgnoreCase);
                    bool named = name != label && ChatGuard.Recipient(key, name, who);
                    bool header = els.Any(e => e.Kind is "text" or "button" or "header" or "heading"
                        && e.El.Cached.BoundingRectangle is var b && b.Top < wr.Top + h * .20
                        && b.Left > wr.Left + w * .23 && ChatGuard.Recipient(key, e.Name, who));
                    string first = Regex.Split(Regex.Replace(title, @"^\(\d+\)\s*", ""), @"\s+[|\-–—]\s+")[0];
                    if (!named && !header && !ChatGuard.Recipient(key, first, who)) return null;
                }
            }
            string line = Regex.Replace(text, @"\s+", " ");
            int matches = els.Count(e => e.Kind is "text" or "list item" && e.Name == line
                && e.El.Cached.BoundingRectangle.Bottom <= r.Top);
            return new Composer(el, new Point(r.Left + r.Width / 2, r.Top + r.Height / 2), DraftOf(el), matches);
        }, null);

    static Task<Point?> ChatRow(IntPtr hwnd, string key, string who) => InspectChat<Point?>(() =>
    {
        if (!AtChat(hwnd) || !GetWindowRect(hwnd, out var wr)) return null;
        var rows = Elements(hwnd, fullNames: true).Where(e =>
            e.Kind is "list item" or "tree item" or "data item" or "hyperlink" &&
            ChatGuard.Recipient(key, e.Name, who) && e.El.Cached.IsEnabled).ToList();
        if (rows.Count != 1) return null;
        var b = rows[0].El.Cached.BoundingRectangle;
        if (b.IsEmpty || b.Width <= 0 || b.Height <= 0 || b.Left < wr.Left || b.Right > wr.Right ||
            b.Top < wr.Top || b.Bottom > wr.Bottom) return null;
        return new Point(b.Left + b.Width / 2, b.Top + b.Height / 2);
    }, null);

    bool _dispatching;
    async Task<SendResult> DispatchAsync(Func<Task<SendResult>> action)
    {
        if (_dispatching) return SendResult.Busy;
        _dispatching = true;
        try { return await action(); }
        catch (OperationCanceledException) { return SendResult.Failed; }
        catch (Exception ex) { AppLog.Write("chat dispatch: " + ex.GetType().Name); return SendResult.Failed; }
        finally { _dispatching = false; }
    }

    async Task<SendResult> SendToChatAsync(string app, string who, string text, CancellationToken stop = default, bool assistant = false, Func<bool>? active = null)
    {
        string key = ChatAppKey(app);
        bool Ready() => !stop.IsCancellationRequested && (active?.Invoke() ?? true);
        SendResult Fallback() => assistant || !Ready() ? SendResult.Failed : CopyInstead(text);
        if (!Ready() || who.Trim().Length == 0 || who.Any(char.IsControl) || string.IsNullOrWhiteSpace(text)) return SendResult.Failed;
        if (key is not ("discord" or "whatsapp" or "slack" or "teams" or "telegram" or "signal" or "messenger" or "skype"))
            return Fallback();
        var hwnd = await AppWindowAsync(key, key, Ready);
        if (!Ready() || !AtChat(hwnd)) return Fallback();
        GetWindowThreadProcessId(hwnd, out uint pid);
        if (!ChatGuard.AppProcess(key, System.IO.Path.GetFileNameWithoutExtension(ProcessPathById(pid)))) return Fallback();
        bool Present() => Ready() && AtChat(hwnd) && GetWindowThreadProcessId(hwnd, out uint current) != 0 && current == pid;
        if (!Present()) return Fallback();
        ReleaseHeldKeys();
        if (key == "discord" && who.TrimStart().StartsWith('#') && ChatGuard.Destination(who).Server == null)
            return Fallback();
        bool already = await ComposerAsync(hwnd, key, who, text, false) != null;
        if (!already && key == "discord" && ChatGuard.DiscordTitle(WindowTitle(hwnd), who))
            already = true; // already at the target, wait for the composer instead of opening search
        // Some clients expose a list of conversations but no safe search shortcut.
        // Select only a unique fully visible row. ComposeAsync rechecks the header,
        // focus and draft independently before any text is typed.
        if (!already && (who == "myself" || key is "telegram" or "signal" or "messenger" or "skype"))
        {
            var row = await ChatRow(hwnd, key, who);
            if (row is not { } point || !Present()) return Fallback();
            Click((int)point.X, (int)point.Y);
            await Task.Delay(500, stop);
        }
        else if (!already && key is "discord" or "slack" or "whatsapp" or "teams")
        {
            if (!Present()) return Fallback();
            PressCombo(key == "whatsapp" ? "ctrl+f" : "ctrl+k");
            await Task.Delay(180, stop);
            string query = key == "discord" ? DiscordQuery(who) : who.TrimStart('@', '#');
            if (query.Length == 0) return Fallback();
            for (int i = 0; i < 9 && Present() && !await SearchFocused(hwnd, ""); i++)
                await Task.Delay(150, stop);
            if (!Present() || !await SearchFocused(hwnd, "") || !Present()) return Fallback();
            TypeText(query);
            await Task.Delay(700, stop);
            Point? spot;
            if (key == "discord") (spot,who) = await DiscordResultAsync(hwnd,who,assistant,Present,stop);
            else spot = await ChatRow(hwnd, key, who);
            if (spot is not { } at || !await SearchFocused(hwnd, query) || !Present()) return Fallback();
            Click((int)at.X, (int)at.Y);
            await Task.Delay(600, stop);
        }
        if (!Present()) return Fallback();
        return await ComposeAsync(hwnd, key, who, text, Present, Fallback);
    }

    static async Task<SendResult> ComposeAsync(IntPtr hwnd, string key, string? who, string text, Func<bool> ready, Func<SendResult> fallback)
    {
        var initial = await ComposerAsync(hwnd, key, who, text, false);
        for (int i = 0; initial == null && i < 5 && ready(); i++)
        {
            await Task.Delay(180);
            if (ready()) initial = await ComposerAsync(hwnd, key, who, text, false);
        }
        if (initial == null || !ChatGuard.MatchesDraft(initial.Draft, "") || !ready()) return fallback();
        Click((int)initial.Center.X, (int)initial.Center.Y);
        await Task.Delay(160);
        var target = await ComposerAsync(hwnd, key, who, text, true);
        if (target == null || !ChatGuard.MatchesDraft(target.Draft, "") || !ready()) return fallback();
        if (!await InspectChat(() => Automation.Compare(initial.Element, target.Element), false) || !ready()) return fallback();
        // One input batch keeps a long Unicode message contiguous. Read it back before submitting.
        var keys = new List<In>();
        foreach (char c in text.ReplaceLineEndings("\n"))
        {
            if (c == '\n') keys.AddRange([InKey(0x10, false), InKey(0x0D, false), InKey(0x0D, true), InKey(0x10, true)]);
            else if (char.IsControl(c)) return fallback();
            else { keys.Add(InKey(0, false, true, c)); keys.Add(InKey(0, true, true, c)); }
        }
        if (!ready() || keys.Count == 0) return fallback();
        uint written = SendInput((uint)keys.Count, keys.ToArray(), System.Runtime.InteropServices.Marshal.SizeOf<In>());
        if (written == 0) return fallback();
        if (written != keys.Count) return SendResult.Typed;
        await Task.Delay(230);
        var current = await ComposerAsync(hwnd, key, who, text, true);
        if (current == null || !ChatGuard.MatchesDraft(current.Draft, text) ||
            !await InspectChat(() => Automation.Compare(target.Element, current.Element), false) || !ready()) return SendResult.Typed;
        if (SendInput(2, [InKey(0x0D, false), InKey(0x0D, true)], System.Runtime.InteropServices.Marshal.SizeOf<In>()) != 2)
            return SendResult.Unconfirmed;
        for (int attempt = 0; attempt < 4; attempt++)
        {
            await Task.Delay(450);
            if (!ready()) break;
            var after = await ComposerAsync(hwnd, key, who, text, false);
            if (after != null && ChatGuard.Confirmed(current.Matches, after.Matches, after.Draft)) return SendResult.Sent;
        }
        return SendResult.Unconfirmed;
    }

    (string Who, string App, DateTime At) _ringWho;
    string? _callPlace;

    /// <summary>
    /// The conversation the call is in, learned once at its start and kept (the window may show other chats later):
    /// the caller from the ringing notification when it rang just before, else the call window's title in its first
    /// seconds ("@alex - Discord" → "@alex", "Call with Sam | Microsoft Teams" → "Sam").
    /// </summary>
    async void LearnCallPlace(CallState call)
    {
        _callPlace = null;
        string? ring = (DateTime.UtcNow - _ringWho.At).TotalSeconds < 90 && ChatAppKey(_ringWho.App) == ChatAppKey(call.Name) && _ringWho.Who.Length > 1
            && !string.Equals(_ringWho.Who, _ringWho.App, StringComparison.OrdinalIgnoreCase) ? _ringWho.Who : null;
        // Discord shows the call's own conversation as you join it: its title is the surest name (the one who rang a
        // group call is a person, and their DM is not the group's chat). The others: who rang, else the title.
        bool titleFirst = ChatAppKey(call.Name) == "discord";
        if (!titleFirst) _callPlace = ring;
        foreach (int wait in new[] { 250, 1200, 3000 })
        {
            if (_callPlace != null) break;
            await Task.Delay(wait);
            if (!ReferenceEquals(_call, call)) return;
            var hwnd = await Task.Run(() => CallWindow(call, meetOnly: false));
            if (!ReferenceEquals(_call, call)) return;
            if (hwnd != IntPtr.Zero && PlaceFromTitle(WindowTitle(hwnd), ChatAppKey(call.Name)) is { } place) _callPlace = place;
        }
        _callPlace ??= ring;
        AppLog.Write("call place: " + (_callPlace != null ? "known" : "unknown"));
    }

    /// <summary>The conversation named in a chat app's window title, or null when the title doesn't name one.</summary>
    static string? PlaceFromTitle(string title, string key)
    {
        title = Regex.Replace(title.Trim(), @"^\(\d+\)\s*", ""); // "(2) …" unread counts
        var parts = Regex.Split(title, @"\s+[|\-–—]\s+").Select(p => p.Trim()).Where(p => p.Length > 0).ToList();
        if (key == "discord")
        {
            if (parts.FirstOrDefault(p => p.StartsWith('@') || p.StartsWith('#')) is { } named) return named; // a DM or a channel
            // a group DM: "Alex, Lina, Omar - Discord" (its title is only the group and the app: a server's has "| Server")
            if (parts.Count == 2 && parts[1].Equals("Discord", StringComparison.OrdinalIgnoreCase)
                && !Regex.IsMatch(parts[0], @"^(friends|discord|nitro|shop|message requests|discover|library|home|settings|amis|boutique|accueil|paramètres)$", RegexOptions.IgnoreCase))
                return parts[0];
            return null; // "Friends", "Discord", a voice channel's view: not a place to write
        }
        string appWords = @"\b(microsoft teams|teams|whatsapp|telegram|slack|skype|signal|messenger|zoom( meeting)?|google meet|meet|viber)\b";
        string callWords = @"\b(voice call|video call|call with|calling|call|appel( vidéo)?( avec)?|llamada( con)?|anruf( mit)?|huddle|meeting|réunion)\b";
        foreach (var p in parts)
        {
            string q = Regex.Replace(Regex.Replace(p, appWords, "", RegexOptions.IgnoreCase), callWords, "", RegexOptions.IgnoreCase).Trim(' ', ':', '·', '-', '|');
            if (q.Length is >= 2 and <= 40 && !Regex.IsMatch(q, @"^\d+[:.]\d+$")) return q; // (not a timer)
        }
        return null;
    }

    async Task<SendResult> SendToCallChatAsync(CallState call, string text)
    {
        bool Active() => ReferenceEquals(call, _call);
        if (!Active()) return SendResult.Failed;
        string? app = CallKeys.AppOf(call.Key, call.Name);
        if (app is "zoom" or "meet" && await CallShortcutAsync(CallKeys.Act.Chat, keepFocus: true))
        {
            await Task.Delay(500);
            var hwnd = await Task.Run(() => CallWindow(call, meetOnly: app == "meet"));
            string title = WindowTitle(hwnd);
            bool Present() => Active() && AtChat(hwnd) && WindowTitle(hwnd) == title;
            if (!Present() || app == "meet" && !title.Contains("Meet", StringComparison.OrdinalIgnoreCase)) return SendResult.Failed;
            return await ComposeAsync(hwnd, app, null, text, Present, () => Active() ? CopyInstead(text) : SendResult.Failed);
        }
        if (!Active()) return SendResult.Failed;
        return _callPlace is { } place
            ? await SendToChatAsync(call.Name, place, text, active: Active)
            : CopyInstead(text);
    }

    SendResult CopyInstead(string text)
    {
        _ignoreClipboardUntil = DateTime.UtcNow.AddMilliseconds(600);
        try { Clipboard.SetText(text); return SendResult.Copied; }
        catch { return SendResult.Failed; }
    }

    static void ReleaseHeldKeys()
    {
        foreach (ushort k in new ushort[] { 0x11, 0x10, 0x12, 0x5B, 0x5C })
            if ((GetAsyncKeyState(k) & 0x8000) != 0) Send(InKey(k, true));
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern short GetAsyncKeyState(int key);

    /// <summary>What happened, said in the notch (a sent one with a little "sent" tick).</summary>
    void SaySent(SendResult r, string app, string who)
    {
        switch (r)
        {
            case SendResult.Sent:
                FeelSound(Sfx.Cue.Done);
                ShowOsd("sent", "", null, string.Format(Loc.T("Sent to {0}"), who), app, null, glyphBrush: Green, seconds: 2.2, prio: Prio.High, force: true, motion: Motion.None);
                break;
            case SendResult.Copied:
                ShowOsd("copied", "", null, Loc.T("Copied, not sent"), Loc.T("Check the chat before pasting"), null, glyphBrush: Blue, seconds: 3.5, prio: Prio.High, force: true);
                break;
            case SendResult.Unconfirmed:
                ShowOsd("sent", "", null, Loc.T("Send unconfirmed"), Loc.T("Check the chat before retrying"), null, glyphBrush: Blue, seconds: 3.5, prio: Prio.High, force: true);
                break;
            case SendResult.Busy:
                ShowOsd("sent", "", null, Loc.T("Already sending"), app, null, glyphBrush: Blue, seconds: 2, prio: Prio.High, force: true);
                break;
            case SendResult.Typed:
                ShowOsd("sent", "", null, string.Format(Loc.T("Typed in {0}"), app), Loc.T("Review the draft before sending"), null, glyphBrush: Blue, seconds: 3.2, prio: Prio.High, force: true, motion: Motion.None);
                break;
            case SendResult.Failed:
                ShowOsd("sent", "", null, Loc.T("Didn't send"), Loc.T("Check the app and try again"), null, glyphBrush: Red, seconds: 2.6, prio: Prio.High, force: true, motion: Motion.Shake);
                break;
        }
    }

    // ───────────── smart replies ─────────────

    readonly Dictionary<string, List<string>> _replyIdeas = new();

    /// <summary>Three short replies that fit the message (in its language and tone), from the AI; cached per message.</summary>
    readonly Dictionary<string, Task<List<string>>> _replyAsking = new();

    Task<List<string>> ReplyIdeasAsync(string id, string app, string who, string messages, CancellationToken stop)
    {
        if (_replyIdeas.TryGetValue(id, out var have)) return Task.FromResult(have);
        if (_replyAsking.TryGetValue(id, out var running)) return running; // the card was redrawn while they were coming
        var t = AskReplyIdeasAsync(id, app, who, messages, stop);
        _replyAsking[id] = t;
        _ = t.ContinueWith(_ => Dispatcher.BeginInvoke(() => _replyAsking.Remove(id)));
        return t;
    }

    async Task<List<string>> AskReplyIdeasAsync(string id, string app, string who, string messages, CancellationToken stop)
    {
        var list = new List<string>();
        try
        {
            PrepareAi();
            if (!OpenRouter.HasKey || OpenRouter.LoadKey() is not { } key) return list;
            var msgs = new JsonArray
            {
                new JsonObject { ["role"] = "system", ["content"] = "You suggest quick replies to a chat message. Give exactly 3 different short replies (2 to 9 words each) the user could send back: in the message's language and tone (casual stays casual), natural, like a person texting, varied (e.g. a yes, a not now, a question back). No numbering, no quotes, no emojis unless the message has them. One reply per line, nothing else." },
                new JsonObject { ["role"] = "user", ["content"] = $"On {app}, {who} wrote:\n{messages}" },
            };
            OpenRouter.ChatRequest.Value = false;
            var turn = await OpenRouter.Stream(key, ChatModel, msgs, null, _ => { }, null, stop, 0.7, "low");
            foreach (var line in turn.Text.Split('\n'))
            {
                string t = Regex.Replace(line, @"^\s*(?:[-*•]|\d+[.)])\s*", "").Trim().Trim('"', '“', '”');
                if (t.Length is > 0 and <= 80) list.Add(t);
                if (list.Count == 3) break;
            }
        }
        catch { }
        if (list.Count > 0)
        {
            if (_replyIdeas.Count >= 64) _replyIdeas.Remove(_replyIdeas.Keys.First());
            _replyIdeas[id] = list;
        }
        return list;
    }
}
