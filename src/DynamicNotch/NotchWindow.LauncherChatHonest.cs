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

    static readonly Regex MessageBoxName = new(@"^(message\b|type a message|write a message|send a message|enter a message|new message|reply|écrire|ecrire|écris|tapez|taper un message|saisi(r|ssez) un message|envoyer un message|rédiger|escribe|escribir un mensaje|mensaje|nachricht|scrivi|messaggio)", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    static readonly Regex SearchBoxName = new(@"^(search|rechercher|recherche|buscar|suchen|cerca|pesquisar|find|search or start)", RegexOptions.IgnoreCase | RegexOptions.Compiled);

    readonly HashSet<(string App, string To, string Text)> _sentThisTurn = new();

    async Task<string> SendMessage(string app, string to, string text, CancellationToken cancel)
    {
        if (!UserAskedToSend) return "Error: the user didn't ask to send a message. Never write to people unless asked.";
        text = text.Trim();
        to = to.Trim();
        if (text.Length == 0) return "Error: what should the message say?";
        string key = ChatAppKey(app);
        if (to.Length == 0)
        {
            var window = FindUiWindow(key);
            if (window == IntPtr.Zero || PlaceFromTitle(Interop.Native.WindowTitle(window), key) is not { } place)
                return "Error: I couldn't identify the open conversation. Ask for the recipient before sending.";
            to = place;
        }
        var message = (key, to.ToUpperInvariant(), text);
        if (!_sentThisTurn.Add(message)) return "Already attempted this message. Do not repeat it. Check the chat.";
        var result = await DispatchAsync(() => SendToChatAsync(app, to, text, cancel, assistant: true));
        if (result is SendResult.Busy or SendResult.Failed) _sentThisTurn.Remove(message);
        _actUnchecked = result != SendResult.Sent;
        return result switch
        {
            SendResult.Sent => $"The new message appeared in the conversation with {to}.",
            SendResult.Unconfirmed => "Enter was submitted but the message could not be confirmed. Do not retry. Ask the user to check the chat.",
            SendResult.Typed => "Draft only. Check the composer before sending. Do not retry.",
            SendResult.Busy => "A message is already in progress. Do not retry.",
            _ => "Error: unable to verify the recipient and empty message box. Nothing was submitted. Do not use another tool to send."
        };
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
