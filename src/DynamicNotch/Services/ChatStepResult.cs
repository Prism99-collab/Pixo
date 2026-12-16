using System.Text.Json.Nodes;

namespace DynamicNotch.Services;

/// <summary>Local rendering state. The provider only receives the original tool response.</summary>
public enum ChatStepResult { Unknown, Succeeded, Failed, Skipped, Stopped, Declined, Draft }

public static class ChatSteps
{
    // "Error:" stops command execution, but pressing Enter without seeing a new
    // message is not proof of failure. Only a verified send earns a checkmark.
    public static ChatStepResult MessageState(string? attempt, bool stopped = false) => attempt switch
    {
        "Sent" => ChatStepResult.Succeeded,
        "Typed" => ChatStepResult.Draft,
        "Unconfirmed" or "Started" => ChatStepResult.Unknown,
        "Busy" or null => ChatStepResult.Skipped,
        _ when stopped => ChatStepResult.Stopped,
        "Failed" => ChatStepResult.Failed,
        _ => ChatStepResult.Unknown
    };

    public static ChatStepResult Evaluate(string result, bool stopped = false)
    {
        string text = result.TrimStart();
        if (text.StartsWith("The user declined", StringComparison.OrdinalIgnoreCase)) return ChatStepResult.Declined;
        if (text.StartsWith("Not run") || text.StartsWith("The user skipped") || text.StartsWith("Skipped")) return ChatStepResult.Skipped;
        if (text.StartsWith("Cancelled") || text.StartsWith("Canceled") || text.StartsWith("Error: Stopped")) return ChatStepResult.Stopped;
        if (text.StartsWith("Error", StringComparison.OrdinalIgnoreCase) || text.StartsWith("Not understood") ||
            text.Contains("\nError:") || text.Contains(": couldn't") || text.Contains("Skipped (") ||
            text.Contains("couldn't be started") || text.Contains("didn't load") || text.Contains("didn't show up") ||
            text.Split('\n', 2)[0].Contains("couldn't")) return ChatStepResult.Failed;
        if (stopped) return ChatStepResult.Stopped;
        if (text.Length == 0 || text.Contains("isn't confirmed") || text.Contains("not confirmed") ||
            text.Contains("isn’t verified") || text.Contains("Asked Windows") || text.EndsWith("…(shortened when saved)") ||
            text.EndsWith("…(cut)")) return ChatStepResult.Unknown;
        return ChatStepResult.Succeeded;
    }

    // IDs can repeat across assistant turns. Never associate results across a turn boundary
    // or guess by position if a provider returns them in a different order.
    public static IEnumerable<(JsonNode Call, ChatStepResult State, string? Detail)> Replay(JsonArray messages, int index)
    {
        if (messages[index]?["tool_calls"] is not JsonArray calls) yield break;
        var replies = new Dictionary<string, JsonNode?>(StringComparer.Ordinal);
        for (int i = index + 1; i < messages.Count && messages[i]?["role"]?.ToString() == "tool"; i++)
        {
            var reply = messages[i]!;
            if (reply["tool_call_id"]?.ToString() is { Length: > 0 } id && !replies.TryAdd(id, reply))
                replies[id] = null;
        }
        var counts = calls.OfType<JsonObject>().Select(c => c["id"]?.ToString() ?? "").CountBy(id => id).ToDictionary();
        foreach (var call in calls.OfType<JsonObject>())
        {
            var id = call["id"]?.ToString() ?? "";
            if (string.IsNullOrWhiteSpace(id) || counts[id] != 1 || !replies.TryGetValue(id, out var reply) ||
                reply?["content"] is not JsonValue value || !value.TryGetValue<string>(out var text) || string.IsNullOrWhiteSpace(text))
            {
                yield return (call, ChatStepResult.Unknown, null);
                continue;
            }
            var state = reply["stepState"]?.ToString() is { } saved
                ? Enum.TryParse<ChatStepResult>(saved, out var known) && Enum.IsDefined(known) ? known : ChatStepResult.Unknown
                : Evaluate(text);
            yield return (call, state, Detail(text, state));
        }
    }

    public static string? Detail(string text, ChatStepResult state) => state switch
    {
        ChatStepResult.Succeeded => text.StartsWith("Done: ") ? text.Split('\n', 2)[0][6..] : null,
        ChatStepResult.Draft => "Check draft",
        ChatStepResult.Failed => "Failed",
        ChatStepResult.Stopped => "Stopped",
        ChatStepResult.Declined => "Declined",
        ChatStepResult.Skipped => "Not run",
        _ => "Unconfirmed"
    };
}
