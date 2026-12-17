using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Media.Imaging;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// The AI, honest about what it does on your PC:
///  • messages are sent with send_message, which opens the conversation, types in the real message box, sends, and
///    then reads the chat to see the message there; it says "sent" only when it saw it;
///  • it never writes to people unless your message asks it to send something, and never types through PowerShell
///    (that can land in any window);
///  • an answer that says "done" after typing or clicking that wasn't checked on screen says so;
///  • "what's on my screen" gets a real picture of the screen to look at;
///  • the battery and PC cards only show when the question is about them.
/// </summary>
public partial class NotchWindow
{
    static readonly Regex ChatApps = new(@"discord|whatsapp|teams|slack|telegram|messenger|signal|skype|instagram|wechat|viber|\bline\b|outlook|gmail|mail\b", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    bool UserAskedToSend => ChatGuard.SendRequested(_chatLastUser);

    /// <summary>Typing or clicking happened since the last look at the screen (so "done" isn't checked yet).</summary>
    bool _actUnchecked;

    // ───────────────────────────── sending a message, checked ─────────────────────────────

    static readonly Regex MessageBoxName = new(@"^(message\b|type a message|write a message|send a message|enter a message|new message|reply|écrire|ecrire|écris|tapez|taper un message|saisi(r|ssez) un message|envoyer un message|rédiger|enviar mensaje|escribe|escribir un mensaje|mensaje|nachricht|scrivi|messaggio)", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    static readonly Regex SearchBoxName = new(@"^(search|rechercher|recherche|buscar|suchen|cerca|pesquisar|find|search or start)", RegexOptions.IgnoreCase | RegexOptions.Compiled);

    bool _actionStopped;

    async Task RunMessageIntent(ChatSession session, System.Text.Json.Nodes.JsonObject user,
        System.Text.Json.Nodes.JsonObject? previous, (CommandScope.Message? Request, string? Stop) intent, bool attached, bool retry)
    {
        user["localOnly"] = true;
        var request = intent.Request;
        string? stop = intent.Stop;
        if (request == null && stop == null)
            stop = retry ? "Please repeat the exact request. I can’t verify which action to retry."
                : "Which app, exact chat name and message should I use?";
        if (!_settings.AiTools) stop = "PC actions are off. Enable tools in AI chat settings before asking me to send.";
        if (attached) stop = "I can only send plain text. Remove the attachment and repeat the request.";
        _chatCancel?.Dispose();
        _chatCancel = new CancellationTokenSource();
        var cancel = _chatCancel.Token;
        var args = new System.Text.Json.Nodes.JsonObject { ["app"] = request?.App, ["to"] = request?.To }.ToJsonString();
        if (retry && previous != null)
        {
            user["originalSend"] = previous["originalSend"]?.ToString() ?? previous["shown"]?.ToString();
            user["dispatch"] = previous["dispatch"]?.ToString();
        }
        // A blocked retry keeps the previous dispatch on the message for duplicate prevention.
        // Only a new attempt counts as a dispatch in the session journal.
        string? attempt = null;
        await RunInstant(session, "send_message", args, async () =>
        {
            if (stop != null || request == null) return "Error: " + stop;
            user["dispatch"] = attempt = "Started";
            var result = await DispatchAsync(() => SendToChatAsync(request.App, request.To, request.Body, cancel, assistant: true));
            user["dispatch"] = attempt = result.ToString();
            if (result == SendResult.Failed && !cancel.IsCancellationRequested && _session == session)
                KeepDraft(session, new(request.App, request.To, request.Body));
            string target = $"{(request.To == "myself" ? "yourself" : request.To)} on {MessageDialogue.Display(request.App)}";
            return result switch
            {
                SendResult.Sent => $"I saw your new message in the chat with {target}.",
                SendResult.Typed => $"Error: Check the draft in {target}. I stopped before pressing Enter.",
                SendResult.Unconfirmed => $"Error: I pressed Enter in {target} but couldn’t verify the message. Check the chat before sending again.",
                SendResult.Busy => "Error: A message is already in progress. Check the chat before sending again.",
                _ when cancel.IsCancellationRequested => "Error: Stopped. Check the chat before trying again.",
                _ when request.To == "myself" => $"Error: I couldn’t verify your self-chat in {MessageDialogue.Display(request.App)}. Open it in the desktop app and say “try again”, or give me the exact chat name using “to” followed by the name.",
                _ => $"Error: I couldn’t verify {target} and an empty message box. Open that chat in the desktop app and say “try again”, or change the name with “to” followed by the name."
            };
        }, stop == null ? request?.Body : null, () => attempt);
    }

    // ───────────────────────────── the screen, as a picture ─────────────────────────────

    static readonly Regex ScreenAsk = new(@"what('?s| is| do (you|u) see| u see| do u see|'?re you seeing| can (you|u) see)?\s+(on|in)\s+(my|the)\s+screen|what do (you|u) see|look at (my|the) screen|see my screen|check my screen|my screen now|regarde (mon )?(é|e)cran|qu'?est[- ]ce que tu vois|tu vois quoi|chouf (l'?)?(ecran|screen)|chno kayn f (l'?)?(ecran|screen)|describe (my|the) screen|\b(see|seeing|look|looking|vois|voir|regarde|chouf|show|shows|showing|on)\b.{0,40}\b(screen|[ée]cran)\b", RegexOptions.IgnoreCase | RegexOptions.Compiled);

    /// <summary>The whole screen as a picture to send (the notch steps aside for the shot).</summary>
    async Task<byte[]?> CaptureScreen()
    {
        var screen = System.Windows.Forms.Screen.PrimaryScreen;
        if (screen == null) return null;
        double was = Root.Opacity, popWas = _pop?.Opacity ?? 1;
        Root.Opacity = 0;
        if (_pop != null) _pop.Opacity = 0;
        await Task.Delay(160);
        try
        {
            var b = screen.Bounds;
            using var bmp = new System.Drawing.Bitmap(b.Width, b.Height);
            using (var g = System.Drawing.Graphics.FromImage(bmp)) g.CopyFromScreen(b.Left, b.Top, 0, 0, bmp.Size);
            var hbmp = bmp.GetHbitmap();
            try { return Shrink(System.Windows.Interop.Imaging.CreateBitmapSourceFromHBitmap(hbmp, IntPtr.Zero, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions())); }
            finally { DeleteObject(hbmp); }
        }
        catch { return null; }
        finally
        {
            Root.Opacity = was;
            if (_pop != null) _pop.Opacity = popWas;
        }
    }

    // ───────────────────────────── the answer, kept honest ─────────────────────────────

    static readonly Regex BatteryAsk = new(@"batter|charge|gear|setup|devices?|mouse|headset|casque|souris|earbuds|controller|bluetooth", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    static readonly Regex PcAsk = new(@"\bpc\b|computer|laptop|ordi|status|état|cpu|processor|ram|memory|mémoire|disk|disque|storage|slow|lent|performance|health|santé|system", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    static readonly Regex SaysDone = new(@"\b(sent|envoy|posted|played|playing|done|clicked|typed|opened|launched|started|closed|changed|set to|turned|lancé|ouvert|fait)\b", RegexOptions.IgnoreCase | RegexOptions.Compiled);

    /// <summary>Cards only for questions about them; and a "done" that wasn't checked on screen says so.</summary>
    string Honest(string said)
    {
        if (said.Contains("[[card:batteries]]") && !BatteryAsk.IsMatch(_chatLastUser)) said = said.Replace("[[card:batteries]]", "");
        if (said.Contains("[[card:pc]]") && !PcAsk.IsMatch(_chatLastUser)) said = said.Replace("[[card:pc]]", "");
        said = Regex.Replace(said, @"\n{3,}", "\n\n").Trim();
        if (_actUnchecked && SaysDone.IsMatch(said) && !said.Contains("not checked", StringComparison.OrdinalIgnoreCase))
            said += "\n\n_Not checked on screen: look to be sure._";
        return said;
    }
}
