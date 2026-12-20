//! How one step of the assistant ended, for showing it. Local state: the provider only ever receives the original
//! tool response. All instant.

use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepResult {
    #[default]
    Unknown,
    Succeeded,
    Failed,
    Skipped,
    Stopped,
    Declined,
    Draft,
}

impl StepResult {
    /// The name stored in a chat file (`stepState`), the same as Pixo 2's.
    pub fn name(self) -> &'static str {
        match self {
            StepResult::Unknown => "Unknown",
            StepResult::Succeeded => "Succeeded",
            StepResult::Failed => "Failed",
            StepResult::Skipped => "Skipped",
            StepResult::Stopped => "Stopped",
            StepResult::Declined => "Declined",
            StepResult::Draft => "Draft",
        }
    }

    pub fn from_name(name: &str) -> StepResult {
        match name {
            "Succeeded" => StepResult::Succeeded,
            "Failed" => StepResult::Failed,
            "Skipped" => StepResult::Skipped,
            "Stopped" => StepResult::Stopped,
            "Declined" => StepResult::Declined,
            "Draft" => StepResult::Draft,
            _ => StepResult::Unknown,
        }
    }
}

/// The state of a message send, from how the attempt ended ("Sent", "Typed", "Unconfirmed", "Started", "Busy",
/// "Failed"). "Error:" stops command execution, but pressing Enter without seeing a new message is not proof of
/// failure: only a verified send earns a checkmark.
pub fn message_state(attempt: Option<&str>, stopped: bool) -> StepResult {
    match attempt {
        Some("Sent") => StepResult::Succeeded,
        Some("Typed") => StepResult::Draft,
        Some("Unconfirmed" | "Started") => StepResult::Unknown,
        Some("Busy") | None => StepResult::Skipped,
        _ if stopped => StepResult::Stopped,
        Some("Failed") => StepResult::Failed,
        _ => StepResult::Unknown,
    }
}

fn starts_ic(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Reads a tool's answer: did the step work?
pub fn evaluate(result: &str, stopped: bool) -> StepResult {
    let text = result.trim_start();
    if starts_ic(text, "The user declined") {
        return StepResult::Declined;
    }
    if text.starts_with("Not run") || text.starts_with("The user skipped") || text.starts_with("Skipped") {
        return StepResult::Skipped;
    }
    if text.starts_with("Cancelled") || text.starts_with("Canceled") || text.starts_with("Error: Stopped") {
        return StepResult::Stopped;
    }
    if starts_ic(text, "Error")
        || text.starts_with("Not understood")
        || text.contains("\nError:")
        || text.contains(": couldn't")
        || text.contains("Skipped (")
        || text.contains("couldn't be started")
        || text.contains("didn't load")
        || text.contains("didn't show up")
        || text.split('\n').next().unwrap_or("").contains("couldn't")
    {
        return StepResult::Failed;
    }
    if stopped {
        return StepResult::Stopped;
    }
    if text.is_empty()
        || text.contains("isn't confirmed")
        || text.contains("not confirmed")
        || text.contains("isn’t verified")
        || text.contains("Asked Windows")
        || text.ends_with("…(shortened when saved)")
        || text.ends_with("…(cut)")
    {
        return StepResult::Unknown;
    }
    StepResult::Succeeded
}

/// The steps of the assistant message at `index` (its `tool_calls`), each with how it ended. Ids can repeat
/// across assistant turns: results are never associated across a turn boundary, nor guessed by position when a
/// provider returns them in a different order.
pub fn replay(messages: &[Value], index: usize) -> Vec<(Value, StepResult, Option<String>)> {
    let Some(calls) = messages.get(index).and_then(|m| m.get("tool_calls")).and_then(Value::as_array) else { return Vec::new() };
    let id_of = |v: &Value| match v.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    // (an id answered twice is answered by neither)
    let mut replies: Vec<(String, Option<&Value>)> = Vec::new();
    for reply in messages[index + 1..].iter().take_while(|m| m.get("role").and_then(Value::as_str) == Some("tool")) {
        let Some(id) = reply.get("tool_call_id").and_then(Value::as_str).filter(|id| !id.is_empty()) else { continue };
        match replies.iter_mut().find(|(known, _)| known == id) {
            Some(slot) => slot.1 = None,
            None => replies.push((id.to_string(), Some(reply))),
        }
    }
    let calls: Vec<&Value> = calls.iter().filter(|c| c.is_object()).collect();
    let mut out = Vec::new();
    for call in &calls {
        let id = id_of(call);
        let alone = calls.iter().filter(|c| id_of(c) == id).count() == 1;
        let reply = replies.iter().find(|(known, _)| *known == id).and_then(|(_, r)| *r);
        let text = reply.and_then(|r| r.get("content")).and_then(Value::as_str).filter(|t| !t.trim().is_empty());
        let (Some(reply), Some(text), true, false) = (reply, text, alone, id.trim().is_empty()) else {
            out.push(((*call).clone(), StepResult::Unknown, None));
            continue;
        };
        let state = match reply.get("stepState") {
            Some(Value::String(saved)) => StepResult::from_name(saved),
            Some(Value::Null) | None => evaluate(text, false),
            Some(_) => StepResult::Unknown,
        };
        out.push(((*call).clone(), state, detail(text, state)));
    }
    out
}

/// The few words shown beside a step.
pub fn detail(text: &str, state: StepResult) -> Option<String> {
    match state {
        StepResult::Succeeded => text.strip_prefix("Done: ").map(|rest| rest.split('\n').next().unwrap_or("").to_string()),
        StepResult::Draft => Some("Check draft".into()),
        StepResult::Failed => Some("Failed".into()),
        StepResult::Stopped => Some("Stopped".into()),
        StepResult::Declined => Some("Declined".into()),
        StepResult::Skipped => Some("Not run".into()),
        StepResult::Unknown => Some("Unconfirmed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn evaluates_results() {
        use StepResult::*;
        for (text, want) in [
            ("Done: opened Notepad", Succeeded),
            ("the user declined this action. Stop here.", Declined),
            ("Not run: a previous step stopped.", Skipped),
            ("Cancelled by the user.", Stopped),
            ("Error: Stopped", Stopped),
            ("error: no such file", Failed),
            ("Opened it\nError: but the page didn't load", Failed),
            ("Spotify couldn't find it\nmore", Failed),
            ("fine\nit couldn't matter here", Succeeded),
            ("", Unknown),
            ("Typed it; the send isn't confirmed", Unknown),
            ("long text\n…(cut)", Unknown),
        ] {
            assert_eq!(evaluate(text, false), want, "{text}");
        }
        assert_eq!(evaluate("Done", true), Stopped);
        assert_eq!(evaluate("Error: x", true), Failed);
        assert_eq!(message_state(Some("Sent"), false), Succeeded);
        assert_eq!(message_state(None, true), Skipped);
        assert_eq!(message_state(Some("Failed"), true), Stopped);
        assert_eq!(message_state(Some("Failed"), false), Failed);
        assert_eq!(message_state(Some("Typed"), false), Draft);
        assert_eq!(StepResult::from_name(Draft.name()), Draft);
    }

    #[test]
    fn replay_never_guesses() {
        let messages = vec![
            json!({"role": "assistant", "tool_calls": [{"id": "a"}, {"id": "b"}, {"id": "c"}, {"id": "c"}, {"id": ""}, {"id": "d"}, {"id": "e"}]}),
            json!({"role": "tool", "tool_call_id": "b", "content": "Done: second\nmore"}),
            json!({"role": "tool", "tool_call_id": "a", "content": "Error: nope"}),
            json!({"role": "tool", "tool_call_id": "c", "content": "Done"}),
            json!({"role": "tool", "tool_call_id": "d", "content": "Done", "stepState": "Draft"}),
            json!({"role": "tool", "tool_call_id": "e", "content": "Done"}),
            json!({"role": "tool", "tool_call_id": "e", "content": "Done again"}),
            json!({"role": "user", "content": "next"}),
            json!({"role": "tool", "tool_call_id": "a", "content": "late"}),
        ];
        let got: Vec<_> = replay(&messages, 0).into_iter().map(|(_, state, detail)| (state, detail)).collect();
        use StepResult::*;
        assert_eq!(
            got,
            [
                (Failed, Some("Failed".to_string())),
                (Succeeded, Some("second".to_string())),
                (Unknown, None),
                (Unknown, None),
                (Unknown, None),
                (Draft, Some("Check draft".to_string())),
                (Unknown, None),
            ]
        );
        assert!(replay(&messages, 7).is_empty() && replay(&messages, 99).is_empty());
        assert_eq!(detail("Opened", Succeeded), None);
    }
}
