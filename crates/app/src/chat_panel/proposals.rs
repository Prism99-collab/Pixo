//! Narrow fallback for natural phrasing missed by the local command router.
//! A provider can suggest steps, never execute them or supply an arbitrary path.
use super::*;
use openrouter::ToolCall;

pub(super) fn eligible(text: &str) -> bool {
    let s = dispatch::direct(text).to_lowercase();
    s.len() <= 500
        && matches!(assistant::request(text), Request::Chat)
        && !dispatch::private_request(text)
        && !pixo_ai::memory::is_secret(text)
        && !s.chars().any(char::is_control)
        && !s.contains(['`', '\\', ':'])
        && !s.split_whitespace().any(|v| {
            matches!(
                v,
                "not"
                    | "never"
                    | "don't"
                    | "don’t"
                    | "pas"
                    | "send"
                    | "dm"
                    | "message"
                    | "draft"
                    | "email"
                    | "reply"
                    | "envoie"
            )
        })
        && (["bring up ", "pull up ", "take me to ", "go to "]
            .iter()
            .any(|p| s.starts_with(p))
            || s.split(|c: char| !c.is_alphanumeric()).any(|w| {
                matches!(
                    w,
                    "open"
                        | "launch"
                        | "switch"
                        | "close"
                        | "quit"
                        | "pixo"
                        | "youtube"
                        | "brightness"
                        | "volume"
                        | "luminosité"
                        | "ouvrir"
                        | "lancer"
                        | "fermer"
                )
            }))
        && [
            "bring ",
            "pull ",
            "take me ",
            "i want ",
            "i'd like ",
            "i need ",
            "put ",
            "make ",
            "get ",
            "set ",
            "adjust ",
            "change ",
            "lower ",
            "raise ",
            "go ",
            "show ",
            "switch ",
            "affiche ",
            "montre ",
            "je veux ",
            "règle ",
            "mets ",
            "amène ",
        ]
        .iter()
        .any(|prefix| s.starts_with(prefix))
}

pub(super) fn offer(ask: &mut Ask, text: &str) {
    ask.messages = vec![
        json!({"role":"system","content":"Suggest only explicit actions requested in this message, in order. Use do_on_pc once per step, at most six times. Copy each target exactly from the request. Levels are absolute percentages. Use page only for a Pixo page. Ask for clarification if unsure. No step runs before user review. Never report success."}),
        json!({"role":"user","content":text}),
    ];
    ask.tools = vec![json!({"type":"function","function":{
        "name":"do_on_pc","description":"Propose one step for local review.",
        "parameters":{"type":"object","properties":{
            "action":{"type":"string","enum":["open","switch","close","page","volume","brightness","youtube"]},
            "target":{"type":"string","description":"Literal application or page name, number without percent sign, or YouTube query."}
        },"required":["action","target"]}
    }})];
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    action: String,
    target: String,
}

fn command(text: &str, call: &ToolCall) -> Option<String> {
    if call.name != "do_on_pc" || call.args.len() > 1024 {
        return None;
    }
    let Proposal { action, target } = serde_json::from_str(&call.args).ok()?;
    let s = text.to_lowercase();
    let q = target.to_lowercase();
    if q.trim() != q
        || q.is_empty()
        || q.len() > 120
        || !q.chars().all(|c| c.is_alphanumeric() || " -+'".contains(c))
        || !s.match_indices(&q).any(|(i, _)| {
            !s[..i].ends_with(char::is_alphanumeric)
                && !s[i + q.len()..].starts_with(char::is_alphanumeric)
        })
    {
        return None;
    }
    let has = |words: &[&str]| {
        s.split(|c: char| !c.is_alphanumeric())
            .any(|w| words.contains(&w))
    };
    let prefix = match action.as_str() {
        "open" => "open",
        "switch" => "switch to",
        "close" if has(&["close", "quit", "ferme", "fermer", "closed"]) => "close",
        "page" if has(&["pixo", "page"]) => "open pixo",
        "youtube" if has(&["youtube"]) => "youtube",
        "volume" | "brightness"
            if q.parse::<u8>().is_ok_and(|v| v <= 100)
                && !has(&[
                    "by", "more", "less", "raise", "lower", "increase", "decrease",
                ]) =>
        {
            if action == "volume" && has(&["volume", "sound", "son"]) {
                "set volume to"
            } else if action == "brightness" && has(&["brightness", "luminosité"]) {
                "set brightness to"
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(format!("{prefix} {target}"))
}

pub(super) fn review(
    text: &str,
    calls: &[ToolCall],
    engine: Option<&pixo_search::engine::SearchEngine>,
    web: bool,
    search: &str,
) -> Result<Local, String> {
    let reject = || t("Could not verify these steps. Nothing was run.");
    if !eligible(text) || !(1..=6).contains(&calls.len()) {
        return Err(reject());
    }
    let mut commands = Vec::new();
    for (i, call) in calls.iter().enumerate() {
        let cmd = command(text, call).ok_or_else(reject)?;
        if commands
            .iter()
            .any(|c: &String| c.eq_ignore_ascii_case(&cmd))
            || (!call.id.is_empty() && calls[..i].iter().any(|c| c.id == call.id))
        {
            return Err(reject());
        }
        commands.push(cmd);
    }
    steps::review(text, commands, engine, web, search)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(action: &str, target: &str) -> ToolCall {
        ToolCall {
            id: target.into(),
            name: "do_on_pc".into(),
            args: json!({"action":action,"target":target}).to_string(),
            extra: None,
        }
    }
    #[test]
    fn reviewed_without_running() {
        let text = "Could you bring up Pixo Weather and adjust brightness to 60%?";
        let mut ask = Ask::default();
        offer(&mut ask, text);
        assert_eq!(ask.tools.len(), 1);
        let r = review(
            text,
            &[call("page", "Weather"), call("brightness", "60")],
            None,
            false,
            "",
        )
        .unwrap();
        let Some(dispatch::Action::Steps(plan)) = r.action else {
            panic!()
        };
        assert_eq!(plan.items.len(), 2);
        assert_eq!(plan.index, 0);
        assert!(review(
            "Affiche la page Pixo Weather",
            &[call("page", "Weather")],
            None,
            false,
            ""
        )
        .is_ok());
    }
    #[test]
    fn refuses_invented_or_duplicate_actions() {
        let text = "Bring up Pixo Weather";
        let first = call("page", "Weather");
        for bad in [
            call("close", "Pixo"),
            call("page", "Hardware"),
            call("run", "Pixo"),
            call("page", "Weather"),
            call("page", "Weath"),
        ] {
            assert!(review(text, &[first.clone(), bad], None, true, "").is_err());
        }
        assert!(!eligible("Bring up my DM message"));
        assert!(!eligible("How do I open Discord?"));
        assert!(!eligible("Make a table from your last reply"));
        assert!(!eligible("I want a recipe"));
        assert!(!eligible("I want you not to open Discord"));
        assert!(command("set brightness to 85", &call("brightness", "8")).is_none());
    }
}
