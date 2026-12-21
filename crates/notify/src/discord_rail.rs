//! Discord places private unread shortcuts between Home and the Servers stack.
//! Walk that interval only. Never interpret a server, taskbar count or folder as a DM.
use super::*;
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Badge {
    pub name: String,
    pub count: u32,
    pub direct: bool,
}

fn badge(label: &str) -> Option<Badge> {
    let label = label.trim();
    let (n, rest) = label.split_once(' ')?;
    let count = n.parse::<u32>().ok().filter(|n| *n > 0)?;
    let (kind, name) = rest
        .split_once(", ")
        .or_else(|| rest.split_once(" from "))
        .or_else(|| rest.split_once(" from: "))
        .or_else(|| rest.split_once(" de la part de "))
        .or_else(|| rest.split_once(" de "))
        .or_else(|| rest.split_once(" von "))
        .or_else(|| rest.split_once(" - "))?;
    let direct = match kind.to_lowercase().as_str() {
        "direct message" | "direct messages" | "message privé" | "messages privés"
        | "unread direct message" | "unread direct messages" | "unread dm" | "unread dms"
        | "message privé non lu" | "messages privés non lus"
        | "mensaje directo sin leer" | "mensajes directos sin leer"
        | "message direct" | "messages directs" | "mensaje directo" | "mensajes directos"
        | "direktnachricht" | "direktnachrichten" => true,
        "message" | "messages" | "mention" | "mentions" | "unread message" | "unread messages"
        | "message non lu" | "messages non lus" | "mensaje" | "mensajes"
        | "nachricht" | "nachrichten" => {
            false
        }
        _ => return None,
    };
    let name = name.trim().trim_start_matches('@');
    if name.is_empty()
        || name.contains(", ")
        || name.starts_with('#')
        || name.chars().count() > 80
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(Badge {
        name: name.to_string(),
        count,
        direct,
    })
}

pub(super) struct Rail {
    pub badges: Vec<Badge>,
    pub home: IUIAutomationElement,
}

pub(super) fn read(a: &IUIAutomation, root: &IUIAutomationElement) -> Option<Rail> {
    unsafe {
        let kind = |id: i32| {
            a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(id))
                .ok()
        };
        let trees = root
            .FindAll(TreeScope_Descendants, &kind(UIA_TreeControlTypeId.0)?)
            .ok()?;
        let walker = a.ControlViewWalker().ok()?;
        for i in 0..trees.Length().ok()?.min(12) {
            let tree = trees.GetElement(i).ok()?;
            let parent = walker.GetParentElement(&tree).ok()?;
            if !parent
                .CurrentClassName()
                .ok()?
                .to_string()
                .split_whitespace()
                .any(|c| c.starts_with("guilds_"))
            {
                continue;
            }
            let first = walker.GetFirstChildElement(&tree).ok()?;
            let home = walker.GetFirstChildElement(&first).ok()?;
            let text = home
                .FindFirst(TreeScope_Descendants, &kind(UIA_TextControlTypeId.0)?)
                .ok()?;
            if !matches!(
                text.CurrentName().ok()?.to_string().as_str(),
                "Direct Messages" | "Messages privés" | "Mensajes directos" | "Direktnachrichten"
            ) {
                return None;
            }
            let mut row = first;
            let mut badges = Vec::new();
            for _ in 0..32 {
                row = walker.GetNextSiblingElement(&row).ok()?;
                if row
                    .CurrentClassName()
                    .ok()?
                    .to_string()
                    .split_whitespace().any(|c| c.starts_with("stack_"))
                {
                    if !matches!(
                        row.CurrentName().ok()?.to_string().as_str(),
                        "Servers" | "Serveurs" | "Servidores" | "Server"
                    ) {
                        return None;
                    }
                    return Some(Rail { badges, home });
                }
                // Some desktop clients expose the count on the row itself.
                if let Some(b) = row.CurrentName().ok().and_then(|s| badge(&s.to_string())) {
                    badges.push(b);
                    continue;
                }
                let texts = row
                    .FindAll(TreeScope_Descendants, &kind(UIA_TextControlTypeId.0)?)
                    .ok()?;
                for j in 0..texts.Length().ok()?.min(6) {
                    if let Some(b) =
                        badge(&texts.GetElement(j).ok()?.CurrentName().ok()?.to_string())
                    {
                        badges.push(b);
                        break;
                    }
                }
            }
        }
        None
    }
}

#[test]
fn require_named_count() {
    assert_eq!(badge("2 direct messages from Zoë").unwrap().count, 2);
    assert_eq!(badge("2 unread direct messages from Zoë").unwrap().name, "Zoë");
    assert_eq!(badge("1 message privé non lu de la part de Sam").unwrap().name, "Sam");
    assert!(badge("2 messages privés de Zoë").unwrap().direct);
    assert!(badge("1 mensaje directo de Sam").unwrap().direct);
    assert!(!badge("2 messages non lus de Sam").unwrap().direct);
    assert!(!badge("1 mention, Alex").unwrap().direct);
    for label in [
        "Unread messages, Server",
        "2 mentions",
        "0 messages, Sam",
        "1 mention, #chat",
        "1 mention, Sam, Server",
    ] {
        assert!(badge(label).is_none())
    }
}
