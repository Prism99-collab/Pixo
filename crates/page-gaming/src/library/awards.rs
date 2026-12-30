//! Read-only, on-demand local snapshots. Never probe a different Steam user's
//! files. A linked SuccessStory export is read again each time this view opens.
use super::*;
use serde_json::Value;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

#[derive(Debug)]
pub(crate) struct Awards {
    pub source: &'static str,
    pub unlocked: u64,
    pub total: u64,
    pub highlights: Vec<(String, String)>,
    pub stats: Vec<(String, String)>,
}

fn steam_user() -> Option<u32> {
    let mut account = 0u32;
    let mut size = 4;
    // SAFETY: the destination has space for one DWORD.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam\\ActiveProcess"),
            w!("ActiveUser"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut account as *mut u32).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    (account != 0).then_some(account)
}
fn label(v: &Value) -> Option<String> {
    let name = v.as_str()?.trim();
    (!name.is_empty() && !name.chars().any(char::is_control))
        .then(|| name.chars().take(160).collect())
}

fn steam(raw: &str) -> Option<Awards> {
    let json: Value = serde_json::from_str(raw).ok()?;
    let data = &json
        .as_array()?
        .iter()
        .find(|item| item[0] == "achievements")?[1]["data"];
    let total = data["nTotal"].as_u64()?;
    let unlocked = data["nAchieved"].as_u64()?;
    if total == 0 || unlocked > total {
        return None;
    }
    let highlights = data["vecHighlight"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["bAchieved"] == true)
        .filter_map(|v| Some((label(&v["strName"])?, unlock_day(v["rtUnlocked"].as_u64()))))
        .take(unlocked.min(24) as usize)
        .collect();
    Some(Awards {
        source: "Steam cache",
        stats: vec![],
        total,
        unlocked,
        highlights,
    })
}

fn unlock_day(stamp: Option<u64>) -> String {
    let Some(t) = stamp.filter(|&t| t > 0 && t <= pixo_core::time::now_unix() as u64 + 86400)
    else {
        return String::new();
    };
    let date = pixo_core::time::local_from_unix(t as i64);
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

// Only named numeric records. Do not infer units, sum unrelated modes, or
// display account identifiers and internal API keys as stats.
fn named_stats(data: &Value) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for entry in data["ItemsStats"]
        .as_array()
        .into_iter()
        .flatten()
        .take(4096)
    {
        let Some(name) = label(&entry["DisplayName"]) else {
            continue;
        };
        let Some(value) = entry["Value"]
            .as_f64()
            .filter(|x| x.is_finite() && x.abs() < 1e12)
        else {
            continue;
        };
        if name.to_lowercase().contains("account")
            || name.eq_ignore_ascii_case("id")
            || name.to_lowercase().ends_with(" id")
        {
            continue;
        }
        let mut title = name;
        if let Some(mode) = label(&entry["Mode"]) {
            title = format!("{title} · {mode}")
        }
        if !seen.insert(title.to_lowercase()) {
            continue;
        }
        rows.push((
            title,
            format!("{value:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned(),
        ));
        if rows.len() == 256 {
            break;
        }
    }
    rows
}

fn success_story(raw: &str, name: &str) -> Option<Awards> {
    let data: Value = serde_json::from_str(raw).ok()?;
    if name.trim().is_empty()
        || data["Name"].as_str()?.trim().to_lowercase() != name.trim().to_lowercase()
        || data["IsIgnored"] == true
        || data["IsManual"] == true
    {
        return None;
    }
    let stats = named_stats(&data);
    let entries = data["Items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if entries.is_empty() && stats.is_empty() || entries.len() > 20000 {
        return None;
    }
    let mut unlocked = 0;
    let mut highlights = Vec::new();
    let mut ids = HashSet::new();
    for item in entries {
        if let Some(key) = label(&item["ApiName"]) {
            if !ids.insert(key) {
                return None;
            }
        }
        let stamp = item.get("DateUnlocked");
        if stamp.is_none_or(Value::is_null) {
            continue;
        }
        let date = stamp?.as_str()?;
        if date.starts_with("0001-") {
            continue;
        }
        if !valid_date(date) {
            return None;
        }
        unlocked += 1;
        if let Some(title) = label(&item["Name"]) {
            // SuccessStory marks an unlock with an unknown timestamp as 1982.
            let day = if date.starts_with("1982-") {
                String::new()
            } else {
                date[..10].to_owned()
            };
            highlights.push((title, day));
        }
    }
    highlights.sort_by(|a, b| b.1.cmp(&a.1));
    highlights.truncate(256);
    Some(Awards {
        source: "SuccessStory",
        stats,
        total: entries.len() as u64,
        unlocked,
        highlights,
    })
}

fn valid_date(date: &str) -> bool {
    let Some(iso) = date.get(..10) else {
        return false;
    };
    if !iso.bytes().enumerate().all(|(i, b)| {
        if matches!(i, 4 | 7) {
            b == b'-'
        } else {
            b.is_ascii_digit()
        }
    }) {
        return false;
    }
    let Some((year, md)) = iso.split_once('-') else {
        return false;
    };
    let Some((m, d)) = md.split_once('-') else {
        return false;
    };
    let (Ok(y), Ok(m), Ok(d)) = (year.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>()) else {
        return false;
    };
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)),
        _ => 0,
    };
    (1970..=9999).contains(&y)
        && (1..=days).contains(&d)
        && (date.len() == 10 || date.as_bytes()[10] == b'T')
}

pub(crate) fn read_for(game: &Game, path: Option<&Path>) -> Result<Awards, String> {
    if let Some(p) = path {
        if !local(p) || !extension(p, "json") {
            return Err("Choose a local SuccessStory JSON file".into());
        }
        return read(p, 8 << 20)
            .and_then(|buf| success_story(&buf, &game.name))
            .ok_or_else(|| "Choose the matching SuccessStory game file".into());
    }
    if game.id.starts_with("steam:") {
        // A signed-in user's launcher snapshot takes precedence over another
        // library's copy. Never fall back to a different account implicitly.
        return steam_snapshot(game);
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or("Playnite folder unavailable.")?;
    discover_story(&base.join(r"Playnite\ExtensionsData"), &game.name)
}
/// One explicit query for the signed-in Steam user. Never persist a key or ID.
pub(crate) fn steam_online(game: &Game, key: &str) -> Result<Awards, String> {
    let key = key.trim();
    if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Enter a 32-character Steam Web API key.".into());
    }
    let account = steam_user().ok_or("Sign in to Steam first.")?;
    let app = game
        .id
        .strip_prefix("steam:")
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or("Select a Steam game.")?;
    let steam_id = 76561197960265728u64 + u64::from(account);
    let url=format!("https://api.steampowered.com/ISteamUserStats/GetPlayerAchievements/v1/?appid={app}&steamid={steam_id}&l=english&format=json");
    let request = pixo_core::http::Request::get(&url).header("x-webapi-key", key);
    let bytes = store::fetch(request, 8 << 20)?;
    if steam_user() != Some(account) {
        return Err("Steam account changed. Try again.".into());
    }
    web_achievements(&bytes, &steam_id.to_string())
        .ok_or_else(|| "No records. Check Steam game privacy.".into())
}
fn web_achievements(bytes: &[u8], account: &str) -> Option<Awards> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    let data = &json["playerstats"];
    if data["success"] != true || data["steamID"].as_str() != Some(account) {
        return None;
    }
    let entries = data["achievements"].as_array()?;
    if entries.is_empty() || entries.len() > 20000 {
        return None;
    }
    let mut ids = HashSet::new();
    let mut rows = Vec::new();
    for entry in entries {
        if !ids.insert(label(&entry["apiname"])?) {
            return None;
        }
        match entry["achieved"].as_u64()? {
            0 => continue,
            1 => {}
            _ => return None,
        }
        let time = entry["unlocktime"].as_u64().unwrap_or(0);
        rows.push((
            time,
            label(&entry["name"]).unwrap_or_else(|| "Unlocked achievement".to_owned()),
        ))
    }
    rows.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let unlocked = rows.len() as u64;
    Some(Awards {
        source: "Steam online",
        unlocked,
        total: entries.len() as u64,
        stats: Vec::new(),
        highlights: rows
            .into_iter()
            .take(256)
            .map(|(t, name)| (name, unlock_day(Some(t))))
            .collect(),
    })
}
fn steam_snapshot(game: &Game) -> Result<Awards, String> {
    let app = game
        .id
        .strip_prefix("steam:")
        .and_then(|id| id.parse::<u32>().ok())
        .ok_or("Link a local SuccessStory file for this game.")?;
    let account = steam_user().ok_or("Sign in to Steam, then refresh.")?;
    let folder = manifests::steam_client().ok_or("Steam library unavailable.")?;
    let p = folder.join(format!("userdata/{account}/config/librarycache/{app}.json"));
    let data = read(&p, 8 << 20)
        .and_then(|raw| steam(&raw))
        .ok_or("Open this game’s page in Steam, then refresh.")?;
    if steam_user() != Some(account) {
        return Err("Steam account changed. Refresh to retry.".into());
    }
    Ok(data)
}

// Limit automatic lookups to the plugin database, and only when the user
// opens Achievements. Larger/portable databases can link a file explicitly.
fn discover_story(root: &Path, name: &str) -> Result<Awards, String> {
    const LIMIT: &str = "Large library. Link this game’s JSON instead.";
    let mut left = 24u64 << 20;
    let mut count = 0;
    let mut found = None;
    for plugin in [
        "cebe6d32-8c46-4459-b993-5a5189d60788",
        "playnite-successstory-plugin",
    ] {
        let dir = root.join(plugin).join("SuccessStory");
        if !local(&dir) || !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(dir).map_err(|_| "Can’t read SuccessStory.")? {
            let entry = entry.map_err(|_| "Can’t read SuccessStory.")?;
            count += 1;
            if count > 512 {
                return Err(LIMIT.into());
            }
            let path = entry.path();
            if !extension(&path, "json") || !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem.len() != 36
                || !stem.bytes().enumerate().all(|(i, c)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        c == b'-'
                    } else {
                        c.is_ascii_hexdigit()
                    }
                })
            {
                continue;
            }
            let len = entry.metadata().map_err(|_| "Can’t read game data.")?.len();
            if len > left || len > 8 << 20 {
                return Err(LIMIT.into());
            }
            left -= len;
            let Some(raw) = read(&path, len) else {
                continue;
            };
            if let Some(data) = success_story(&raw, name) {
                if found.is_some() {
                    return Err("Multiple matches. Link one game file.".into());
                }
                found = Some(data)
            }
        }
    }
    found.ok_or_else(|| "No matching SuccessStory record on this PC.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steam_online_matches_account_and_hides_locked_entries() {
        let raw=br#"{"playerstats":{"steamID":"42","success":true,"achievements":[{"apiname":"found","name":"Goal","achieved":1,"unlocktime":0},{"apiname":"hidden","name":"Secret","achieved":0}]}}"#;
        let a = web_achievements(raw, "42").unwrap();
        assert_eq!((a.total, a.unlocked), (2, 1));
        assert_eq!(a.highlights, [("Goal".into(), String::new())]);
        assert!(web_achievements(raw, "41").is_none());
        assert!(web_achievements(br#"{"playerstats":{"success":false}}"#, "42").is_none());
    }
    #[test]
    fn unlocked_highlights_only() {
        let s = r#"[["achievements",{"data":{"nTotal":5,"nAchieved":2,"vecHighlight":[{"strName":"Secret","bAchieved":false},{"strName":"Flight","bAchieved":true}]}}]]"#;
        let a = steam(s).unwrap();
        assert_eq!(a.highlights, [("Flight".into(), String::new())]);
        assert_eq!(a.unlocked, 2);
        assert!(steam(&s.replace(":5", ":1")).is_none());
    }
    #[test]
    fn automatic_success_story_requires_a_unique_match() {
        let root = std::env::temp_dir().join(format!(
            "pixo-awards-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = root
            .join("cebe6d32-8c46-4459-b993-5a5189d60788")
            .join("SuccessStory");
        fs::create_dir_all(&db).unwrap();
        let record = r#"{"Name":"Game","Items":[{"Name":"First","DateUnlocked":"2025-01-02"},{"Name":"Second","DateUnlocked":"2025-10-12"}],"ItemsStats":[{"DisplayName":"Wins","Value":12},{"DisplayName":"Account ID","Value":42},{"Name":"api_index","Value":123}]}"#;
        fs::write(db.join("00000000-1234-5678-9012-000000000001.json"), record).unwrap();
        let a = discover_story(&root, "game").unwrap();
        assert_eq!(a.highlights[0].0, "Second");
        assert_eq!(a.stats, [("Wins".into(), "12".into())]);
        assert!(discover_story(&root, "Game II").is_err());
        fs::write(db.join("00000000-1234-5678-9012-000000000002.json"), record).unwrap();
        assert!(discover_story(&root, "Game")
            .unwrap_err()
            .contains("Multiple"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn no_fake_unlock_date_or_achievement_totals() {
        let v = success_story(
            r#"{"Name":"Game","Items":[{"Name":"First","DateUnlocked":"1982-01-01T00:00:00"}]}"#,
            "Game",
        )
        .unwrap();
        assert_eq!(v.unlocked, 1);
        assert!(v.highlights[0].1.is_empty());
        let stats = success_story(
            r#"{"Name":"Game","ItemsStats":[{"DisplayName":"Wins","Value":30}]}"#,
            "Game",
        )
        .unwrap();
        assert_eq!(stats.total, 0);
        assert_eq!(stats.stats[0].1, "30");
    }
    #[test]
    fn require_the_exact_game_and_valid_records() {
        let s = r#"{"Name":"Game","Items":[{"Name":"First","DateUnlocked":"2024-02-29T10:00:00Z"},{"Name":"Secret","DateUnlocked":null}]}"#;
        assert_eq!(success_story(s, "Game").unwrap().unlocked, 1);
        assert!(success_story(s, "Game II").is_none());
        assert!(success_story(&s.replace("2024", "2023"), "Game").is_none());
        assert!(success_story(
            &s.replace("{\"Name\":\"Game\"", "{\"IsManual\":true,\"Name\":\"Game\""),
            "Game"
        )
        .is_none());
    }
    #[test]
    #[ignore = "read-only test of current Steam user's library cache"]
    fn local_steam() {
        let Some(user) = steam_user() else {
            println!("No active Steam account");
            return;
        };
        let root = manifests::steam_client()
            .unwrap()
            .join(format!("userdata/{user}/config/librarycache"));
        let count = files(&root)
            .filter(|p| extension(p, "json"))
            .take(100)
            .filter(|p| read(p, 8 << 20).and_then(|buf| steam(&buf)).is_some())
            .count();
        println!("{count} cached achievement sets");
    }
}
