namespace DynamicNotch.Services;

// Session-only. No prompts, arguments, target names, command output or file paths.
internal sealed class ActionJournal
{
    internal sealed record Item(DateTime At, string Title, string Status, string Detail);
    readonly Queue<Item> items = new();
    public IEnumerable<Item> Latest => items.Reverse();
    public void Clear() => items.Clear();

    // Reuse the local parser for safe category labels. Free text never becomes a log field.
    static string Describe(string tool, string fallback, string? args)
    {
        if (args == null) return fallback;
        try
        {
            var data = System.Text.Json.Nodes.JsonNode.Parse(args);
            if (tool == "do_on_pc" && data?["command"]?.ToString() is { } command)
            {
                var steps = LauncherIntent.Parse(command, DateTime.Now);
                if (steps.Count > 0) return string.Join(" · ", steps.Select(t => t.Kind.ToString()));
            }
            if (tool is "use_app" or "manage_window" && data?["action"]?.ToString() is
                "look" or "focus" or "click" or "type" or "keys" or "scroll" or "close" or "minimize" or "maximize" or "restore")
                return fallback + " · " + data["action"];
            if (tool == "send_message" && data?["app"]?.ToString() is
                "discord" or "slack" or "telegram" or "signal" or "whatsapp" or "messenger" or "teams" or "skype")
                return fallback + " · " + data["app"];
        }
        catch (Exception) { }
        return fallback;
    }

    public void Add(string tool, string result, bool ok, bool stopped, string? dispatch = null, string? args = null)
    {
        string title = tool switch
        {
            "do_on_pc" => "PC command", "open" => "Open item", "use_app" => "App control",
            "send_message" => "Message", "play_music" => "Music", "youtube" => "Video",
            "manage_window" => "Window", "write_file" => "Write file", "run_powershell" => "PowerShell",
            "add_note" => "Note", "undo_last" => "Undo", "ask_user" => "Choice", "find_files" => "Find files",
            "read_file" or "list_folder" => "Read files", "web_search" or "research" or "news" => "Search web",
            "read_webpage" => "Read page", "clipboard" => "Clipboard", "see_screen" => "Screen capture",
            "remember" or "forget" or "learn" => "Memory", "create_image" => "Image", "notify" => "Alert",
            "notch_data" or "pc_status" => "Device status", "calendar" => "Calendar", "notch_page" => "Pixo page",
            _ => "Assistant step"
        };
        title = Describe(tool,title,args);
        bool Has(string term) => result.Contains(term, StringComparison.OrdinalIgnoreCase);
        var (status, detail) = dispatch switch
        {
            "Sent" => ("Confirmed","New message visible in the conversation"),
            "Typed" => ("Check draft","Stopped before pressing Enter"),
            "Unconfirmed" or "Started" => ("Check chat","Delivery uncertain. Check before retrying."),
            "Busy" => ("Skipped","Another send was in progress"),
            _ when stopped || result.StartsWith("Cancelled") => ("Stopped","Cancellation requested"),
            "Failed" => ("Blocked","Could not verify recipient and empty draft"),
            _ when result.StartsWith("The user declined") => ("Declined","Request declined"),
            _ when result.StartsWith("Not run") => ("Skipped","An earlier step stopped"),
            _ when !ok && Has("PC actions are off") => ("Blocked","Enable PC actions in AI chat settings"),
            _ when !ok && Has("disabled") => ("Blocked","Disabled in settings"),
            null when tool == "send_message" && !ok => ("Skipped","No new send attempted"),
            _ when !ok && Has("timed out") => ("Timeout","Check the app before retrying"),
            _ when !ok && (Has("match") || Has("window") || Has("verify")) => ("Blocked","Could not verify the target"),
            _ when !ok => ("Incomplete","See the step in chat for details"),
            _ when Has("No matching downloads") => ("No matches","Try another date or file type"),
            _ when Has("not confirmed") || Has("isn’t verified") || Has("Asked Windows") => ("Check app","Result not verified"),
            _ when tool == "use_app" => ("Requested","Check the result in the app"),
            _ => ("Completed","")
        };
        if (items.Count == 50) items.Dequeue();
        items.Enqueue(new(DateTime.Now, title, status, detail));
    }
}
