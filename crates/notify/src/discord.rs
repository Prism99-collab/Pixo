//! Discord can display unread DMs without submitting a Windows notification.
//! Only the desktop app's accessible DM navigation links are inspected. No
//! transcript is read during a scan. Preview requires an explicit user action.
use crate::calls;
#[path = "discord_rail.rs"]
mod rail;
/// Only an explicit Discord server title proves the user is elsewhere.
/// Never retain window text or inspect conversation content.
fn server_title(title: &str) -> bool {
    let title = title.trim();
    let title = title.strip_prefix('(').and_then(|s| s.split_once(") "))
        .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(title, |(_, rest)| rest);
    let title = title.replace(['–', '—', '|'], "-");
    let parts: Vec<_> = title.split(" - ").map(str::trim).collect();
    matches!(parts.as_slice(), [room, guild, "Discord"] | ["Discord", room, guild]
        if room.starts_with('#') && room.len() > 1 && !guild.is_empty())
}

pub(crate) fn viewing_server() -> bool {
    use windows::Win32::{System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::*};
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() { return false; }
        let mut title = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        len < title.len() - 1 && server_title(&String::from_utf16_lossy(&title[..len]))
    }
}

#[test]
fn only_explicit_server_titles_distinguish_a_dm() {
    assert!(server_title("(2) #general | Design Club - Discord"));
    assert!(server_title("Discord | #art | Studio"));
    assert!(!server_title("@Sam - Discord"));
    assert!(!server_title("Discord | Friends"));
    assert!(!server_title("Sam | Project - Discord"));
}

pub fn is_row(id: &str) -> bool {
    channel(id).is_some() || id.starts_with("discord-rail:")
}
pub(crate) struct Scan {
    links: Vec<Link>,
    badges: Option<Vec<rail::Badge>>,
    pid: u32,
}
impl Scan {
    pub(crate) fn readable(&self) -> bool { !self.links.is_empty() || self.badges.is_some() }
}
use windows::Win32::{Foundation::HWND, System::Variant::VARIANT, UI::Accessibility::*};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Link {
    pub id: String,
    pub name: String,
    pub unread: bool,
}

pub(crate) fn valid_id(id: &str) -> bool {
    (15..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

pub fn channel(entry_id: &str) -> Option<&str> {
    entry_id.strip_prefix("discord-dm:").filter(|s| valid_id(s))
}

fn parse(url: &str, label: &str) -> Option<Link> {
    let id = url.strip_prefix("https://discord.com/channels/@me/")?;
    if !valid_id(id) {
        return None;
    }
    let mut title = label.trim();
    let mut unread = false;
    for prefix in [
        "unread, ",
        "unread message, ",
        "unread messages, ",
        "non lu, ",
        "non lue, ",
        "sin leer, ",
        "ungelesen, ",
    ] {
        if title
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        {
            title = &title[prefix.len()..];
            unread = true;
            break;
        }
    }
    let lower = title.to_lowercase();
    let marker = [
        " (direct message)",
        " (message privé)",
        " (message direct)",
        " (mensaje directo)",
        " (direktnachricht)",
    ]
    .into_iter()
    .find(|m| lower.contains(m))?;
    // Find original UTF-8 boundary, even when lowercase changes byte length.
    let (name, status) = title.rsplit_once(" (")?;
    if !status.to_lowercase().starts_with(&marker[2..])
        || status
            .to_lowercase()
            .get(marker.len() - 2..)
            .is_none_or(|tail| !tail.is_empty() && !tail.starts_with(','))
    {
        return None;
    }
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) || name.chars().count() > 80 {
        return None;
    }
    Some(Link {
        id: id.into(),
        name: name.into(),
        unread,
    })
}

fn links<T>(
    strict: bool,
    f: impl FnOnce(Vec<(Link, IUIAutomationElement)>, Option<rail::Rail>, &calls::Win) -> Option<T>,
) -> Option<T> {
    let wins = calls::visible_windows();
    let mut candidates = wins.iter().filter(|w| {
        let exe = std::path::Path::new(&w.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        matches!(
            exe.as_str(),
            "discord.exe" | "discordptb.exe" | "discordcanary.exe"
        ) && w.title.to_ascii_lowercase().contains("discord")
    });
    let w = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    calls::uia::with(|a| unsafe {
        let root = a.ElementFromHandle(HWND(w.hwnd as _)).ok()?;
        if root.CurrentProcessId().ok()? as u32 != w.pid {
            return None;
        }
        let rail = rail::read(a, &root);
        let condition = a
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_HyperlinkControlTypeId.0),
            )
            .ok()?;
        let links = root.FindAll(TreeScope_Descendants, &condition).ok()?;
        let len = links.Length().ok()?;

        if strict && len > 250 { return None; }
        let mut matches = Vec::new();
        for i in 0..len.min(250) {
            // Virtualized rows can disappear during a scan. Do not discard
            // every other DM or the independently captured rail on failure.
            let Ok(e) = links.GetElement(i) else { if strict {return None;} continue };
            let Ok(class) = e.CurrentClassName() else { if strict {return None;} continue };
            if !class.to_string().split_whitespace().any(|c| c.starts_with("link_") || c.starts_with("channelLink_")) { continue; }
            let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            else {
                continue;
            };
            let Ok(url) = p.CurrentValue() else { continue };
            let url = url.to_string();
            if !url.starts_with("https://discord.com/channels/@me/") {
                continue;
            }
            let Ok(label) = e.CurrentName() else { if strict {return None;} continue };
            if let Some(row) = parse(&url, &label.to_string()) {
                matches.push((row, e))
            }
        }
        f(matches, rail, w)
    })
}

pub(crate) fn scan() -> Option<Scan> {
    links(false, |v, rail, window| {
        Some(Scan {
            links: v.into_iter().map(|(row, _)| row).collect(),
            badges: rail.map(|r| r.badges),
            pid: window.pid,
        })
    })
}

/// Invoke one verified direct-message link only after explicit Open or Send.
pub fn open_dm(who: &str, channel: Option<&str>) -> bool {
    navigate(who, channel).is_some()
}

/// Only a user pressing Load preview may open a DM to obtain visible text.
/// The badge itself contains no text. Never fall back to the active chat.
pub fn load_preview(who: &str, row_id: &str) -> Option<String> {
    let id = channel(row_id);
    if id.is_none() && row_id.strip_prefix("discord-rail:") != Some(who) {
        return None;
    }
    let (hwnd, pid, channel) = navigate(who, id)?;
    for delay in [120, 180, 260, 400, 600] {
        std::thread::sleep(std::time::Duration::from_millis(delay));
        if let Some(text) = crate::reply::room::visible_dm(hwnd, pid, &channel) {
            return Some(text);
        }
    }
    None
}

fn navigate(who: &str, channel: Option<&str>) -> Option<(isize, u32, String)> {
    let name = who.trim().trim_start_matches('@').to_lowercase();
    // Only an explicit Open, Load preview or Send may switch the desktop client.
    // Resolve the exact channel again after navigation, never select by position.
    for attempt in 0..9 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(125));
        }
        let result = links(true, |v, rail, window| unsafe {
            if v.is_empty() {
                if attempt == 0 {
                    rail?
                        .home
                        .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        .ok()?
                        .Invoke()
                        .ok()?;
                }
                return Some(None);
            }
            let mut matches = v
                .iter()
                .filter(|(r, _)| r.name.trim_start_matches('@').to_lowercase() == name);
            let (row, el) = matches.next()?;
            if matches.next().is_some() || channel.is_some_and(|id| id != row.id) {
                return None;
            }
            let invoke = el
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .ok()?;
            let url = el
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()?
                .CurrentValue()
                .ok()?
                .to_string();
            let current = parse(&url, &el.CurrentName().ok()?.to_string())?;
            if current.id != row.id
                || current.name != row.name
                || !el.CurrentIsEnabled().ok()?.as_bool()
            {
                return None;
            }
            invoke.Invoke().ok()?;
            Some(Some((window.hwnd, window.pid, current.id)))
        });
        if let Some(target) = result? {
            return Some(target);
        }
    }
    None
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub entries: Vec<crate::notif_history::Entry>,
    previous: Vec<Link>,
    known: Vec<Link>,
    badges: Option<Vec<rail::Badge>>,
    pid: u32,
    last: u64,
    pub revision: u64,
}

impl Snapshot {
    pub fn ingest(
        &mut self,
        now: u64,
        wall: i64,
        scan: Option<Scan>,
    ) -> Vec<crate::notif_history::Entry> {
        let Some(scan) = scan else {
            self.badges = None;
            return self.update(now, wall, vec![]);
        };
        if scan.pid != self.pid {
            self.known.clear();
            self.previous.clear();
            self.badges = None;
            self.pid = scan.pid;
            if !self.entries.is_empty() {
                self.entries.clear();
                self.revision = self.revision.wrapping_add(1);
            }
        }
        let prior = std::mem::replace(&mut self.badges, scan.badges);
        if !scan.links.is_empty() {
            self.known = scan.links.clone();
        }
        let mut rows = scan.links;
        let mut increased = Vec::new();
        if let Some(current) = &self.badges {
            for b in current {
                if current.iter().filter(|other| other.name == b.name).count() != 1 {
                    continue;
                }
                let mut candidates = self.known.iter().filter(|r| r.name == b.name);
                let id = match (candidates.next(), candidates.next()) {
                    (Some(row), None) => row.id.clone(),
                    (None, None) if b.direct => format!("rail:{}", b.name),
                    _ => continue,
                };
                if let Some(row) = rows.iter_mut().find(|r| r.id == id) {
                    if !row.unread {
                        // The rail count can update before the list label.
                        // Only a rising, explicit DM badge on a verified name
                        // is stronger evidence than a stale read label.
                        let rising = b.direct && prior.as_ref().is_some_and(|old| {
                            old.iter().find(|x| x.name == b.name).map_or(0, |x| x.count) < b.count
                        });
                        let still_badged = b.direct && self.entries.iter().any(|e|
                            channel(&e.id) == Some(id.as_str()) && e.title == b.name);
                        if !rising && !still_badged { continue; }
                        row.unread = true;
                    }
                } else {
                    rows.push(Link {
                        id: id.clone(),
                        name: b.name.clone(),
                        unread: true,
                    });
                }
                if let Some(old) = &prior {
                    let count = old.iter().find(|x| x.name == b.name).map_or(0, |x| x.count);
                    // Link and count may arrive in successive frames. The first
                    // badge must not replay an already visible unread DM.
                    let existing = count == 0
                        && self
                            .entries
                            .iter()
                            .any(|e| e.title == b.name && !e.body.starts_with("Last seen"));
                    if !existing && b.count > count && now.saturating_sub(self.last) < 60_000 {
                        increased.push(b.name.clone());
                    }
                }
            }
        }
        let mut fresh = self.update(now, wall, rows);
        for row in &mut self.entries {
            if increased.contains(&row.title) && !fresh.iter().any(|e| e.id == row.id) {
                row.at_ms = wall;
                fresh.push(row.clone());
                self.revision = self.revision.wrapping_add(1);
            }
        }
        fresh
    }
    /// A first reading, an unseen row or a long gap can only populate Flow.
    /// Announce only a definite read → unread transition on the same DM.
    pub fn update(
        &mut self,
        now: u64,
        wall: i64,
        links: Vec<Link>,
    ) -> Vec<crate::notif_history::Entry> {
        // A server view or a transient accessibility failure is not a read
        // receipt. Retain last evidence in memory, without announcing it.
        if links.is_empty() {
            self.previous.clear();
            self.last = now;
            let before = self.entries.len();
            self.entries
                .retain(|e| wall.saturating_sub(e.at_ms) < 86_400_000);
            let mut changed = before != self.entries.len();
            for e in &mut self.entries {
                if !e.body.starts_with("Last seen") {
                    e.body = "Last seen unread · Open the Discord DM list to refresh".into();
                    changed = true;
                }
            }
            if changed {
                self.revision = self.revision.wrapping_add(1);
            }
            return Vec::new();
        }
        let mut fresh = Vec::new();
        let mut entries = Vec::new();
        for link in links.iter().filter(|l| l.unread) {
            let id = if link.id.starts_with("rail:") {
                format!("discord-{}", link.id)
            } else {
                format!("discord-dm:{}", link.id)
            };
            let ongoing = self
                .entries
                .iter()
                .find(|e| e.id == id && e.title == link.name);
            let e = crate::notif_history::Entry {
                id,
                app: "Discord".into(),
                title: link.name.clone(),
                at_ms: ongoing.map_or(wall, |e| e.at_ms),
                body: "Unread direct message · Open Discord to read".into(),
            };
            if ongoing.is_none()
                // Idle reads are 45 seconds apart. Require consecutive verified
                // samples and reject resume gaps, stale baselines and first reads.
                && now.saturating_sub(self.last) < 60_000
                && self
                    .previous
                    .iter()
                    .any(|p| !p.unread && p.id == link.id && p.name == link.name)
            {
                fresh.push(e.clone());
            }
            entries.push(e);
        }
        if entries != self.entries {
            self.revision = self.revision.wrapping_add(1);
            self.entries = entries;
        }
        self.previous = links;
        self.last = now;
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_transitions_only_and_no_replay_after_server_switch() {
        let mut s = Snapshot::default();
        let mut row = Link {
            id: "123456789012345678".into(),
            name: "Alex".into(),
            unread: true,
        };
        assert!(s.update(100, 100, vec![row.clone()]).is_empty());
        assert_eq!(s.entries.len(), 1);
        assert!(s.update(300, 300, vec![]).is_empty());
        assert!(s.entries[0].body.starts_with("Last seen"));
        assert!(s.update(400, 400, vec![row.clone()]).is_empty());
        assert_eq!(s.entries[0].at_ms, 100);
        row.unread = false;
        assert!(s.update(500, 500, vec![row.clone()]).is_empty());
        assert!(s.entries.is_empty());
        row.unread = true;
        assert_eq!(s.update(600, 600, vec![row.clone()]).len(), 1);
        assert!(s.update(700, 700, vec![row]).is_empty());
    }
    #[test]
    fn idle_read_to_unread_fires_once_and_resume_does_not_replay() {
        let mut s = Snapshot::default();
        let mut row = Link { id:"123456789012345678".into(), name:"Sam".into(), unread:false };
        assert!(s.update(1, 1, vec![row.clone()]).is_empty());
        row.unread = true;
        assert_eq!(s.update(48_001, 48_001, vec![row.clone()]).len(), 1);
        assert!(s.update(49_001, 49_001, vec![row.clone()]).is_empty());
        row.unread = false;
        s.update(50_001, 50_001, vec![row.clone()]);
        row.unread = true;
        assert!(s.update(130_001, 130_001, vec![row]).is_empty());
    }
    #[test]
    fn sidebar_hidden_badges_and_session_changes() {
        let mut state = Snapshot::default();
        let sample = |pid, list, count, direct| {
            Some(Scan {
                pid,
                links: if list {
                    vec![Link {
                        id: "123456789012345678".into(),
                        name: "Alex".into(),
                        unread: false,
                    }]
                } else {
                    vec![]
                },
                badges: Some(if count > 0 {
                    vec![rail::Badge {
                        name: "Alex".into(),
                        count,
                        direct,
                    }]
                } else {
                    vec![]
                }),
            })
        };
        assert!(state.ingest(1, 1, sample(1, true, 0, false)).is_empty());
        assert!(state.ingest(2, 2, sample(1, false, 0, false)).is_empty());
        let row = state.ingest(3, 3, sample(1, false, 1, false));
        assert_eq!(channel(&row[0].id), Some("123456789012345678"));
        assert!(state.ingest(4, 4, sample(1, false, 1, false)).is_empty());
        assert_eq!(state.ingest(5, 5, sample(1, false, 2, false)).len(), 1);
        assert!(state.ingest(6, 6, sample(2, false, 3, false)).is_empty());
        assert!(state.entries.is_empty());
        assert!(state.ingest(7, 7, sample(2, false, 4, false)).is_empty());
        assert!(state.ingest(8, 8, sample(2, false, 0, true)).is_empty());
        assert_eq!(state.ingest(9, 9, sample(2, false, 1, true)).len(), 1);
        assert!(state.ingest(10, 10, None).is_empty());
        assert!(state.ingest(11, 11, sample(2, false, 2, true)).is_empty());
    }
    #[test]
    fn a_rising_explicit_badge_can_precede_the_dm_list() {
        let mut state = Snapshot::default();
        let sample = |count, unread| Some(Scan {
            pid: 1,
            links: vec![Link { name:"Alex".into(), id:"123456789012345678".into(), unread }],
            badges: Some(if count == 0 { vec![] } else { vec![rail::Badge {
                name:"Alex".into(), count, direct:true,
            }] }),
        });
        assert!(state.ingest(1,1,sample(0,false)).is_empty());
        assert_eq!(state.ingest(2,2,sample(1,false)).len(),1);
        assert!(state.ingest(3,3,sample(1,false)).is_empty());
        assert_eq!(state.entries.len(),1);
        assert!(state.ingest(4,4,sample(1,true)).is_empty());
        assert!(state.ingest(5,5,sample(0,false)).is_empty());
        assert!(state.entries.is_empty());
    }
    #[test]
    fn exact_direct_navigation_only() {
        let url = "https://discord.com/channels/@me/123456789012345678";
        let row = parse(url, "unread, ! Zoë.🎵 (direct message), Offline").unwrap();
        assert_eq!(row.name, "! Zoë.🎵");
        assert!(row.unread);
        assert!(
            !parse(url, "Alex (direct message), Do Not Disturb")
                .unwrap()
                .unread
        );
        assert!(parse(url, "News (group message), 3 members").is_none());
        assert!(parse(&format!("{url}/123"), "A (direct message)").is_none());
        assert!(parse(
            "https://evil.org/channels/@me/123456789012345678",
            "A (direct message)"
        )
        .is_none());
    }
    #[test]
    #[ignore = "reads only aggregate desktop accessibility counts"]
    fn live_discord_counts() {
        let before = std::time::Instant::now();
        let scan = scan().expect("No unambiguous Discord window");
        println!("rail badge count {:?}", scan.badges.map(|b| b.len()));
        let v = scan.links;
        println!("scan in {} ms", before.elapsed().as_millis());
        println!(
            "DM links {} · unread {}",
            v.len(),
            v.iter().filter(|r| r.unread).count()
        );
    }
}
