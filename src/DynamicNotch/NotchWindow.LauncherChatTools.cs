using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Net.Http;
using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Windows;
using DynamicNotch.Services;
using Do = DynamicNotch.Services.LauncherIntent.Do;

namespace DynamicNotch;

/// <summary>
/// What the AI chat can do on the PC: the notch's own commands, files (find, read, list, write), opening things,
/// the clipboard, the web (search and read pages) and the PC's state. Each one is offered to the model only when
/// Preferences allow it (acting on the PC, the web).
/// </summary>
public partial class NotchWindow
{
    // ───────────────────────────── the AI's tools ─────────────────────────────

    static JsonArray? _chatTools;

    static readonly string[] WebToolNames = { "web_search", "read_webpage", "research", "news" };
    static readonly string[] MemoryTools = { "remember", "forget", "learn", "add_note" };

    /// <summary>The tools Preferences allow: acting on the PC, the web, both, or none (then it only talks).</summary>
    JsonArray? ChatToolsFor()
    {
        var list = new JsonArray();
        foreach (var t in ChatTools())
        {
            string name = t?["function"]?["name"]?.ToString() ?? "";
            // reading the notch's own data is always allowed; acting needs "Let it act on your PC"
            bool allowed = name == "notch_data" || (WebToolNames.Contains(name) ? _settings.AiWeb : MemoryTools.Contains(name) ? _settings.AiMemory : _settings.AiTools);
            if (allowed) list.Add(t!.DeepClone());
        }
        return list.Count > 0 ? list : null;
    }

    static JsonArray ChatTools() => _chatTools ??= JsonNode.Parse("""
    [
      {"type":"function","function":{"name":"notch_data","description":"Read what the notch itself knows: 'apps' (how long each app was in front today and yesterday: 'most used app'), 'devices' (battery of the wireless mouse, headset, Bluetooth devices and the PC; what sound plays on), 'calls' (each call's app, who/where, when, how long, and a call happening now), 'reminders', 'timer', 'focus', 'media' (what's playing), 'notifications', 'clipboard' (copy history), 'shelf', 'downloads', 'system' (the PC now and its recent heavy moments), or 'today' (a summary of all of it). Use it for any question about the user's calls, reminders, copies, notifications, music or PC health: never tell the user to go and check.","parameters":{"type":"object","properties":{"what":{"type":"string","description":"today, apps, devices, calls, reminders, timer, focus, media, notifications, clipboard, shelf, downloads, system"},"filter":{"type":"string","description":"Optional words to look for (an app, a name, some text)"}},"required":["what"]}}},
      {"type":"function","function":{"name":"do_on_pc","description":"Do something on this PC, said in plain words the way the notch understands it. Examples: 'volume 30', 'mute', 'brightness 60', 'pause music', 'next song', 'wifi off', 'bluetooth on', 'airplane mode on', 'dark mode on', 'focus for 45 minutes', 'timer 10 min', 'remind me to call mum at 18:00', 'cancel reminders', 'open spotify', 'open spotify and discord', 'close discord', 'youtube lofi beats', 'take a screenshot', 'lock', 'empty recycle bin', 'hide desktop icons', 'sleep', 'shut down in 1 hour'. Several can be joined with 'and'.","parameters":{"type":"object","properties":{"command":{"type":"string","description":"The command in plain English"}},"required":["command"]}}},
      {"type":"function","function":{"name":"find_files","description":"Search the files, folders and apps on this PC by name. Understands filters like 'pdf last week', 'photos from yesterday', 'big files', 'invoice 2025'. Returns paths.","parameters":{"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}}},
      {"type":"function","function":{"name":"read_file","description":"Read a file on this PC: text, Word (.docx), PDF (scanned pages too), Excel (.xlsx: every sheet as rows, formulas shown), PowerPoint (.pptx) or the text in a picture. Returns its text (long files are cut).","parameters":{"type":"object","properties":{"path":{"type":"string","description":"Full path"}},"required":["path"]}}},
      {"type":"function","function":{"name":"list_folder","description":"List what's in a folder: newest first, with sizes. Accepts a full path or 'downloads', 'desktop', 'documents', 'pictures', 'videos', 'music'.","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}},
      {"type":"function","function":{"name":"write_file","description":"Create a file: .docx (Word), .xlsx (Excel), .pptx (PowerPoint), .pdf, or any text file (.txt, .md, .csv, .html, .ics, code...). Office files and PDFs are built from your markdown and come out finished and styled. .docx / .pdf: # Title, then a one-line subtitle, ## and ### headings, short paragraphs, **bold**, *italic*, [text](https://link), - bullets, 1. numbered steps, > a key quote, | tables |, code blocks, [page break] on its own line for a new page. .xlsx: one ## heading per sheet, each with one markdown table (first row = headers); numbers, money, percents and dates (2026-03-01) become real values; formulas start with = and are written as if the header were row 1 and the data started in row 2 (=SUM(B2:B9), =C2*D2); end with a Total row; a line 'chart: column|bar|line|pie|area Title' after a table charts it. .pptx: # Deck title and a subtitle line, then one ## heading per slide with 3-6 short bullets or a small table; a # heading alone is a section slide; put Speaker notes: followed by talking points below each slide when useful. Close with a concrete takeaway. A bare name goes to Documents. mode: create (default, never replaces), append (text files), replace (overwrites; the user is asked).","parameters":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"},"mode":{"type":"string","enum":["create","append","replace"]}},"required":["path","content"]}}},
      {"type":"function","function":{"name":"create_image","description":"Make a picture from a description (saved in Pictures\\Pixo and shown in the chat). Set from_attached to edit or restyle the picture the user attached.","parameters":{"type":"object","properties":{"prompt":{"type":"string","description":"A detailed description: subject, style, colours, framing"},"from_attached":{"type":"boolean"},"shape":{"type":"string","enum":["square","landscape","portrait","wide","tall"]},"filename":{"type":"string","description":"A short descriptive filename. Use .png or .jpg if specified."}},"required":["prompt"]}}},
      {"type":"function","function":{"name":"undo_last","description":"Take back the last thing you did on the PC that can be undone (a file written, a picture made, volume, apps opened or closed, reminders, settings switched, the clipboard...).","parameters":{"type":"object","properties":{"count":{"type":"integer","description":"How many steps back (default 1)"}}}}},
      {"type":"function","function":{"name":"open","description":"Open a file, a folder or a web address with its usual app or the browser.","parameters":{"type":"object","properties":{"target":{"type":"string","description":"A full path or a URL"}},"required":["target"]}}},
      {"type":"function","function":{"name":"read_here","description":"Read what the user is looking at in the window behind the notch: 'page' = the page or document open there (a browser tab as shown, even signed-in pages; Word; Notepad; a PDF), with its address; 'selection' = the text they selected. Use for 'this', 'this page', 'this article', 'summarize this', 'what I selected'.","parameters":{"type":"object","properties":{"what":{"type":"string","enum":["page","selection"]}},"required":["what"]}}},
      {"type":"function","function":{"name":"calendar","description":"The user's calendar (read-only): events of the next days, or those matching a word. For 'my day', 'meetings', 'am I free', 'when is …'.","parameters":{"type":"object","properties":{"days":{"type":"integer","description":"How many days ahead, from today (default 7)"},"search":{"type":"string","description":"Only events with this word"}}}}},
      {"type":"function","function":{"name":"clipboard","description":"Read what's on the clipboard, or put text on it.","parameters":{"type":"object","properties":{"action":{"type":"string","enum":["read","write"]},"text":{"type":"string"}},"required":["action"]}}},
      {"type":"function","function":{"name":"research","description":"Search the web AND read the best pages, in one step: the way to answer any question about facts, current events, prices, people, products, how-tos. Returns numbered sources with their text.","parameters":{"type":"object","properties":{"query":{"type":"string","description":"A precise search query, in the language most likely to find good sources"}},"required":["query"]}}},
      {"type":"function","function":{"name":"news","description":"The latest headlines with their outlet and time: on a subject, or the top stories when the query is empty.","parameters":{"type":"object","properties":{"query":{"type":"string"}}}}},
      {"type":"function","function":{"name":"web_search","description":"A quick web search: titles, links and snippets only (prefer research to actually answer).","parameters":{"type":"object","properties":{"query":{"type":"string"}},"required":["query"]}}},
      {"type":"function","function":{"name":"read_webpage","description":"Read the text of a web page.","parameters":{"type":"object","properties":{"url":{"type":"string"}},"required":["url"]}}},
      {"type":"function","function":{"name":"run_powershell","description":"Run a PowerShell script on this PC and get its output. For anything Windows can do that the other tools don't cover: settings, system info, processes, services, files in bulk, network, apps (winget), registry reads. Prefer one clear script. Risky scripts are shown to the user to approve first.","parameters":{"type":"object","properties":{"script":{"type":"string","description":"PowerShell code"},"why":{"type":"string","description":"In a few words, what it does (shown to the user)"}},"required":["script","why"]}}},
      {"type":"function","function":{"name":"youtube","description":"Find real YouTube videos or live streams (titles, channels, real links) and open the best one. live: true for live streams. open: false to only list them. Use it for any video, clip, stream or 'watch' request. Never write a YouTube link yourself: only links this returns are real.","parameters":{"type":"object","properties":{"query":{"type":"string"},"live":{"type":"boolean"},"open":{"type":"boolean"}},"required":["query"]}}},
      {"type":"function","function":{"name":"play_music","description":"Play a song, artist, album, playlist, podcast or video in one step, and it's checked that it started. where: 'spotify' (opens Spotify on the search and plays the top result), 'youtube' (opens and plays the first video), or empty to pick (Spotify when it's installed). Always use this to play something: never open the app and click through it with use_app.","parameters":{"type":"object","properties":{"query":{"type":"string","description":"What to play, as you'd search it: 'lofi beats', 'Daft Punk Get Lucky', 'chill jazz playlist'"},"where":{"type":"string","enum":["","spotify","youtube","liked"],"description":"liked = the user's Liked Songs / favourites on Spotify (query can be empty)"}},"required":["query"]}}},
      {"type":"function","function":{"name":"see_screen","description":"Take a picture of the whole screen and look at it (what's open, what's shown). Use it whenever the user asks what's on their screen, or you need to see something no tool can read.","parameters":{"type":"object","properties":{}}}},
      {"type":"function","function":{"name":"use_app","description":"Work any open app like a person, with its own buttons, boxes and lists (normal apps, browsers and web-based apps like Discord, Teams, WhatsApp, Spotify, Settings). action: 'look' lists what's on screen in the app, numbered (buttons, text boxes, list items, tabs, links) plus the text shown; 'click' presses one (target = its number from the last look, or its name); 'type' types text (target = the box's number or name, or leave it empty to type where the cursor is); 'keys' presses keys or shortcuts in order (text = 'ctrl+k' or 'ctrl+k, enter'); 'scroll' (text = up or down); 'see' gives you a picture of the window to check with your own eyes; 'focus' brings it to the front. Work in small steps and look or see after each action that changes something.","parameters":{"type":"object","properties":{"app":{"type":"string","description":"The app's name (discord, chrome, spotify, settings...); it must be open"},"action":{"type":"string","enum":["look","click","type","keys","scroll","see","focus"]},"target":{"type":"string","description":"For click/type: the number from the last look, or the name on it"},"text":{"type":"string","description":"For type: the text. For keys: the keys. For scroll: up or down"}},"required":["app","action"]}}},
      {"type":"function","function":{"name":"manage_window","description":"Focus, minimise, maximise, restore or close an app's windows.","parameters":{"type":"object","properties":{"app":{"type":"string","description":"The app's name, e.g. 'chrome', 'word', 'discord'"},"action":{"type":"string","enum":["focus","minimize","maximize","restore","close"]}},"required":["app","action"]}}},
      {"type":"function","function":{"name":"notify","description":"Show a short message on the notch (a pop-up at the top of the screen), e.g. when a long task is done or the user asked to be told something.","parameters":{"type":"object","properties":{"title":{"type":"string","description":"A few words"},"text":{"type":"string","description":"One short line"}},"required":["title"]}}},
      {"type":"function","function":{"name":"recent_notifications","description":"The notifications the PC received lately (app, title, text, time), newest first. For 'what did I miss?' or finding a message.","parameters":{"type":"object","properties":{}}}},
      {"type":"function","function":{"name":"browser_history","description":"What the user downloaded or visited in their browsers (Brave, Chrome, Edge, Vivaldi, Opera; every profile). Use it for 'what did I download', 'that site I visited yesterday', 'find the page about X'.","parameters":{"type":"object","properties":{"kind":{"type":"string","enum":["downloads","visits"]},"browser":{"type":"string","description":"brave, chrome, edge, vivaldi, opera, or any"},"search":{"type":"string","description":"Words to look for in titles, addresses or file names (optional)"},"days":{"type":"integer","description":"How far back, in days (default 7)"}},"required":["kind"]}}},
      {"type":"function","function":{"name":"notch_page","description":"Open the notch on one of its pages: home (music), system (CPU, memory, apps), tools, clipboard (clipboard and files), colors, settings, calls.","parameters":{"type":"object","properties":{"page":{"type":"string"}},"required":["page"]}}},
      {"type":"function","function":{"name":"learn","description":"Save a short lesson about how to get things done on THIS PC or how this user wants them done, after a correction or after finding what works (e.g. 'Spotify here is in French: play buttons are named Lire', 'When the user says the group, they mean the Discord group Sam, Lina, Omar'). One rule, one sentence. Not for facts about the user's life (use remember).","parameters":{"type":"object","properties":{"lesson":{"type":"string"}},"required":["lesson"]}}},
      {"type":"function","function":{"name":"remember","description":"Save something the user wants remembered, right away. kind 'rule': how the user wants you to act from now on (e.g. 'always answer in French', 'never open Edge, use Brave') — it's followed in every chat. kind 'note': something for you to keep and give back later when they say 'remember this' (a note for their Notes page is add_note instead). kind 'fact': a lasting fact about the user (where they work, their editor). Never passwords or card numbers. A task at a time is a reminder (do_on_pc 'remind me to … at …') instead.","parameters":{"type":"object","properties":{"fact":{"type":"string","description":"What to remember, written so it makes sense later on its own"},"kind":{"type":"string","enum":["rule","note","fact"]}},"required":["fact"]}}},
      {"type":"function","function":{"name":"add_note","description":"Add a note to the user's Notes page (the notes they see and edit in the notch). Use it whenever they ask to add, make, write, take or save a note, a list or an idea for themselves. The text is the note itself, without the request words. If they also give a time ('in 10 min', 'at 6', 'tomorrow'), put it in remind_in_words so a reminder is set too.","parameters":{"type":"object","properties":{"text":{"type":"string","description":"The note, as the user would write it"},"remind_in_words":{"type":"string","description":"Optional: when to remind them, in words ('in 10 min', 'at 6pm', 'tomorrow at 9')"}},"required":["text"]}}},
      {"type":"function","function":{"name":"ask_user","description":"Ask the user to choose how to do something, with the few ways Pixo could do it as buttons. Only when the request could clearly be done in different ways with real effects (which person, group, app or account gets a message; delete or move; which file to overwrite; buying or posting), or a detail only they know is missing (who, which one, how much). Never for small talk, facts, how-to questions, or anything you can simply answer or undo. 2 to 4 options, each a short concrete action in the user's language ('Message Alex on Discord', 'Message the group Alex, Lina, Omar'), your best guess first. The tool returns their choice: then do it without asking again.","parameters":{"type":"object","properties":{"question":{"type":"string","description":"One short question"},"options":{"type":"array","items":{"type":"string"},"description":"2-4 short options, best guess first"}},"required":["question","options"]}}},
      {"type":"function","function":{"name":"forget","description":"Forget saved facts about the user that contain these words.","parameters":{"type":"object","properties":{"about":{"type":"string"}},"required":["about"]}}},
      {"type":"function","function":{"name":"pc_status","description":"What's going on on the PC right now: the time, battery, volume, the song playing, the open windows, memory and free disk space, reminders.","parameters":{"type":"object","properties":{}}}}
    ]
    """)!.AsArray();

    async Task<string> RunTool(string name, string argsJson, CancellationToken cancel = default)
    {
        JsonNode? args;
        try { args = JsonNode.Parse(argsJson.Length > 0 ? argsJson : "{}"); } catch { return "Error: the arguments weren't valid JSON."; }
        string Arg(string k) => args?[k]?.ToString() ?? "";
        if (cancel.IsCancellationRequested || _actionStopped) return "Error: this action has stopped. Do not retry.";
        if (args is not JsonObject) return "Error: the action requires named arguments.";
        if (name == "send_message" || UserAskedToSend && CommandScope.ChangesPc(name, Arg("action")))
            return "Error: I couldn’t verify the messaging request. Please specify the app, exact chat name and message. Nothing was sent.";
        if (CommandScope.ChangesPc(name, Arg("action")))
        {
            if (MemoryTools.Contains(name) ? !_settings.AiMemory : !_settings.AiTools) return "Error: this tool is disabled.";
            if ((name == "play_music" || name == "do_on_pc" && CommandScope.MayPlay(Arg("command"))) &&
                !CommandScope.MayPlay(_chatLastUser))
                return "Error: playback was not requested. Do not try another tool.";
            // Only literal local commands bypass review. A generated desktop action may
            // have come from stale history or untrusted content in a tool response.
            if (name is "use_app" or "manage_window" && string.IsNullOrWhiteSpace(Arg("app")))
                return "Error: name the exact app instead of reusing a previous window.";
            bool reviewButton = name == "use_app" && Arg("action") is "click" or "press" or "open" or "select";
            if (!reviewButton && name is ("use_app" or "manage_window" or "open" or "do_on_pc" or "play_music" or "youtube" or "clipboard"
                or "write_file" or "undo_last" or "add_note" or "create_image" or "notify" or "notch_page"))
            {
                string detail = string.Join("\n", args!.AsObject().Select(p => p.Key + ": " + p.Value));
                if (await ConfirmInChat("Review this step · " + name.Replace('_', ' '), detail, cancel, once: true) == 0 ||
                    cancel.IsCancellationRequested) return "The user declined this action. Stop here.";
            }
        }
        switch (name)
        {
            case "do_on_pc": return await ToolDo(Arg("command"), cancel);
            case "find_files": return await ToolFind(Arg("query"));
            case "read_file": return await Task.Run(() => ReadAnyText(ExpandPath(Arg("path"))));
            case "list_folder":
            {
                string dir = ExpandPath(Arg("path"));
                string listing = await Task.Run(() => ListFolder(dir));
                if (Directory.Exists(dir))
                    try
                    {
                        Found(new DirectoryInfo(dir).EnumerateFileSystemInfos().Where(i => (i.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0)
                            .OrderByDescending(i => i.LastWriteTime).Take(6)
                            .Select(i => new ResultCard(i is DirectoryInfo ? "folder" : "file", i.Name, i is FileInfo f ? $"{SystemMonitor.Bytes(f.Length)} · {f.LastWriteTime:d MMM HH:mm}" : $"Folder · {i.LastWriteTime:d MMM}", i.FullName)));
                    }
                    catch { }
                return listing;
            }
            case "write_file": return await WriteFileTool(Arg("path"), Arg("content"), Arg("mode"), cancel);
            case "create_image": return await MakePictureTool(Arg("prompt"), Arg("from_attached").Equals("true", StringComparison.OrdinalIgnoreCase), Arg("shape"), Arg("filename"), cancel);
            case "undo_last":
            {
                int n = Math.Clamp(args?["count"] is JsonValue cv && cv.TryGetValue(out int c) ? c : 1, 1, 10);
                var said = new List<string>();
                for (int i = 0; i < n; i++) { string r = UndoLast(); said.Add(r); if (r == "Nothing to undo.") break; }
                return string.Join("\n", said);
            }
            case "open":
            {
                string t = Arg("target").Trim();
                if (t.Length == 0) return "Error: nothing to open.";
                bool url = Regex.IsMatch(t, @"^(https?|mailto):", RegexOptions.IgnoreCase);
                if (url && !Real(t, Seen(_session))) return "Error: that link wasn't found by a search or given by the user (it may not exist). For videos and streams use the youtube tool; for anything else, research first.";
                string path = url ? t : ExpandPath(t);
                if (!url && !File.Exists(path) && !Directory.Exists(path)) return "Error: not found: " + path;
                // a program or script that isn't an installed app (one in Downloads, on the desktop...): your OK first
                if (!url && RunsCode(path) && !InstalledPlace(path) && _settings.AiAsk != "never"
                    && await ConfirmInChat("Run " + Path.GetFileName(path), path, cancel) == 0)
                    return "The user declined: it was not opened.";
                try
                {
                    Process.Start(new ProcessStartInfo(path) { UseShellExecute = true });
                    if (url)
                    {
                        // ShellExecute can return before a browser window exists or even when
                        // no window appears. Check the same identity that use_app requires.
                        if (DefaultBrowser() is not { } browser)
                            return "Error: Windows received the link, but I couldn’t identify the browser. Check it before retrying.";
                        for (int i = 0; i <= 20; i++)
                        {
                            cancel.ThrowIfCancellationRequested();
                            var windows = ExactWindows(browser);
                            if (windows.Count > 1) return $"Error: More than one {BrowserName(browser)} window is open. I couldn’t verify the target tab.";
                            if (windows.Count == 1)
                                return $"Asked Windows to open {path}. {BrowserName(browser)} has a window, but the page is not confirmed. Check it with use_app look before continuing.";
                            if (i < 20) await Task.Delay(300, cancel);
                        }
                        return $"Error: I couldn’t find a {BrowserName(browser)} window after requesting the link. Check the browser before retrying.";
                    }
                    return "Opened " + path;
                }
                catch (Exception ex) { return "Error: " + ex.Message; }
            }
            case "read_here": return await ReadHere(Arg("what") == "selection" ? "selection" : "page", cancel);
            case "calendar": return await CalendarText(args?["days"] is JsonValue cd && cd.TryGetValue(out int dd) ? dd : 7, Arg("search"));
            case "clipboard":
                if (Arg("action") == "write")
                {
                    try
                    {
                        string? before = Clipboard.ContainsText() ? Clipboard.GetText() : null;
                        Clipboard.SetText(Arg("text"));
                        if (before != null) Undoable("the clipboard", () => { Clipboard.SetText(before); return "The clipboard is back as it was"; });
                        return "Copied to the clipboard.";
                    }
                    catch (Exception ex) { return "Error: " + ex.Message; }
                }
                try { return Clipboard.ContainsText() ? Clipboard.GetText() : "The clipboard has no text."; } catch (Exception ex) { return "Error: " + ex.Message; }
            case "web_search":
            {
                var hits = await WebTools.Search(Arg("query"), 8, cancel);
                // nothing: once more with plainer words (no dates, no punctuation), before giving up
                if (hits.Count == 0 && !cancel.IsCancellationRequested)
                {
                    string plain = Regex.Replace(Regex.Replace(Arg("query"), @"\b(19|20)\d\d\b|\b(today|latest|now|aujourd'hui)\b|[^\p{L}\p{N}\s]", " ", RegexOptions.IgnoreCase), @"\s+", " ").Trim();
                    if (plain.Length > 2 && plain != Arg("query")) { await Task.Delay(800, cancel); hits = await WebTools.Search(plain, 8, cancel); }
                }
                Found(WebCards(hits.Take(5)));
                return hits.Count == 0 ? "No results. Try other words, or research." : string.Join("\n\n", hits.Select((h, i) => $"[{i + 1}] {h.Title}\n{h.Url}\n{h.Snippet}"));
            }
            case "research":
            {
                var (hits, report) = await WebTools.Deep(Arg("query"), cancel);
                Found(WebCards(hits.Take(5)));
                return report;
            }
            case "news":
            {
                var hits = await WebTools.News(Arg("query"), 12, cancel);
                Found(WebCards(hits.Take(6), "news"));
                return hits.Count == 0 ? "No news found." : string.Join("\n", hits.Select((h, i) => $"[{i + 1}] {h.Title} — {h.Snippet}"));
            }
            case "read_webpage":
            {
                string url = Arg("url");
                if (!Uri.TryCreate(url, UriKind.Absolute, out var u) || u.Scheme is not ("http" or "https")) return "Error: not a web address.";
                try
                {
                    var (title, text) = await WebTools.Read(url, 14000, cancel);
                    // a login page, a paywall or a robot check: said plainly, so its menu text isn't taken for the article
                    if (WebTools.Blocked(text)) return $"Error: {WebTools.Domain(url)} showed a login page, paywall or robot check, not the article. Use another source (research or web_search).";
                    Found(new[] { new ResultCard("web", title.Length > 0 ? title : WebTools.Domain(url), WebTools.Domain(url), url) });
                    return (title.Length > 0 ? "# " + title + "\n" : "") + text;
                }
                catch (Exception ex) { return "Error: " + ex.Message; }
            }
            case "pc_status": return PcStatus();
            case "notch_data": return NotchData(Arg("what"), Arg("filter"));
            case "run_powershell": return await RunPowerShell(Arg("script"), Arg("why"), cancel);
            case "manage_window": return await ManageWindow(Arg("app"), Arg("action"), cancel);
            case "use_app": return await UseApp(Arg("app"), Arg("action"), Arg("target"), Arg("text"), cancel);
            case "see_screen":
            {
                var shot = await CaptureScreen();
                if (shot == null) return "Error: couldn't take a picture of the screen.";
                _pendingSight = shot;
                _actUnchecked = false;
                return "A picture of the whole screen comes right after this, as an image: describe what you actually see.";
            }
            case "play_music": return await PlayMusic(Arg("query"), Arg("where"), cancel);
            case "youtube": return await YouTubeTool(Arg("query"), Arg("live").Equals("true", StringComparison.OrdinalIgnoreCase), !Arg("open").Equals("false", StringComparison.OrdinalIgnoreCase), cancel);
            case "notify":
            {
                string title = Arg("title").Trim(), text = Arg("text").Trim();
                if (title.Length == 0) return "Error: a title is needed.";
                ShowOsd("ai", "\uE8BD", null, title.Length > 40 ? title[..40] : title, text.Length > 80 ? text[..80] : text, null, glyphBrush: Frozen(ChatAccent), seconds: 4, force: true, prio: Prio.Normal);
                return "Shown on the notch.";
            }
            case "recent_notifications": return RecentToastsText();
            case "browser_history":
            {
                int days = args?["days"] is JsonValue dv && dv.TryGetValue(out int d) ? d : 7;
                string kind = Arg("kind") == "visits" ? "visits" : "downloads", browser = Arg("browser"), search = Arg("search");
                return await Task.Run(() => BrowserHistory.Query(browser, kind, search, days));
            }
            case "notch_page": return OpenNotchPage(Arg("page"));
            case "learn":
            {
                string kept = AiLearn.Lesson(Arg("lesson"));
                return kept;
            }
            case "remember":
            {
                string kept = AiMemory.Remember(Arg("fact"), Arg("kind") is { Length: > 0 } k ? k : "fact");
                string fact = kept.StartsWith("Remembered: ") ? kept[12..] : "";
                if (fact.Length > 0) Undoable("what it remembered", () => { AiMemory.Remove(fact); return "Forgot it again"; });
                return kept;
            }
            case "forget": return AiMemory.Forget(Arg("about"));
            case "ask_user":
            {
                var (question, options) = ChoiceArgs(args);
                if (options.Count < 2) return "Error: give 2 to 4 options (or just do the one thing that fits)";
                return await AskChoicesInChat(question, options, cancel);
            }
            case "add_note":
            {
                string body = Arg("text").Trim();
                if (body.Length == 0) return "Error: the note is empty";
                string when = Arg("remind_in_words").Trim();
                return await AddNoteFromChat(char.ToUpperInvariant(body[0]) + body[1..], when.Length > 0 ? body + " " + when : null);
            }
        }
        return "Error: there's no tool called " + name;
    }

    /// <summary>The notch's own commands, the same ones the search understands, done at once.</summary>
    async Task<string> ToolDo(string command, CancellationToken cancel = default)
    {
        var list = LauncherIntent.Parse(command, DateTime.Now);
        if (list.Count == 0) return "Not understood as a command. Use the plain forms from the tool's examples, one step at a time.";
        bool asked = Regex.IsMatch(_chatLastUser, @"\b(shut ?down|turn off|power off|restart|reboot|sleep|hibernate|log ?off|sign out)\b", RegexOptions.IgnoreCase);
        var said = new List<string>();
        var undos = new List<Func<string>>();
        foreach (var t in list)
        {
            cancel.ThrowIfCancellationRequested();
            if (t.Kind is Do.Power or Do.Sleep && !asked) { said.Add("Skipped (the user didn't ask to " + (t.Kind == Do.Sleep ? "sleep" : "power off") + ")"); break; }
            if (t.Kind == Do.Reminders)
            {
                said.Add(_reminders.Count == 0 ? "No reminders" : string.Join("; ", _reminders.Select(r => $"{r.Text} at {r.At:ddd d MMM HH:mm}")));
                continue;
            }
            var v = Describe(t);
            if (v.Done) { said.Add(v.Title + ": already so (" + v.Detail + ")"); continue; }
            if (!v.Ready) { said.Add(v.Title + ": couldn't (" + v.Detail + ")"); break; }
            if (t.Kind == Do.Open || t.Kind == Do.Close && t.Op != "force")
            {
                string result = t.Kind == Do.Open ? await OpenForChat(t, undos, cancel)
                    : await ManageWindow(t.Text!, "close", cancel);
                if (result.StartsWith("Error")) { said.Add(v.Title + ": couldn't (" + result[7..] + ")"); break; }
                said.Add(result);
                continue;
            }
            if (t.Kind == Do.Close)
            {
                var wins = ExactWindows(t.Text!);
                if (wins.Count != 1 || !Regex.IsMatch(_chatLastUser, @"\b(?:force[- ]?(?:quit|close)|kill)\b", RegexOptions.IgnoreCase))
                { said.Add("Error: force-quit requires an explicit request for a single exact app."); break; }
                var w = wins[0];
                if (await ConfirmInChat("Force-quit " + w.Name, "Unsaved work will be lost.\n" + w.Path, cancel, once: true) == 0)
                    return "The user declined this action.";
                cancel.ThrowIfCancellationRequested();
                string status = await Execute(t, (w.Hwnd,w.Pid)) ?? "Error: window not found.";
                said.Add(status);
                if (status.StartsWith("Error")) break;
                continue;
            }
            var before = _reminders.ToList();
            var undo = t.Kind == Do.Remind ? null : UndoFor(t, before);
            string? r = await Execute(t);
            if (r?.StartsWith("Error:", StringComparison.Ordinal) == true) { said.Add(r); break; }
            if (t.Kind == Do.Remind) undo = UndoFor(t, before);
            if (undo != null) undos.Add(undo);
            if (t.Kind == Do.Volume) RefreshVolume();
            said.Add("Done: " + (r is { Length: > 0 } ? r : v.Title));
        }
        if (undos.Count > 0) Undoable(command, () => string.Join(" · ", Enumerable.Reverse(undos).Select(u => u())));
        return string.Join("\n", said);
    }

    async Task<string> ToolFind(string query)
    {
        if (query.Trim().Length == 0) return "Error: empty query.";
        EnsureFileIndex();
        var plan = await Task.Run(() => ComputePlan(query, -1, literal: true));
        var entries = plan.Entries.Select(x => (x.E, x.S)).Concat(plan.Files.Select(x => (x.E, x.S)))
            .OrderByDescending(x => x.S).Select(x => x.E).DistinctBy(e => e.Target, StringComparer.OrdinalIgnoreCase).Take(15).ToList();
        Found(entries.Where(e => e.Kind is LauncherIndex.Kind.File or LauncherIndex.Kind.Folder or LauncherIndex.Kind.App && !e.Target.StartsWith("shell:") || e.Kind == LauncherIndex.Kind.App)
            .Take(6).Select(e => new ResultCard(e.Kind == LauncherIndex.Kind.Folder ? "folder" : "file", e.Name, e.Kind == LauncherIndex.Kind.App ? "App" : ParentName(e.Target), e.Target)));
        var lines = entries
            .Select(e =>
            {
                string kind = e.Kind switch { LauncherIndex.Kind.App => "app", LauncherIndex.Kind.Folder => "folder", LauncherIndex.Kind.Setting => "setting", _ => "file" };
                string when = "";
                if (e.Kind is LauncherIndex.Kind.File or LauncherIndex.Kind.Folder && !e.Target.StartsWith("shell:"))
                {
                    var f = FileFacts(e.Target, e.Kind == LauncherIndex.Kind.Folder);
                    if (plan.Filter?.Downloads == true && plan.Files.FirstOrDefault(x => x.E.Target == e.Target).Item is { } download)
                        when = $" · arrived {download.Modified:yyyy-MM-dd HH:mm}";
                    else if (f.When > DateTime.MinValue.AddYears(1)) when = $" · changed {f.When:yyyy-MM-dd HH:mm}";
                    if (f.Size >= 0 && e.Kind == LauncherIndex.Kind.File) when += " · " + SystemMonitor.Bytes(f.Size);
                }
                return $"[{kind}] {e.Name} — {e.Target}{when}";
            }).ToList();
        if (plan.Filter?.Downloads != true && _settings.SearchWholePc && !_fileIndex.Ready) lines.Add("(The notch is still reading the drives: more files may appear later.)");
        return lines.Count == 0 ? "Nothing found." : string.Join("\n", lines);
    }

    /// <summary>
    /// A PowerShell script, run hidden with a time limit; its output (and errors) come back. One that changes things
    /// (deletes, installs, settings, downloads, starting programs...) waits for your OK first, unless Preferences say not to.
    /// </summary>
    static readonly HashSet<string> CodeTypes = new(StringComparer.OrdinalIgnoreCase)
        { ".exe", ".com", ".scr", ".pif", ".bat", ".cmd", ".ps1", ".psm1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh", ".hta", ".msi", ".msp", ".cpl", ".jar", ".reg" }; // (shortcuts aren't here: they're how people open their own apps)

    /// <summary>A file that runs code when it's opened (a program, a script, a shortcut).</summary>
    static bool RunsCode(string path) => File.Exists(path) && CodeTypes.Contains(Path.GetExtension(path));

    /// <summary>Where installed apps live (Program Files, Windows, the user's installed programs, the Start menu).</summary>
    static bool InstalledPlace(string path)
    {
        string full = Path.GetFullPath(path);
        string[] roots =
        {
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
            Environment.GetFolderPath(Environment.SpecialFolder.Windows), Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Microsoft", "WindowsApps"),
            Environment.GetFolderPath(Environment.SpecialFolder.StartMenu), Environment.GetFolderPath(Environment.SpecialFolder.CommonStartMenu),
        };
        return roots.Any(r => r.Length > 0 && full.StartsWith(r.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase));
    }

    /// <summary>Folders where a new file runs by itself or changes the system (autostart, Windows, Program Files).</summary>
    static bool SensitivePlace(string path)
    {
        string full = Path.GetFullPath(path);
        string[] roots =
        {
            Environment.GetFolderPath(Environment.SpecialFolder.Startup), Environment.GetFolderPath(Environment.SpecialFolder.CommonStartup),
            Environment.GetFolderPath(Environment.SpecialFolder.Windows), Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), Environment.GetFolderPath(Environment.SpecialFolder.StartMenu),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "WindowsPowerShell"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "PowerShell"),
        };
        return roots.Any(r => r.Length > 0 && full.StartsWith(r.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase));
    }

    async Task<string> RunPowerShell(string script, string why, CancellationToken cancel)
    {
        if (script.Trim().Length == 0) return "Error: empty script.";
        // typing through PowerShell lands in whatever window is in front: never (send_message and use_app check where they type)
        if (Regex.IsMatch(script, @"SendKeys|SendWait|keybd_event|SendInput|AppActivate|WScript\.Shell", RegexOptions.IgnoreCase))
            return "Error: typing into apps through PowerShell isn't allowed (it can type into the wrong window). Ask for an explicit recipient and message in chat.";
        // Keep the user's command policy for explicit PowerShell requests. Any script
        // the model chose as its own route must be reviewed in full for this step.
        bool generated = !Regex.IsMatch(_chatLastUser, @"\b(?:powershell|pwsh)\b", RegexOptions.IgnoreCase);
        bool ask = NeedsOk(script, out string kinds);
        if (generated || ask)
        {
            int ok = await ConfirmInChat(why.Trim().Length > 0 ? why.Trim() : "Run a command", script, cancel, once: generated);
            if (ok == 0) return "The user declined: it was not run.";
            if (!generated && ok == 2) Trust(kinds);
        }
        if (cancel.IsCancellationRequested) return "Cancelled by the user.";
        return await Task.Run(() =>
        {
            try
            {
                var psi = new ProcessStartInfo("powershell.exe", "-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command -")
                {
                    UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true, CreateNoWindow = true,
                    StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8,
                };
                cancel.ThrowIfCancellationRequested();
                using var p = Process.Start(psi)!;
                using var stop = cancel.Register(() => { try { if (!p.HasExited) p.Kill(entireProcessTree: true); } catch { } });
                p.StandardInput.WriteLine("[Console]::OutputEncoding = [Text.Encoding]::UTF8; $ProgressPreference = 'SilentlyContinue'");
                p.StandardInput.WriteLine(script);
                p.StandardInput.Close();
                var outTask = p.StandardOutput.ReadToEndAsync();
                var errTask = p.StandardError.ReadToEndAsync();
                bool done = p.WaitForExit(25000); // long jobs (installs) are started in the background instead
                if (!done) { try { p.Kill(entireProcessTree: true); } catch { } }
                string output = outTask.Wait(2000) ? outTask.Result : "";
                string errors = errTask.Wait(2000) ? errTask.Result : "";
                var sb = new StringBuilder();
                if (!done) sb.AppendLine("(stopped after 25 s: too slow. For a long job, start it with Start-Process so it runs on its own)");
                sb.AppendLine("Exit code: " + (done ? p.ExitCode.ToString() : "-"));
                if (output.Trim().Length > 0) sb.AppendLine(Cut(output.Trim(), 8000));
                if (errors.Trim().Length > 0) sb.AppendLine("Errors:\n" + Cut(errors.Trim(), 3000));
                if (output.Trim().Length == 0 && errors.Trim().Length == 0) sb.AppendLine("(no output)");
                if (cancel.IsCancellationRequested) return "Cancelled by the user.";
                return (!done || p.ExitCode != 0 || errors.Trim().Length > 0 ? "Error: " : "") + sb.ToString().TrimEnd();
            }
            catch (Exception ex) { return "Error: " + ex.Message; }
        });
    }

    async Task<string> OpenForChat(LauncherIntent.Intent t, List<Func<string>> undos, CancellationToken cancel)
    {
        var names = t.Op == "switch" ? new List<string> { t.Text! } : OpenNames(t.Text!);
        var results = new List<string>();
        foreach (var name in names)
        {
            cancel.ThrowIfCancellationRequested();
            var windows = ExactWindows(name);
            if (windows.Count > 1) return $"Error: several windows match {name}. Please select the one you want.";
            if (windows.Count == 1)
            {
                if (!await Front(windows[0].Hwnd)) return $"Error: couldn't focus {name}.";
                results.Add("Focused " + name);
                continue;
            }
            var entry = ResolveEntry(name);
            if (entry == null || (CommandScope.AppKey(entry.Name) != CommandScope.AppKey(name) && KnownApp(name) == null))
                return $"Error: no exact app match for {name}. Select the item in Search.";
            if (entry.Kind != LauncherIndex.Kind.App)
            {
                if (entry.Kind == LauncherIndex.Kind.File && RunsCode(entry.Target))
                    return $"Error: select the executable in Search to run it.";
                if (!StartTarget(entry.Target)) return $"Error: couldn't open {name}.";
                results.Add("Asked Windows to open " + entry.Name);
                continue;
            }
            if (!StartTarget(entry.Target)) return $"Error: couldn't start {name}.";
            // Only a newly observed, unique window can be closed by this action's Undo.
            for (int i = 0; i < 16 && windows.Count == 0; i++)
            {
                await Task.Delay(200, cancel);
                windows = ExactWindows(name);
            }
            if (windows.Count != 1) return $"Error: asked Windows to start {name}, but couldn’t verify the window.";
            var opened = windows[0];
            undos.Add(() => ExactWindows(name).Any(w => w.Hwnd == opened.Hwnd && w.Pid == opened.Pid) &&
                PostMessage(opened.Hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero) ? "Requested close" : "Original window unavailable");
            results.Add("Opened " + name);
        }
        return results.Count > 0 ? "Done: " + string.Join(", ",results) : "Error: no app specified.";
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern bool IsZoomed(IntPtr hwnd);

    async Task<string> ManageWindow(string app, string action, CancellationToken cancel)
    {
        var wins = ExactWindows(app);
        if (wins.Count != 1) return $"Error: expected one window for {app}, found {wins.Count}.";
        var w = wins[0];
        var hwnd = w.Hwnd;
        cancel.ThrowIfCancellationRequested();
        switch (action)
        {
            case "focus": return await Front(hwnd) ? $"Done: focused {w.Name}" : "Error: focus wasn't confirmed.";
            case "minimize": Interop.Native.ShowWindow(hwnd, 6); break;
            case "maximize": Interop.Native.ShowWindow(hwnd, 3); break;
            case "restore": Interop.Native.ShowWindow(hwnd, 9); break;
            case "close":
                if (!PostMessage(hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero)) return "Error: couldn't request close.";
                break;
            default: return "Error: unknown action " + action;
        }
        for (int i = 0; i < 8; i++)
        {
            await Task.Delay(125, cancel);
            bool visible = IsWindow(hwnd) && Interop.Native.IsWindowVisible(hwnd);
            bool done = action switch
            {
                "close" => !visible,
                "minimize" => visible && Interop.Native.IsIconic(hwnd),
                "maximize" => visible && IsZoomed(hwnd),
                _ => visible && !Interop.Native.IsIconic(hwnd) && !IsZoomed(hwnd)
            };
            if (!done) continue;
            if (action is "minimize" or "maximize")
                Undoable("the window", () =>
                {
                    if (!ExactWindows(app).Any(current => current.Hwnd == hwnd && current.Pid == w.Pid)) return "Window unavailable";
                    Interop.Native.ShowWindow(hwnd, 9);
                    return "Requested restore";
                });
            return $"Done: {action} {w.Name}";
        }
        return $"Error: {action} wasn't confirmed. Check {w.Name} before retrying.";
    }

    static string ExpandPath(string p)
    {
        p = Environment.ExpandEnvironmentVariables(p.Trim().Trim('"'));
        string? special = p.ToLowerInvariant() switch
        {
            "downloads" => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads"),
            "desktop" => Environment.GetFolderPath(Environment.SpecialFolder.Desktop),
            "documents" => Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments),
            "pictures" => Environment.GetFolderPath(Environment.SpecialFolder.MyPictures),
            "videos" => Environment.GetFolderPath(Environment.SpecialFolder.MyVideos),
            "music" => Environment.GetFolderPath(Environment.SpecialFolder.MyMusic),
            _ => null,
        };
        if (special != null) return special;
        if (p.StartsWith("~")) p = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) + p[1..];
        return p;
    }

    static string ReadAnyText(string path)
    {
        if (!File.Exists(path)) return "Error: no such file: " + path;
        if (DocReader.Read(path) is { } office) return office; // PDF, Excel, PowerPoint, pictures (Services/DocReader)
        try
        {
            if (path.EndsWith(".docx", StringComparison.OrdinalIgnoreCase))
            {
                using var zip = ZipFile.OpenRead(path);
                var doc = zip.GetEntry("word/document.xml");
                if (doc == null) return "Error: not a readable Word document.";
                using var r = new StreamReader(doc.Open());
                string xml = r.ReadToEnd();
                xml = Regex.Replace(xml, @"</w:p>", "\n");
                xml = Regex.Replace(xml, @"<w:tab/>", "\t");
                string txt = System.Net.WebUtility.HtmlDecode(Regex.Replace(xml, @"<[^>]+>", ""));
                return Cut(txt, 30000);
            }
            using var fs = File.OpenRead(path);
            var head = new byte[Math.Min(4096, fs.Length)];
            int n = fs.Read(head, 0, head.Length);
            if (head.Take(n).Contains((byte)0) && !(n > 1 && (head[0] == 0xFF && head[1] == 0xFE || head[0] == 0xFE && head[1] == 0xFF)))
                return "This is not a text file (" + Path.GetExtension(path) + ", " + SystemMonitor.Bytes(fs.Length) + "): it can't be read as text.";
            fs.Position = 0;
            using var reader = new StreamReader(fs, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
            var buf = new char[30000];
            int got = reader.ReadBlock(buf, 0, buf.Length);
            string text = new(buf, 0, got);
            return reader.EndOfStream ? text : text + "\n…(the file goes on; only the start was read)";
        }
        catch (Exception ex) { return "Error: " + ex.Message; }
    }

    static string Cut(string s, int max) => s.Length > max ? s[..max] + "\n…(cut)" : s;

    static string ListFolder(string path)
    {
        if (!Directory.Exists(path)) return "Error: no such folder: " + path;
        try
        {
            var dir = new DirectoryInfo(path);
            var items = dir.EnumerateFileSystemInfos().Where(i => (i.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0)
                .OrderByDescending(i => i.LastWriteTime).Take(60)
                .Select(i => i is DirectoryInfo ? $"[folder] {i.Name} · {i.LastWriteTime:yyyy-MM-dd}" : $"{i.Name} · {SystemMonitor.Bytes(((FileInfo)i).Length)} · {i.LastWriteTime:yyyy-MM-dd HH:mm}")
                .ToList();
            return items.Count == 0 ? "The folder is empty." : path + "\n" + string.Join("\n", items);
        }
        catch (Exception ex) { return "Error: " + ex.Message; }
    }

    static string Plain(string html) => System.Net.WebUtility.HtmlDecode(Regex.Replace(html, @"<[^>]+>", "")).Trim();

    string PcStatus()
    {
        var sb = new StringBuilder();
        sb.AppendLine($"Time: {DateTime.Now:dddd d MMMM yyyy HH:mm}");
        if (_power.HasBattery) sb.AppendLine($"Battery: {_power.Percent}%, {_power.Status}{(_power.Saver ? ", saver on" : "")}");
        else sb.AppendLine("Power: mains (no battery)");
        sb.AppendLine($"Volume: {(int)Math.Round(_audio.Volume * 100)}%{(_audio.Muted ? " (muted)" : "")} on {_audio.OutputName}");
        if (_media.Title.Length > 0) sb.AppendLine($"Music: {_media.Title}{(_media.Artist.Length > 0 ? " — " + _media.Artist : "")} ({(_media.IsPlaying ? "playing" : "paused")})");
        var mem = new MemStatus { Length = (uint)System.Runtime.InteropServices.Marshal.SizeOf<MemStatus>() };
        if (GlobalMemoryStatusEx(ref mem)) sb.AppendLine($"Memory: {mem.Load}% used of {mem.Total / 1073741824.0:0.#} GB");
        try
        {
            var sys = new DriveInfo(Path.GetPathRoot(Environment.SystemDirectory)!);
            sb.AppendLine($"Disk {sys.Name.TrimEnd('\\')}: {SystemMonitor.Bytes(sys.AvailableFreeSpace)} free of {SystemMonitor.Bytes(sys.TotalSize)}");
        }
        catch { }
        if (_openWins.Count > 0) sb.AppendLine("Open windows: " + string.Join("; ", _openWins.Take(20).Select(w => $"{w.App}: {w.Title}")));
        if (_reminders.Count > 0) sb.AppendLine("Reminders: " + string.Join("; ", _reminders.Select(r => $"{r.Text} at {r.At:ddd HH:mm}")));
        return sb.ToString().TrimEnd();
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    struct MemStatus { public uint Length, Load; public ulong Total, Avail, TotalPage, AvailPage, TotalVirtual, AvailVirtual, AvailExtended; }
    [System.Runtime.InteropServices.DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx(ref MemStatus m);

    /// <summary>"Discord: click “Start Voice Call”", "Discord: type “hey”", "Discord: looking".</summary>
    static string AppStep(string argsJson)
    {
        try
        {
            var n = System.Text.Json.Nodes.JsonNode.Parse(argsJson);
            string app = n?["app"]?.ToString() ?? "", act = n?["action"]?.ToString() ?? "", target = n?["target"]?.ToString() ?? "", text = n?["text"]?.ToString() ?? "";
            if (app.Length > 0) app = char.ToUpperInvariant(app[0]) + app[1..];
            string what = act switch
            {
                "look" => "looking at it", "see" => "checking it with a picture", "focus" => "bringing it to the front",
                "click" => $"pressing “{target}”", "type" => $"typing “{(text.Length > 40 ? text[..40] + "…" : text)}”",
                "keys" => "pressing " + (text.Length > 0 ? text : target), "scroll" => "scrolling " + (text.Length > 0 ? text : "down"), _ => act,
            };
            return $"{app}: {what}";
        }
        catch { return "Using an app"; }
    }

    static string ToolGlyph(string name) => name switch
    {
        "browser_history" => "\uE774", "notch_page" => "\uE7F4", "notch_data" => "\uE81C", "create_image" => "\uEB9F", "undo_last" => "\uE7A7",
        "run_powershell" => "\uE756", "manage_window" => "\uE737", "use_app" => "\uE7C9", "send_message" => "\uE724", "see_screen" => "\uE7F4", "play_music" => "\uE8D6", "youtube" => "\uE714", "notify" => "\uEA8F", "recent_notifications" => "\uEA8F", "remember" => "\uE8F1", "add_note" => "\uE70B", "learn" => "\uE82F", "forget" => "\uE8F1",
        "do_on_pc" => "\uE945", "find_files" => "", "read_file" => "", "list_folder" => "", "write_file" => "",
        "open" => "\uE8A7", "clipboard" => "\uE77F", "web_search" => "\uE774", "read_webpage" => "\uE774", "research" => "\uE721", "news" => "\uE789", _ => "",
    };

    static string ToolLabel(string name, string argsJson)
    {
        string a = "";
        try
        {
            var n = JsonNode.Parse(argsJson.Length > 0 ? argsJson : "{}");
            a = (n?["command"] ?? n?["what"] ?? n?["page"] ?? n?["query"] ?? n?["path"] ?? n?["target"] ?? n?["url"] ?? n?["fact"] ?? n?["about"] ?? n?["app"] ?? n?["action"])?.ToString() ?? "";
            if (n?["app"] != null && n?["action"] != null) a = $"{n["action"]} {n["app"]}";
        }
        catch { }
        if (a.Length > 60) a = a[..57] + "…";
        return name switch
        {
            "do_on_pc" => a,
            "find_files" => $"Looking for “{a}”",
            "read_file" => "Reading " + Path.GetFileName(a),
            "list_folder" => "Looking in " + a,
            "write_file" => "Writing " + Path.GetFileName(a),
            "open" => "Opening " + a,
            "clipboard" => a == "write" ? "Copying to the clipboard" : "Reading the clipboard",
            "web_search" => a.Length == 0 ? "Searching the web" : $"Searching the web for “{a}”",
            "research" => $"Researching “{a}”",
            "news" => a.Length > 0 ? $"Reading the news on “{a}”" : "Reading today's headlines",
            "read_webpage" => "Reading " + (Uri.TryCreate(a, UriKind.Absolute, out var u) ? u.Host : a),
            "pc_status" => "Checking the PC",
            "browser_history" => "Reading your browser's history",
            "notch_data" => "Reading the notch: " + a,
            "create_image" => "Making a picture",
            "undo_last" => "Undoing",
            "notch_page" => "Opening the notch: " + a,
            "run_powershell" => Why(argsJson),
            "manage_window" => "Window: " + a,
            "use_app" => AppStep(argsJson),
            "send_message" => System.Text.Json.Nodes.JsonNode.Parse(argsJson) is { } sm && sm["app"]?.ToString() is { Length: > 0 } app
                ? (sm["to"]?.ToString() is { Length: > 0 } t ? string.Format(Loc.T("Message to {0} on {1}"), t, app) : app)
                : Loc.T("Chat message"),
            "see_screen" => "Looking at your screen",
            "youtube" => System.Text.Json.Nodes.JsonNode.Parse(argsJson) is { } yn ? $"YouTube{(yn["live"]?.ToString() == "true" ? " live" : "")}: “{yn["query"]}”" : "YouTube",
            "play_music" => System.Text.Json.Nodes.JsonNode.Parse(argsJson) is { } pn ? $"Playing “{pn["query"]}”{(pn["where"]?.ToString() is { Length: > 0 } w ? " on " + char.ToUpperInvariant(w[0]) + w[1..] : "")}" : "Playing",
            "notify" => "Notifying on the notch",
            "recent_notifications" => "Reading your notifications",
            "remember" => "Remembering: " + a,
            "add_note" => "Adding a note: " + a,
            "ask_user" => "Asking you",
            "learn" => "Learned: " + a,
            "forget" => "Forgetting: " + a,
            _ => name,
        };
    }

    static string Why(string argsJson)
    {
        try
        {
            var n = JsonNode.Parse(argsJson.Length > 0 ? argsJson : "{}");
            string why = n?["why"]?.ToString() ?? "";
            if (why.Length > 0) return why.Length > 60 ? why[..57] + "…" : why;
            string first = (n?["script"]?.ToString() ?? "").Split('\n')[0];
            return "PowerShell: " + (first.Length > 48 ? first[..45] + "…" : first);
        }
        catch { return "PowerShell"; }
    }

    static string ToolOutcome(string result)
    {
        if (result.StartsWith("Error")) return "failed";
        if (result.StartsWith("The user declined") || result.StartsWith("Not run") || result.StartsWith("Cancelled")) return "not run";
        if (result.Contains("\nError:") || result.Contains(": couldn't") || result.Contains("isn't confirmed") || result.Contains("Skipped (") || result.Contains("couldn't be started") || result.Contains("didn't load")) return "didn't work";
        string first = result.Split('\n')[0];
        if (first.StartsWith("Done: ")) return first[6..];
        return first.StartsWith("Not understood") || first.Contains("couldn't") ? "didn't work" : "done";
    }
}
