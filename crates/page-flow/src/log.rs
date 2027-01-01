use pixo_core::{
    store,
    time::{iso_utc, local_from_unix, now_unix, parse_iso},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub key: String,
    pub kind: String,
    pub name: String,
    pub app: String,
    pub hint: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub seconds: u32,
    pub first: String,
    pub last: String,
    #[serde(skip)]
    pub window: Option<(isize, u32)>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Session {
    start: String,
    end: String,
    secs: BTreeMap<String, u32>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub pinned: bool,
    pub stage: usize,
    pub note: String,
    pub keys: Vec<String>,
    excluded: Vec<String>,
    pub hidden: bool,
    last_ask: String,
    last_answer: String,
    created: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Log {
    pub items: Vec<Item>,
    sessions: Vec<Session>,
    pub recent_from: String,
    #[serde(skip)]
    pub projects: Vec<Project>,
    #[serde(skip)]
    pub readonly: bool,
    #[serde(skip)]
    pruned_at: i64,
    #[serde(skip)]
    pub revision: u64,
}

pub fn foreground() -> Option<Item> {
    use windows::{
        core::PWSTR,
        Win32::{Foundation::CloseHandle, System::Threading::*, UI::WindowsAndMessaging::*},
    };
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut info).as_bool()
            && (pixo_core::time::tick_ms() as u32).wrapping_sub(info.dwTime) > 120_000
        {
            return None;
        }
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        result.ok()?;
        let exe = String::from_utf16_lossy(&buf[..len as usize]);
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0 {
            return None;
        }
        let app = Path::new(&exe).file_stem()?.to_str()?;
        // Unsupported and private windows get an ephemeral app name only.
        let mut item =
            parse(app, &String::from_utf16_lossy(&buf[..n as usize])).unwrap_or_else(|| Item {
                kind: "app".into(),
                name: app.into(),
                app: "Application".into(),
                ..Item::default()
            });
        item.window = Some((hwnd.0 as isize, pid));
        Some(item)
    }
}
fn matches_window(item: &Item, hwnd: windows::Win32::Foundation::HWND, saved: Option<u32>) -> bool {
    use windows::{
        core::PWSTR,
        Win32::{Foundation::CloseHandle, System::Threading::*, UI::WindowsAndMessaging::*},
    };
    unsafe {
        let mut current = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut current));
        if current == 0
            || current == std::process::id()
            || saved.is_some_and(|p| p != current)
            || !IsWindowVisible(hwnd).as_bool()
        {
            return false;
        }
        // Private/unsupported windows have no stored title or lookup key.
        if item.kind == "app" {
            return saved.is_some();
        }
        let mut buf = [0u16; 1024];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0
            || !parse(&item.app, &String::from_utf16_lossy(&buf[..n as usize]))
                .is_some_and(|v| v.key == item.key)
        {
            return false;
        }
        if saved.is_some() {
            return true;
        }
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, current) else {
            return false;
        };
        let mut len = buf.len() as u32;
        let result =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        result.is_ok()
            && Path::new(&String::from_utf16_lossy(&buf[..len as usize]))
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(&item.app))
    }
}

/// A saved title is only useful if it identifies one visible window of the same app.
/// Never switch to the new tab in a recycled window or pick between duplicates.
pub fn activate(item: &Item) -> bool {
    use windows::{
        core::BOOL,
        Win32::{
            Foundation::{HWND, LPARAM},
            UI::WindowsAndMessaging::*,
        },
    };
    struct Match<'a> {
        item: &'a Item,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
        let m = unsafe { &mut *(param.0 as *mut Match<'_>) };
        if matches_window(m.item, hwnd, None) && m.found.replace(hwnd).is_some() {
            m.found = None;
            return false.into();
        }
        true.into()
    }
    let saved = item.window.and_then(|(raw, pid)| {
        let h = HWND(raw as *mut _);
        matches_window(item, h, Some(pid)).then_some(h)
    });
    unsafe {
        let hwnd = if let Some(h) = saved {
            h
        } else {
            if item.key.is_empty()
                || item.path.is_some()
                || item.url.is_some()
                || item.kind == "app"
            {
                return false;
            }
            let mut m = Match { item, found: None };
            if EnumWindows(Some(visit), LPARAM(&mut m as *mut _ as isize)).is_err() {
                return false;
            }
            let Some(h) = m.found else { return false };
            h
        };
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd).as_bool()
    }
}
pub fn parse(app: &str, title: &str) -> Option<Item> {
    let title = title.replace(" — ", " - ").replace(" – ", " - ");
    let title = title.trim_start_matches(['●', '•', '*', ' ']);
    let mut name = title
        .rsplit_once(" - ")
        .map_or(title, |v| v.0)
        .trim()
        .to_string();
    let mut hint = String::new();
    let mut prefix = "file";
    let kind = match app.to_lowercase().as_str() {
        "chrome" | "msedge" | "firefox" | "brave" | "opera" | "vivaldi" | "arc" => {
            let lower = title.to_lowercase();
            if [
                "youtube",
                "twitch",
                "netflix",
                "tiktok",
                "instagram",
                "facebook",
                "twitter",
                "discord",
                "whatsapp",
                "messenger",
                "telegram",
                "slack",
                "spotify",
                "prime video",
                "disney+",
                "reddit",
                "kick",
                "snapchat",
                "pinterest",
                "gmail",
                "outlook",
                "mail",
                "incognito",
                "inprivate",
                "private browsing",
                "navigation privée",
                " - x - ",
            ]
            .iter()
            .any(|s| lower.contains(s))
            {
                return None;
            }
            if let Some((n, s)) = name.rsplit_once(" - ") {
                if matches!(s, "Personal" | "Personnel" | "Work" | "Travail")
                    || s.starts_with("Profile ")
                {
                    name = n.into()
                }
            }
            prefix = "tab";
            if name.to_lowercase().ends_with(".pdf") {
                prefix = "pdf";
                "pdf"
            } else if let Some((n, s)) = name.rsplit_once(" - Google ") {
                let k = match s {
                    "Docs" => "doc",
                    "Sheets" => "sheet",
                    "Slides" => "slides",
                    _ => "tab",
                };
                if k != "tab" {
                    prefix = "gdoc";
                    name = n.into()
                }
                k
            } else {
                "tab"
            }
        }
        "code" | "cursor" | "windsurf" | "vscodium" => {
            let (n, folder) = name.split_once(" - ").unwrap_or((&name, ""));
            hint = folder.to_string();
            name = n.to_string();
            prefix = "code";
            "code"
        }
        "winword" | "excel" | "powerpnt" => {
            for suffix in [
                " - Saved",
                " - Enregistré",
                " [Read-Only]",
                " [Compatibility Mode]",
                " [Lecture seule]",
            ] {
                name = name.trim_end_matches(suffix).to_string();
            }
            if matches!(
                name.trim_end_matches(|c: char| c.is_numeric() || c == ' '),
                "Document" | "Book" | "Presentation" | "Word" | "Excel" | "PowerPoint"
            ) {
                return None;
            }
            let (k, ext) = match app.to_lowercase().as_str() {
                "winword" => ("doc", ".docx"),
                "excel" => ("sheet", ".xlsx"),
                _ => ("slides", ".pptx"),
            };
            if Path::new(&name).extension().is_none() {
                name.push_str(ext)
            }
            k
        }
        "notepad" | "notepad++" | "sublime_text" => {
            Path::new(&name).extension()?;
            "doc"
        }
        "acrobat" | "acrord32" | "foxitpdfreader" | "foxitphantompdf" | "sumatrapdf"
        | "pdfxedit" | "pdfgear" | "nitropdf" => {
            let n = title.to_ascii_lowercase().find(".pdf")?;
            name = title.get(..n + 4)?.to_string();
            prefix = "pdf";
            "pdf"
        }
        _ => return None,
    };
    if matches!(
        name.to_lowercase().as_str(),
        "" | "new tab"
            | "nouvel onglet"
            | "nueva pestaña"
            | "neuer tab"
            | "untitled"
            | "sans titre"
            | "about:blank"
            | "start page"
            | "speed dial"
            | "home"
            | "accueil"
            | "welcome"
            | "settings"
            | "bienvenue"
            | "paramètres"
    ) {
        return None;
    }
    let key = if kind == "code" {
        format!("code:{hint}/{name}")
    } else {
        format!("{prefix}:{name}")
    }
    .to_lowercase();
    Some(Item {
        key,
        name,
        hint,
        kind: kind.into(),
        app: app.into(),
        ..Default::default()
    })
}

impl Log {
    pub fn load() -> Self {
        let work = store::load::<Self>("work.json");
        let projects = store::load("work-projects.json");
        let readonly = (work.is_none() && pixo_core::paths::data("work.json").exists())
            || (projects.is_none() && pixo_core::paths::data("work-projects.json").exists());
        let mut log = work.unwrap_or_default();
        log.projects = projects.unwrap_or_default();
        log.ensure_project_ids();
        log.readonly = readonly;
        log.items
            .sort_by_key(|i| std::cmp::Reverse(parse_iso(&i.last)));
        log
    }
    pub fn save(&self) -> bool {
        !self.readonly
            && store::save("work.json", self)
            && store::save("work-projects.json", &self.projects)
    }
    // Imported projects can lack IDs. A confirmation must never refer to two projects.
    fn ensure_project_ids(&mut self) {
        let mut seen = std::collections::HashSet::new();
        for (index, p) in self.projects.iter_mut().enumerate() {
            if p.id.is_empty() || !seen.insert(p.id.clone()) {
                let mut n = index;
                loop {
                    let id = format!("import-{n}");
                    if seen.insert(id.clone()) {
                        p.id = id;
                        break;
                    }
                    n += 1;
                }
            }
        }
    }
    pub fn create(&mut self, name: String) -> usize {
        let index = self.projects.len();
        let now = now_unix();
        let mut n = index;
        let mut id = format!("{now:x}-{n}");
        while self.projects.iter().any(|p| p.id == id) {
            n += 1;
            id = format!("{now:x}-{n}");
        }
        self.projects.push(Project {
            id,
            created: iso_utc(now_unix()),
            name,
            ..Default::default()
        });
        index
    }
    pub fn record(&mut self, mut item: Item, secs: u32, target: Option<usize>) {
        let now = now_unix();
        self.revision = self.revision.wrapping_add(1);
        let stamp = iso_utc(now);
        if now - self.pruned_at >= 3600 {
            self.pruned_at = now;
            self.items.retain(|i| {
                parse_iso(&i.last).unwrap_or(now) >= now - 14 * 86400 || i.path.is_some()
                    || (i.url.is_some() && self.projects.iter().any(|p| p.keys.contains(&i.key)))
            });
            self.sessions
                .retain(|s| parse_iso(&s.end).unwrap_or(now) >= now - 14 * 86400);
        }
        if let Some(n) = self.items.iter().position(|i| i.key == item.key) {
            let old = self.items.remove(n);
            item.seconds = old.seconds;
            item.first = old.first;
            item.path = item.path.or(old.path);
            item.url = item.url.or(old.url)
        } else {
            item.first = stamp.clone()
        }
        item.seconds = item.seconds.saturating_add(secs);
        item.last = stamp.clone();
        if secs > 0 {
            if self
                .sessions
                .last()
                .and_then(|s| parse_iso(&s.end))
                .is_none_or(|t| {
                    t > now || now - t > 900
                        || local_from_unix(t).day != local_from_unix(now).day
                        || local_from_unix(t).hour != local_from_unix(now).hour
                        || parse_iso(&self.recent_from).is_some_and(|cutoff| t <= cutoff)
                })
            {
                self.sessions.push(Session {
                    start: stamp.clone(),
                    ..Default::default()
                })
            }
            if let Some(session) = self.sessions.last_mut() {
                session.end = stamp;
                let duration = session.secs.entry(item.key.clone()).or_default();
                *duration = duration.saturating_add(secs)
            }
        }
        let existing = self
            .projects
            .iter()
            .position(|p| p.keys.contains(&item.key));
        let index = target.or(existing).or_else(|| {
            let related = self.items.iter().find(|i| {
                (!item.hint.is_empty() && item.hint == i.hint)
                    || item.name.split_whitespace().any(|word| {
                        word.len() > 4
                            && i.name
                                .split_whitespace()
                                .any(|w| w.eq_ignore_ascii_case(word))
                    })
                    || self.sessions.last().is_some_and(|s| {
                        s.secs.get(&item.key) >= Some(&30) && s.secs.get(&i.key) >= Some(&30)
                    })
            })?;
            let idx = self.projects.iter().position(|p| {
                !p.hidden && !p.excluded.contains(&item.key) && p.keys.contains(&related.key)
            });
            if idx.is_some() {
                return idx;
            }
            if self.projects.iter().any(|p| p.keys.contains(&related.key)) {
                return None;
            }
            let key = related.key.clone();
            let label = if item.hint.is_empty() {
                related.name.clone()
            } else {
                item.hint.clone()
            };
            let idx = self.create(label);
            self.projects[idx].keys.push(key);
            Some(idx)
        });
        if let Some(index) = target {
            self.move_item(index, &item.key);
        } else if let Some(index) = index {
            let project = &mut self.projects[index];
            if !project.keys.contains(&item.key) {
                project.keys.push(item.key.clone());
                project.excluded.retain(|k| k != &item.key)
            }
        }
        self.items.insert(0, item)
    }
    pub fn sessions(&self) -> impl Iterator<Item = (i64, &BTreeMap<String, u32>)> {
        self.sessions.iter().filter_map(|s| Some((parse_iso(&s.end)?, &s.secs)))
    }

    // Only for the sample page used by the screenshot renderer.
    pub(super) fn preview_hours(&mut self) {
        use pixo_core::time::{local_now,unix_from_local};
        let today=local_now();
        self.sessions.clear();
        for (hour,minutes) in [(7,11),(8,24),(9,39),(10,34),(11,15),(13,22),(14,47),(15,35),(16,16),(18,9)]{
            let end=unix_from_local(&pixo_core::time::LocalTime{hour,minute:50,second:0,..today});
            self.sessions.push(Session{start:iso_utc(end-minutes*60),end:iso_utc(end),
                secs:BTreeMap::from([(self.items[hour as usize%3].key.clone(),minutes as u32*60)])});
        }
    }
    pub fn preview_week(&mut self) {
        use pixo_core::time::{local_now, unix_from_local};
        let mut today = local_now();
        today.hour = 12;
        let noon = unix_from_local(&today);
        for (i, mins) in [42, 76, 54, 98, 21, 68].into_iter().enumerate() {
            let end = noon - (6 - i as i64) * 86400;
            self.sessions.insert(i, Session {
                start: iso_utc(end - mins * 60),
                end: iso_utc(end),
                secs: BTreeMap::from([(self.items[i % self.items.len()].key.clone(), mins as u32 * 60)]),
            });
        }
    }
    pub fn move_item(&mut self, index: usize, key: &str) {
        if index >= self.projects.len() {
            return;
        }
        for (i, project) in self.projects.iter_mut().enumerate() {
            if i == index {
                if !project.keys.iter().any(|k| k == key) {
                    project.keys.push(key.into());
                }
                project.excluded.retain(|k| k != key);
            } else if project.keys.iter().any(|k| k == key) {
                project.keys.retain(|k| k != key);
                if !project.excluded.iter().any(|k| k == key) {
                    project.excluded.push(key.into());
                }
            }
        }
    }
    pub fn exclude(&mut self, index: usize, key: &str) {
        let project = &mut self.projects[index];
        project.keys.retain(|k| k != key);
        project.excluded.push(key.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_and_social() {
        for t in [
            "Inbox - Gmail - Chrome",
            "Movie - YouTube - Chrome",
            "Secret - InPrivate - Edge",
            "New Tab - Chrome",
        ] {
            assert!(parse("chrome", t).is_none())
        }
    }
    #[test]
    fn office_and_browser_keys() {
        assert_eq!(
            parse("winword", "Pixo - design - Word").unwrap().key,
            "file:pixo - design.docx"
        );
        assert_eq!(
            parse("chrome", "Budget - Google Sheets - Google Chrome")
                .unwrap()
                .key,
            "gdoc:budget"
        );
        assert!(parse("excel", "Book1 - Excel").is_none())
    }
    #[test]
    fn project_ids_survive_import_and_same_second_removal() {
        let mut log = Log::default();
        log.projects = vec![Project::default(); 3];
        log.ensure_project_ids();
        log.create("First".into());
        log.create("Second".into());
        log.projects.remove(3);
        log.create("Third".into());
        let ids: std::collections::HashSet<_> = log.projects.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.len(), log.projects.len());
        assert!(!ids.contains(""));
    }
    #[test]
    fn manual_moves_leave_one_project_membership() {
        let mut log = Log::default();
        let a = log.create("A".into());
        let b = log.create("B".into());
        for target in [a, b, b, a] {
            log.move_item(target, "one");
        }
        assert_eq!(log.projects[a].keys, ["one"]);
        assert!(log.projects[a].excluded.is_empty() && log.projects[b].keys.is_empty());
        assert_eq!(log.projects[b].excluded, ["one"]);
    }
    #[test]
    fn a_link_saved_in_a_project_survives_recent_activity_pruning() {
        let mut log = Log::default();
        let p = log.create("A".into());
        let mut link = super::super::work::bookmark("https://example.org/brief").unwrap();
        link.last = iso_utc(now_unix() - 20 * 86400);
        log.projects[p].keys.push(link.key.clone());
        log.items.push(link);
        log.record(parse("notepad", "File.txt - Notepad").unwrap(), 5, None);
        assert_eq!(log.items.len(), 2);
    }
    #[test]
    fn tracking() {
        let mut l = Log::default();
        for name in ["lib.rs", "main.rs", "main.rs"] {
            l.record(
                parse("Code", &format!("● {name} - pixo - Visual Studio Code")).unwrap(),
                5,
                None,
            )
        }
        assert_eq!(l.items.len(), 2);
        assert_eq!(l.items[0].seconds, 10);
        assert_eq!(l.projects[0].keys.len(), 2);
        l.exclude(0, "code:pixo/main.rs");
        l.record(
            parse("Code", "main.rs - pixo - Visual Studio Code").unwrap(),
            5,
            None,
        );
        assert_eq!(l.projects[0].keys.len(), 1)
    }
}
