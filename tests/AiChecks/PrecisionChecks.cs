using DynamicNotch.Services;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

internal static class PrecisionChecks
{
    internal static void Run(Action<bool, string> check)
    {
        const string ask = "tell alex in discord : hello from the studio";
        var expected = new CommandScope.Message("discord", "alex", "hello from the studio");
        check(CommandScope.Parse(ask) == expected, "message preserves recipient and body");
        check(CommandScope.Parse("please send a message to @Zoë on Discord: Bonjour 🙂\nça va?") ==
            new CommandScope.Message("discord", "@Zoë", "Bonjour 🙂\nça va?"), "unicode message and two lines");
        check(CommandScope.Parse("Message #work (Studio) on Discord: 10:02")?.To == "#work (Studio)", "qualified Discord channel");
        check(CommandScope.Parse("message alex in discord: play music on Spotify")?.Body == "play music on Spotify", "body is literal");
        check(CommandScope.Parse("dm sam via slack: don't play this")?.Body == "don't play this", "negation in the body");
        foreach (string blocked in new[] { "don't " + ask, "draft: " + ask, "how do I " + ask, "tell alex on Discord:", "tell #work in discord: hello", "tell him in discord: xyz", "tell Lee and Sam in discord: hi" })
            check(CommandScope.Parse(blocked) == null, "no implicit send: " + blocked);
        check(CommandScope.Parse("tell alex on discord that I’ll arrive at 6:30")?.Body == "I’ll arrive at 6:30", "literal that clause");
        check(CommandScope.Parse("send “hey” to alex via discord")?.Body == "hey", "quoted body before recipient");
        check(CommandScope.Parse("send a file to alex via discord") == null, "never turn a file into a text message");
        foreach (var q in new[]{"tell me about Discord", "message history on Slack", "text size in Teams"})
            check(!CommandScope.IsMessage(q) && !ChatGuard.SendRequested(q), "question is not an outbound message");
        check(ChatGuard.AppProcess("discord","Discord") && ChatGuard.AppProcess("teams","ms-teams") &&
            !ChatGuard.AppProcess("discord","DiscordHelper") && !ChatGuard.AppProcess("discord","chrome") &&
            !ChatGuard.AppProcess("slack",null), "require actual chat app process");
        check(CommandScope.ToolPayload("```json\n{\"action\":\"play\"}\n```") && !CommandScope.ToolPayload("Finished"), "tool-shaped text was never executed");
        check(!CommandScope.MayPlay("tell alex in discord: play music") && !CommandScope.MayPlay("why did you play music") &&
            CommandScope.MayPlay("play No Surprises on Spotify"), "playback must be requested directly");
        check(CommandScope.VideoMatches("moon landing live","Moon Landing","Archive") &&
            !CommandScope.VideoMatches("moon landing","moon phases","Archive") &&
            !CommandScope.VideoMatches("live","misleading result","Archive"), "require actual terms for video playback");
        check(CommandScope.AppKey("Microsoft Edge") == "msedge" &&
            CommandScope.AppKey("Chrome.exe") == "chrome" && CommandScope.AppKey("ChromeHelper") != "chrome",
            "specific browser and helper are distinct");
        var prev = new JsonObject { ["shown"] = ask, ["dispatch"] = "Failed" };
        check(CommandScope.Resolve("try again",prev) == (expected,null), "retry retains only the failed send");
        foreach (string state in new[] { "Started", "Busy", "Typed", "Unconfirmed", "Sent", "unknown" })
        {
            prev["dispatch"] = state;
            check(CommandScope.Resolve("retry!",prev) is { Request:null, Stop:not null }, "never repeat " + state);
        }
        check(CommandScope.Resolve("try again",null).Request == null, "no cross-session retry");
        check(!CommandScope.MayPlay(ask) && !CommandScope.MayPlay("try again") && !CommandScope.MayPlay("don't play music") &&
            CommandScope.MayPlay("play Night Drive on Spotify"), "no playback from another intent");
        check(CommandScope.TrackMatches("Night Drive", "Night Drive by Lumen Coast") &&
            !CommandScope.TrackMatches("Night Drive", "Night Drive Remix by Someone") &&
            !CommandScope.TrackMatches("Night Drive", "Night Driver"), "music requires title boundaries");
        check(ChatGuard.DiscordConversation("alex - Discord","Message @alex","alex") &&
            !ChatGuard.DiscordConversation("alex - Discord","Message @alex2","alex") &&
            !ChatGuard.DiscordConversation("alex - Discord","Message","alex"), "require explicit DM composer without @ in title");

        var exact = new LauncherIndex.Entry("Résumé.pdf","D:/Résumé.pdf",LauncherIndex.Kind.File,null);
        var fuzzy = new LauncherIndex.Entry("Resume.pdf Reader","reader",LauncherIndex.Kind.App,null);
        double Rank(LauncherIndex.Entry e, double bonus) => LauncherIndex.Ranked(e,"resume.pdf",LauncherIndex.Score("resume.pdf",e),bonus);
        check(Rank(exact,0) > Rank(fuzzy,900),"exact file beats habitual partial app");
        var app = new LauncherIndex.Entry("Discord","app",LauncherIndex.Kind.App,null);
        check(LauncherIndex.Score("dicord",app) >= 330, "a typo is more specific than scattered letters");
        check(LauncherIndex.Score("zzz",app) == 0, "no match for unrelated input");
        check(GoogleSearch.ForQuery("https://www.google.com/search?hl=en&q=A%2BB+music","A+B music"), "search keeps plus signs distinct from spaces");
        check(!GoogleSearch.ForQuery("https://www.google.com/search?q=previous","current") &&
            !GoogleSearch.ForQuery("https://consent.google.com/search?q=current","current") &&
            !GoogleSearch.ForQuery("https://www.google.com/search?q=current&q=previous","current"), "ignore stale or ambiguous search pages");
        var hits = WebTools.Relevant("gpt cost", [
            new("Breaking news","https://example.org/b","misc"),
            new("unrelated","https://example.org/c","spotted"),
            new("unrelated","https://example.org/d","today"),
            new("GPT cost","https://example.org/report",""),
            new("GPT cost","https://example.org/report#top",""),
            new("GPT cost","file:///local","")]);
        check(hits.Count == 1 && hits[0].Title == "GPT cost","retain a relevant lower result and drop unrelated duplicates");

        check(ChatGuard.Handles(["ava","ava_two"]).SequenceEqual(["@ava","@ava_two"]), "distinct handles offered for a duplicate name");
        check(ChatGuard.Handles(["ava","AVA"]).Count == 0 && ChatGuard.Handles(["ava",""]).Count == 0 &&
            ChatGuard.Handles(["ava","ben","cal","dee","eve"]).Count==0,"no incomplete or ambiguous username choices");
        foreach (var label in new[]{"Message","Envoyer un message à","Enviar mensaje a","Nachricht an","Messaggio a"})
            check(ChatGuard.DiscordConversation("Alex - Discord",label+" @Alex","Alex") &&
                !ChatGuard.DiscordConversation("@Alex - Discord",label+" @Other","Alex"), "localized exact recipient "+label);

        var history = JsonNode.Parse("""
            [{"role":"assistant","tool_calls":[{"id":"a"},{"id":"b"},{"id":"c"},{"id":"d"},{"id":"e"},{"id":"f"}]},
             {"role":"tool","tool_call_id":"b","content":"Error: missing file"},
             {"role":"tool","tool_call_id":"a","content":"Done: Opened"},
             {"role":"tool","tool_call_id":"c","content":"Not run: stopped"},
             {"role":"tool","tool_call_id":"e","content":"Done: requested","stepState":"Stopped"},
             {"role":"tool","tool_call_id":"f","content":"The user declined"},
             {"role":"user","content":"again"},
             {"role":"assistant","tool_calls":[{"id":"d"}]},
             {"role":"tool","tool_call_id":"d","content":"Done: second turn"}]
            """)!.AsArray();
        var replay = ChatSteps.Replay(history, 0).ToArray();
        check(replay.Select(r => r.State).SequenceEqual(new[]{ChatStepResult.Succeeded, ChatStepResult.Failed,
            ChatStepResult.Skipped, ChatStepResult.Unknown, ChatStepResult.Stopped, ChatStepResult.Declined}),
            "replay by ID within turn, including missing and saved stopped states");
        check(replay[0].Detail=="Opened" && ChatSteps.Replay(history,7).Single().Detail=="second turn","reused IDs across turns");
        history.Add(history[8]!.DeepClone());
        check(ChatSteps.Replay(history,7).Single().State==ChatStepResult.Unknown,"duplicate results cannot confirm a step");
        check(ChatSteps.Evaluate("Cancelled by the user.")==ChatStepResult.Stopped &&
            ChatSteps.Evaluate("…(shortened when saved)")==ChatStepResult.Unknown &&
            ChatSteps.Evaluate("")==ChatStepResult.Unknown,"interrupted or missing results stay unconfirmed");
        check(ChatSteps.MessageState("Unconfirmed") == ChatStepResult.Unknown &&
            ChatSteps.MessageState("Started", true) == ChatStepResult.Unknown,
            "no proof of delivery stays unconfirmed, even when cancelled");
        check(ChatSteps.MessageState("Sent") == ChatStepResult.Succeeded &&
            ChatSteps.MessageState("Typed") == ChatStepResult.Draft &&
            ChatSteps.MessageState("Failed") == ChatStepResult.Failed, "delivery, draft and failure are distinct");
        check(ChatSteps.MessageState("Busy") == ChatStepResult.Skipped &&
            ChatSteps.MessageState(null) == ChatStepResult.Skipped &&
            ChatSteps.MessageState("Failed", true) == ChatStepResult.Stopped, "blocked retries cannot show a second confirmation");
        var language = Loc.Lang;
        try
        {
            foreach (var lang in new[] { "fr", "ar" })
            {
                Loc.Set(lang);
                var labels = new[] { "Home", "All pages", "Page bar", "Show all icons", "Restore custom", "Customize bar",
                    "Done", "Close", "Completed", "Failed", "Not run", "Check draft", "Unconfirmed" };
                check(labels.All(label => Loc.T(label) != label && Loc.T(label).Length > 0), $"localized picker and results in {lang}");
                check(Loc.Rtl == (lang == "ar") && string.Format(Loc.T("Message to {0} on {1}"), "Sam", "Discord").Contains("Sam"),
                    $"direction and recipient formatting in {lang}");
            }
        }
        finally { Loc.Set(language); }
        ConversationChecks(check);
        var journal = new ActionJournal();
        for(int i=0;i<52;i++) journal.Add("send_message","private-body",false,false,"Unconfirmed");
        journal.Add("private-command","private-error",false,true);
        check(journal.Latest.Count()==50 && journal.Latest.First().Status=="Stopped" &&
            journal.Latest.Last().Status=="Check chat", "bounded chronological activity");
        check(!JsonSerializer.Serialize(journal.Latest).Contains("private"),"activity contains no raw data");
        journal.Add("do_on_pc","",true,false,args:"""{"command":"volume 30"}""");
        check(journal.Latest.First().Title=="Volume","specific action label without arguments");
        journal.Add("send_message","",true,false,"Sent","""{"app":"discord","to":"private-user"}""");
        check(journal.Latest.First().Title=="Message · discord" && !JsonSerializer.Serialize(journal.Latest).Contains("private"),"only app shown in the journal");
        journal.Add("send_message","Error: I won’t send a duplicate.",false,false);
        check(journal.Latest.First().Status=="Skipped","rejected retry is not a new delivery");
        journal.Clear();
        check(!journal.Latest.Any(),"clear activity");

        check(Spending.TryLimit("1,25",out var limit) && limit == 1.25m && Spending.TryLimit("0",out _)
            && !Spending.TryLimit("1.002",out _) && !Spending.TryLimit("-5",out _),"validate spending thresholds");
        var date = new DateTime(2026,4,27);
        var costs = Spending.Calculate([new("test","unit",date,10,1m,5,5,0,0),
            new("test","unit",date,11,null,6,5,0,0),new("test","unit",new DateTime(2026,4,1),20,2m,20,0,0,0),
            new("test","unit",new DateTime(2026,3,31),40,99m,40,0,0,0)],date);
        check(costs.Day.Usd==1m && costs.Day.Missing && costs.Month.Usd==3m && costs.Month.Tokens==41,"calendar budgets and partial prices");
        check(Spending.Due(1m,costs.Day,"now","before") && !Spending.Due(1m,costs.Day,"now","now")
            && !Spending.Due(0,costs.Day,"now","") && !Spending.Due(2m,costs.Day,"now",""),"one alert per period");
        check(Spending.Start(date,true)==new DateTime(2026,4,1) && Spending.Start(date,false)==date.AddDays(-6)
            && Spending.Start(new DateTime(2027,1,1),true)==new DateTime(2026,12,26),"budget window preserves weekly data across year");

        foreach(uint dpi in new uint[]{96,120,144,168,192,240,96})
        {
            var frame = DisplayPlacement.Frame(-1920,-1080,1920,440,272,0,dpi);
            check(frame.Left*2+frame.Width == -1920 && frame.Top == -1080 && frame.Height==272*dpi/96 &&
                frame.Width==440*dpi/96, "monitor transition "+dpi);
        }
        var (downloadName,downloadFilter) = SearchFilter.Parse("the PDF I downloaded yesterday",date);
        check(downloadName=="" && downloadFilter is { Downloads:true } &&
            downloadFilter.Allows("paper.pdf",false,date.AddHours(-1)) && !downloadFilter.Allows("paper.pdf",false,date) &&
            !downloadFilter.Allows("paper.jpg",false,date.AddHours(-1)), "downloads by date and file type");
        check(SearchFilter.Parse("le PDF que j’ai téléchargé hier",date) is ("",{ Downloads:true }),"French download request");
        check(SearchFilter.Parse("find me the invoice pdf in my downloads",date) is ("invoice",{ Downloads:true }),"search by download name");
        check(!DownloadSearch.Requested("how do I open downloaded apps") && !DownloadSearch.Requested("open downloads"),
            "download help and app commands remain separate");

        var folder = Directory.CreateTempSubdirectory("pixo-meter-");
        try
        {
            string files = folder.CreateSubdirectory("Downloads").FullName;
            string target = Path.Combine(files,"invoice.pdf");
            File.WriteAllText(target,"sample");
            File.SetCreationTime(target,date.AddHours(-3));
            File.SetLastWriteTime(target,date.AddDays(-9));
            File.WriteAllText(Path.Combine(files,"invoice.pdf.part"),"partial");
            check(new DownloadSearch().Find([files,files],"invoice",downloadFilter!) is [{Name:"invoice.pdf"}],
                "download uses arrival date and ignores partial copies");
            var today = DateTime.Today;
            foreach (string schema in new[] {"session_message", "message"})
            {
                string db = Path.Combine(folder.FullName, schema + ".db");
                WriteMeterFixture(db, schema, today);
                check(UsageLedger.OpenCodeRows(db,today) is [{ Model: "vendor/unit", Tokens: 76, Usd: .002m, Reported: true }],
                    "read only assistant metrics in OpenCode " + schema);
            }
            string stamp = today.AddHours(9).ToString("O");
            string cache = Path.Combine(folder.FullName, "meter.cache");
            string PathFor(string sub, string name) => Path.Combine(folder.CreateSubdirectory(sub).FullName,name);
            var codex = PathFor("codex","a.jsonl");
            string Sample(long input,long cached,long output) => JsonSerializer.Serialize(new { timestamp=stamp,type="event_msg",
                payload=new { type="token_count",info=new { total_token_usage=new { input_tokens=input, cached_input_tokens=cached,
                output_tokens=output,reasoning_output_tokens=output / 2,total_tokens=input+output }}}});
            const string context = """{"type":"turn_context","payload":{"model":"gpt-5.4","cwd":"private-folder"}}""";
            var line = Sample(1000,900,200);
            File.WriteAllText(codex, context + "\n" + line + "\n" + line + "\n{malformed}\n" + Sample(1200,920,220));
            var claude = JsonSerializer.Serialize(new { timestamp=stamp,type="assistant",requestId="req",message=new { id="a",model="claude-opus-5-5",content="private-body",
                usage=new {input_tokens=1000,output_tokens=50,cache_read_input_tokens=100,cache_creation_input_tokens=15,cache_creation=new {ephemeral_1h_input_tokens=10}}}});
            File.WriteAllText(PathFor("claude","a.jsonl"),claude+"\n"+claude+"\n");
            var gem = new { type="gemini", timestamp=stamp,id="gem-1",model="gemini-2.5-flash",tokens=new {input=200,output=50,thoughts=20,cached=30,total=270}};
            File.WriteAllText(PathFor("gemini/tmp/prj/chats","session.json"),JsonSerializer.Serialize(new {messages=new[]{gem}}));
            File.WriteAllText(PathFor("gemini/tmp/prj/chats","session.jsonl"),JsonSerializer.Serialize(gem)+"\n");
            UsageLedger.Source[] sources = [.. new[] {"claude","codex","gemini"}.Select(name =>
                new UsageLedger.Source(name=="codex"?"chatgpt":name,Path.Combine(folder.FullName,name)))];
            List<UsageLedger.Entry> Scan() => new UsageLedger(cache).Scan(sources,today);
            var rows=Scan();
            check(rows.Count==3,"deduplicate Claude, Gemini legacy/JSONL and repeated Codex events");
            check(rows.Single(r=>r.Provider=="chatgpt") is { Tokens:1200, Input:100,Cached:900, Output:200, Usd:0.003475m }, "Codex input, output and cached rates");
            check(rows.Single(r=>r.Provider=="claude") is { Tokens:1165, Writes:15, Usd:0.005125m }, "Claude short and long cache rates");
            check(rows.Single(r=>r.Provider=="gemini") is { Input:170, Output:70, Cached:30, Tokens:270 }, "Gemini thoughts and cache");
            string json=File.ReadAllText(cache);
            check(!json.Contains("private-") && !json.Contains(folder.Name), "usage cache contains no conversation text or paths");
            File.AppendAllText(codex,"\n" + context.Replace("gpt-5.4","unknown-model") + "\n" + Sample(1300,920,222) + "\n");
            var updated = Scan().Where(r=>r.Provider=="chatgpt").ToArray();
            check(updated.Length==3 && updated.Sum(e=>e.Tokens)==1522 && updated.Any(e=>e.Model=="unknown-model" && e.Usd==null),
                "append after restart, model changes, partial lines and unknown prices");
            check(UsageLedger.Sum(updated) is {Missing:true,HasPrice:true}, "partial pricing is labeled");
            var written = File.GetLastWriteTimeUtc(cache);
            check(Scan().Count==5 && File.GetLastWriteTimeUtc(cache)==written, "restart does not repeat events or rewrite unchanged cache");
            check(new UsageLedger(cache).Scan(sources,today.AddDays(7)).Count==0,"expire day eight");
            using var doc=JsonDocument.Parse("""{"total_tokens":120,"prompt_tokens":100,"completion_tokens":20,"cost":0.009}""");
            using var partial = JsonDocument.Parse("""{"total_tokens":120}""");
            check(UsageLedger.FromApi("gemini","gemini-2.5-flash",partial.RootElement,today) is { Usd:null, Tokens:120 }, "unknown token split has no invented price");
            check(UsageLedger.FromApi("openrouter","vendor/model",doc.RootElement,today) is {Reported:true, Tokens:120, Usd:.009m}, "provider amount over estimate");
        }
        finally { folder.Delete(recursive:true); }
    }

    [DllImport("winsqlite3.dll")]
    static extern int sqlite3_open_v2(byte[] path, out IntPtr db, int flags, IntPtr vfs);
    [DllImport("winsqlite3.dll")]
    static extern int sqlite3_exec(IntPtr db, byte[] sql, IntPtr callback, IntPtr context, IntPtr error);
    [DllImport("winsqlite3.dll")]
    static extern int sqlite3_close(IntPtr db);

    static void WriteMeterFixture(string file, string table, DateTime today)
    {
        int rc = sqlite3_open_v2(Encoding.UTF8.GetBytes(file + "\0"),out var db,6,IntPtr.Zero);
        try
        {
            if (rc != 0) throw new IOException("Could not create temporary usage fixture");
            long timestamp = new DateTimeOffset(today.AddHours(8)).ToUnixTimeMilliseconds();
            var sql = new StringBuilder($"CREATE TABLE {table} (time_created INTEGER, type TEXT, data TEXT);");
            foreach (string role in new[] {"assistant", "user"})
            {
                var data = new JsonObject { ["role"]=role, ["cost"]=.002m,
                    ["tokens"]=JsonNode.Parse("""{"input":40,"output":30,"reasoning":2,"cache":{"read":3,"write":1}}""") };
                if (table == "message") { data["modelID"]="unit"; data["providerID"]="vendor"; }
                else data["model"]=new JsonObject { ["id"]="unit", ["providerID"]="vendor" };
                sql.Append($"INSERT INTO {table} VALUES ({timestamp},'{role}','{data.ToJsonString()}');");
            }
            if (sqlite3_exec(db, Encoding.UTF8.GetBytes(sql.Append('\0').ToString()), IntPtr.Zero, IntPtr.Zero, IntPtr.Zero) != 0)
                throw new IOException("Could not populate temporary usage fixture");
        }
        finally { sqlite3_close(db); }
    }

    static void ConversationChecks(Action<bool, string> check)
    {
        var note = MessageDialogue.Read("open whatsapp and send to my selfe a note message here is it : early tomorrow", null);
        check(note is { Send: null, Pending: { App: "whatsapp", To: "myself", Body: "early tomorrow" } }, "WhatsApp self-note typo and opening clause");
        var changed = MessageDialogue.Read("not discord its whatsapp: Sam Lee", note?.Pending);
        check(changed is { Send: null, Pending: { App: "whatsapp", To: "Sam Lee", Body: "early tomorrow" } }, "correction preserves only the draft");
        check(MessageDialogue.Read("yes now send me a message to him as i told u", changed?.Pending)?.Send ==
            new CommandScope.Message("whatsapp", "Sam Lee", "early tomorrow"), "contextual approval matches the reviewed recipient");
        check(MessageDialogue.Read("send it", null)?.Send == null, "no cross-session confirmation");
        check(MessageDialogue.Read("cancel", changed?.Pending) is { Send:null, Pending:null }, "cancel drops the draft");
        check(MessageDialogue.Read("what is the weather?", changed?.Pending) == null, "unrelated question ends the exchange");
        check(MessageDialogue.Read("play a song", changed?.Pending) == null, "unrelated action ends the exchange");
        check(MessageDialogue.Read("use Signal instead", changed?.Pending)?.Pending is {App:"signal", To:"Sam Lee", Body:"early tomorrow"}, "change app only");
        check(MessageDialogue.Read("say bring milk", changed?.Pending)?.Pending is {To:"Sam Lee", Body:"bring milk"}, "change body only");
        check(MessageDialogue.Read("actually to Morgan", changed?.Pending)?.Pending is {To:"Morgan", Body:"early tomorrow"}, "change recipient only");
        var partial = MessageDialogue.Read("send a message", null);
        partial = MessageDialogue.Read("WhatsApp", partial?.Pending);
        partial = MessageDialogue.Read("Sam", partial?.Pending);
        partial = MessageDialogue.Read("See you at 10:30", partial?.Pending);
        check(partial is { Send:null, Pending: {App:"whatsapp", To:"Sam", Body:"See you at 10:30"} }, "ask for details one at a time");
        check(MessageDialogue.Read("send it", partial?.Pending)?.Send?.To == "Sam","approve filled draft");
        foreach (string app in new[]{"discord","whatsapp","teams","slack","telegram","signal","messenger","skype"})
        {
            var ask = $"Can you open {app} and send a message to Alex saying meet at 8:15?";
            var draft = MessageDialogue.Read(ask,null);
            check(CommandScope.IsMessage(ask) && draft?.Pending == new MessageDialogue.Draft(app,"Alex","meet at 8:15?"), $"natural request on {app}");
            check(MessageDialogue.Read("send it", draft?.Pending)?.Send == new CommandScope.Message(app,"Alex","meet at 8:15?"), $"confirmation on {app}");
            check(MessageDialogue.Read($"send a message to Alex via {app}: hello",null)?.Send == new CommandScope.Message(app,"Alex","hello"), $"explicit direct request on {app}");
            check(MessageDialogue.Read($"send hello to Alex on {app}",null)?.Pending == new MessageDialogue.Draft(app,"Alex","hello"), $"body first on {app}");
            check(MessageDialogue.Read($"open {app} and message Sam: play Mozart on Spotify",null)?.Pending?.Body == "play Mozart on Spotify",$"literal body on {app}");
        }
        foreach(var text in new[]{"don't send a message to Alex on Telegram: hey", "how to send a message on slack", "open WhatsApp", "tell me about Discord", "play Message in a Bottle", "message history on Teams", "draft a message to Lin on Slack"})
            check(MessageDialogue.Read(text,null) == null, $"no dispatch for {text}");
        check(MessageDialogue.Read("send a message on WhatsApp to Zoe: hello", null)?.Send ==
            new CommandScope.Message("whatsapp","Zoe","hello"), "explicit app before recipient still works");
        check(!MessageDialogue.SendFollowUp("send a message") && MessageDialogue.SendFollowUp("send it"), "a fresh message is not a confirmation");
        foreach (string phrase in new[] { "send a WhatsApp message to Zoe saying hello", "send Zoe a WhatsApp message: hello",
            "can u open WhatsApp and send Zoe a message saying hello" })
            check(MessageDialogue.Read(phrase, null)?.Pending == new MessageDialogue.Draft("whatsapp","Zoe","hello"), "word order: " + phrase);
        check(MessageDialogue.Read("send it to Jo on Slack",changed?.Pending)?.Pending ==
            new MessageDialogue.Draft("slack","Jo","early tomorrow"), "change contact and platform together");
        check(MessageDialogue.Read("play music",new("telegram","Zoe",""))?.Pending?.Body=="play music", "body answer cannot run a PC action");
        check(MessageDialogue.Read("open Teams and tell Alex saying talk to Sam", null)?.Pending ==
            new MessageDialogue.Draft("teams","Alex","talk to Sam"), "a name in the body is not the recipient");
        var web = MessageDialogue.Read("open WhatsApp Web and send to Alex: hello",null);
        check(web?.Pending?.Web == true && MessageDialogue.Read("yes",web.Pending)?.Send == null, "no silent switch from web to desktop");
        check(ChatGuard.Recipient("whatsapp","Alex (You)","myself") && ChatGuard.Recipient("whatsapp","Alex (vous)","myself") &&
            !ChatGuard.Recipient("whatsapp","Alex","myself") && !ChatGuard.Recipient("whatsapp","Me","myself") &&
            !ChatGuard.Recipient("discord","Alex (You)","myself"), "self-chat needs an app-specific marker");
        check(ChatGuard.Recipient("telegram","Saved Messages","myself") && ChatGuard.Recipient("signal","Note to Self","myself"), "native self-note labels");
        check(DynamicNotch.NotchWindow.WithoutPlaceholder("Hello! >> a | b | c") == "Hello!" &&
            DynamicNotch.NotchWindow.WithoutPlaceholder("a >> b") == "a >> b", "strip inline suggestion template without changing code");
    }
}
