//! What the assistant did this session, in safe words only: no prompts, arguments, target names, command output
//! or file paths. Kept in memory, never written to disk. Instant.

use serde_json::Value;
use std::collections::VecDeque;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    /// Unix seconds.
    pub at: i64,
    pub title: String,
    pub status: String,
    pub detail: String,
}

/// The last 50 steps.
#[derive(Clone, Debug, Default)]
pub struct Journal {
    items: VecDeque<Item>,
}

/// Safe category labels only: free text never becomes a log field. `kinds`: what the app's own command parser made
/// of a `do_on_pc` command (its step kinds), when it understood it.
fn describe(tool: &str, fallback: &str, args: Option<&str>, kinds: &[String]) -> String {
    let Some(data) = args.and_then(|a| serde_json::from_str::<Value>(a).ok()) else { return fallback.to_string() };
    let field = |name: &str| data.get(name).and_then(Value::as_str);
    if tool == "do_on_pc" && data.get("command").is_some() && !kinds.is_empty() {
        return kinds.join(" · ");
    }
    if let ("use_app" | "manage_window", Some(action @ ("look" | "focus" | "click" | "type" | "keys" | "scroll" | "close" | "minimize" | "maximize" | "restore"))) = (tool, field("action")) {
        return format!("{fallback} · {action}");
    }
    if let ("send_message", Some(app @ ("discord" | "slack" | "telegram" | "signal" | "whatsapp" | "messenger" | "teams" | "skype"))) = (tool, field("app")) {
        return format!("{fallback} · {app}");
    }
    fallback.to_string()
}

impl Journal {
    /// Newest first.
    pub fn latest(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().rev()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Notes one step. `dispatch`: how a message send ended ("Sent", "Typed", …), when it was one.
    #[allow(clippy::too_many_arguments)]
    pub fn add(&mut self, tool: &str, result: &str, ok: bool, stopped: bool, dispatch: Option<&str>, args: Option<&str>, kinds: &[String]) {
        let title = match tool {
            "do_on_pc" => "PC command",
            "open" => "Open item",
            "use_app" => "App control",
            "send_message" => "Message",
            "play_music" => "Music",
            "youtube" => "Video",
            "manage_window" => "Window",
            "write_file" => "Write file",
            "run_powershell" => "PowerShell",
            "add_note" => "Note",
            "undo_last" => "Undo",
            "ask_user" => "Choice",
            "find_files" => "Find files",
            "read_file" | "list_folder" => "Read files",
            "web_search" | "research" | "news" => "Search web",
            "read_webpage" => "Read page",
            "clipboard" => "Clipboard",
            "see_screen" => "Screen capture",
            "remember" | "forget" | "learn" => "Memory",
            "create_image" => "Image",
            "notify" => "Alert",
            "notch_data" | "pc_status" => "Device status",
            "calendar" => "Calendar",
            "notch_page" => "Pixo page",
            _ => "Assistant step",
        };
        let title = describe(tool, title, args, kinds);
        let lower = result.to_lowercase();
        let has = |term: &str| lower.contains(&term.to_lowercase());
        let (status, detail) = match dispatch {
            Some("Sent") => ("Confirmed", "New message visible in the conversation"),
            Some("Typed") => ("Check draft", "Stopped before pressing Enter"),
            Some("Unconfirmed" | "Started") => ("Check chat", "Delivery uncertain. Check before retrying."),
            Some("Busy") => ("Skipped", "Another send was in progress"),
            _ if stopped || result.starts_with("Cancelled") => ("Stopped", "Cancellation requested"),
            Some("Failed") => ("Blocked", "Could not verify recipient and empty draft"),
            _ if result.starts_with("The user declined") => ("Declined", "Request declined"),
            _ if result.starts_with("Not run") => ("Skipped", "An earlier step stopped"),
            _ if !ok && has("PC actions are off") => ("Blocked", "Enable PC actions in AI chat settings"),
            _ if !ok && has("disabled") => ("Blocked", "Disabled in settings"),
            None if tool == "send_message" && !ok => ("Skipped", "No new send attempted"),
            _ if !ok && has("timed out") => ("Timeout", "Check the app before retrying"),
            _ if !ok && (has("match") || has("window") || has("verify")) => ("Blocked", "Could not verify the target"),
            _ if !ok => ("Incomplete", "See the step in chat for details"),
            _ if has("No matching downloads") => ("No matches", "Try another date or file type"),
            _ if has("not confirmed") || has("isn’t verified") || has("Asked Windows") => ("Check app", "Result not verified"),
            _ if tool == "use_app" => ("Requested", "Check the result in the app"),
            _ => ("Completed", ""),
        };
        if self.items.len() == 50 {
            self.items.pop_front();
        }
        self.items.push_back(Item { at: pixo_core::time::now_unix(), title, status: status.into(), detail: detail.into() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(j: &Journal) -> (String, String, String) {
        j.latest().next().map(|i| (i.title.clone(), i.status.clone(), i.detail.clone())).unwrap_or_default()
    }

    #[test]
    fn safe_labels_only() {
        let mut j = Journal::default();
        j.add("use_app", "Typed it", true, false, None, Some(r#"{"app":"Secret App","action":"type","text":"my password"}"#), &[]);
        assert_eq!(last(&j), ("App control · type".into(), "Requested".into(), "Check the result in the app".into()));
        j.add("use_app", "ok", true, false, None, Some(r#"{"action":"format c:"}"#), &[]);
        assert_eq!(last(&j).0, "App control");
        j.add("do_on_pc", "Done", true, false, None, Some(r#"{"command":"mute and open notepad"}"#), &["Mute".into(), "Open".into()]);
        assert_eq!(last(&j), ("Mute · Open".into(), "Completed".into(), String::new()));
        j.add("send_message", "Error: x", false, false, Some("Failed"), Some(r#"{"app":"discord","to":"Sam"}"#), &[]);
        assert_eq!(last(&j), ("Message · discord".into(), "Blocked".into(), "Could not verify recipient and empty draft".into()));
        j.add("send_message", "Error: x", false, false, None, Some("not json"), &[]);
        assert_eq!(last(&j), ("Message".into(), "Skipped".into(), "No new send attempted".into()));
        j.add("open", "Error: the step timed out. Check the app before retrying.", false, false, None, None, &[]);
        assert_eq!(last(&j).1, "Timeout");
        j.add("open", "Error: the tool is DISABLED.", false, false, None, None, &[]);
        assert_eq!(last(&j).2, "Disabled in settings");
        j.add("open", "anything", true, true, None, None, &[]);
        assert_eq!(last(&j).1, "Stopped");
        j.add("mystery", "The user declined this action. Stop here.", false, false, None, None, &[]);
        assert_eq!(last(&j), ("Assistant step".into(), "Declined".into(), "Request declined".into()));
        for _ in 0..60 {
            j.add("open", "ok", true, false, None, None, &[]);
        }
        assert_eq!(j.latest().count(), 50);
        j.clear();
        assert_eq!(j.latest().count(), 0);
    }
}
