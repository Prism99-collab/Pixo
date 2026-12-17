using DynamicNotch.Services;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Windows.Controls;
using System.Windows.Documents;

namespace DynamicNotch;

public partial class NotchWindow
{
    // No pending authorization on disk. Leaving a session, stopping, or an unrelated
    // request clears it. A submitted or partly typed message is never pending again.
    (string Id, long Until, MessageDialogue.Draft Draft)? _pendingMessage;

    MessageDialogue.Turn? MessageTurn(string text)
    {
        var previous = _session?.Messages.OfType<JsonObject>().Reverse().FirstOrDefault(m =>
            m["role"]?.ToString() == "user" && m["auto"] == null);
        var pending = _pendingMessage is { } p && p.Id == _session?.Id &&
            p.Until > Environment.TickCount64 ? p.Draft : null;
        bool retry = CommandScope.IsRetry(text);
        if (previous?["dispatch"]?.ToString() is { } status && (retry || MessageDialogue.SendFollowUp(text)))
        {
            if (status == "Failed" && pending != null && retry)
                return new(Send: new(pending.App, pending.To, pending.Body));
            if (retry) return null; // retain the existing duplicate-prevention journal
            if (status != "Failed" || pending == null)
            {
                var resolved = CommandScope.Resolve("retry", previous);
                return new(Reply: resolved.Stop ?? "Please repeat the complete request so I can check it before sending.");
            }
        }
        return MessageDialogue.Read(text, pending);
    }

    void KeepDraft(ChatSession session, MessageDialogue.Draft draft) =>
        _pendingMessage = (session.Id, Environment.TickCount64 + 600_000, draft);

    // Use literal text so URLs, markdown, code and model UI markers in the draft
    // cannot change the preview, trigger an action or hide a part of the message.
    static void ChatLiteral(RichTextBox box, string text)
    {
        box.Document.Blocks.Clear();
        box.Document.Blocks.Add(new Paragraph(new Run(text)) { Margin = new System.Windows.Thickness(0) });
    }

    void LocalReply(ChatSession session, string reply)
    {
        session.Messages[^1]!["localOnly"] = true;
        session.Messages.Add(new JsonObject { ["role"] = "assistant", ["content"] = reply, ["localOnly"] = true, ["literal"] = true });
        var bubble = ChatAssistant();
        bubble.Thinking(false);
        ChatLiteral(bubble.Body, reply);
        bubble.Answer = _chatLastAnswer = reply;
        bubble.Finished?.Invoke();
        _chatQueue.Clear(); // queued text predates this question and cannot confirm a preview
        FinishLocalChat(session);
    }

    static string? GreetingReply(string text) => text.Trim().TrimEnd('!', '.', '?').Trim().ToLowerInvariant() switch
    {
        "hello" or "hi" or "hey" or "hello pixo" or "hey pixo" => "Hey! What can I help you with?",
        "bonjour" or "salut" => "Salut ! Comment puis-je t’aider ?",
        "مرحبا" or "مرحباً" or "أهلا" => "أهلاً! كيف أقدر أساعدك؟",
        _ => null
    };

    static string LanguageHint(ChatSession session)
    {
        foreach (var m in session.Messages.OfType<JsonObject>().Reverse())
        {
            if (m["role"]?.ToString() != "user" || m["auto"] != null || m["localOnly"] != null) continue;
            string q = m["shown"]?.ToString() ?? "";
            var match = Regex.Match(q, @"^(?:(?:please|can you|could you|i['’]?m|i am|im)\s+)*(?:(?:speak(?:ing)?|reply|talk|respond|answer|write|use|switch|parle|réponds)(?:\s+(?:to me|me))?\s+(?:(?:in|to|en)\s+)?)?(english|french|arabic|darija|français|anglais|العربية)\b(?:\s+(?:please|only|xd|from now on))?[.!? ]*$", RegexOptions.IgnoreCase);
            if (match.Success) return $"The user explicitly chose {match.Groups[1].Value}. Answer in that language until they request a change.\n";
        }
        return "Use the user's language. Do not infer it from their name, PC region, contacts or Windows settings.\n";
    }
}
