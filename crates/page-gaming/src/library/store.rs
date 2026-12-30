//! Only explicit imports and detail requests use the network. Never send
//! executable paths, process names or manual entries to a store.
use super::*;
use pixo_core::http::{self, Request};
use serde_json::Value;

const OWNED_LIMIT: u64 = 16 << 20;

/// Support the JSON returned by IPlayerService/GetOwnedGames as well as an
/// array of {appid, name}. Never use launch strings, icons or URLs from JSON.
pub fn import(path: &str) -> Result<Vec<Game>, String> {
    let p = Path::new(path);
    if !local(p) || !extension(p, "json") {
        return Err("Choose a local Steam JSON file.".into());
    }
    let raw = read(p, OWNED_LIMIT)
        .ok_or("Cannot read this file. Choose a Steam JSON file under 16 MB.")?;
    let mut games = owned(&serde_json::from_str(&raw).map_err(|_| "Invalid JSON file.")?)?;
    manifests::cached_art(&mut games);
    Ok(games)
}

fn owned(v: &Value) -> Result<Vec<Game>, String> {
    let data = v.get("response").unwrap_or(v);
    let list = data
        .get("games")
        .unwrap_or(data)
        .as_array()
        .ok_or("No game list found. Check Steam game privacy or the JSON format.")?;
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    for row in list {
        let Some(id) = row["appid"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .or_else(|| row["appid"].as_str()?.parse::<u32>().ok())
        else {
            continue;
        };
        let Some(name) = row["name"].as_str().map(str::trim) else {
            continue;
        };
        if !manifests::is_game(id, name)
            || name.len() > 512
            || name.chars().any(char::is_control)
            || !seen.insert(id)
        {
            continue;
        }
        games.push(Game {
            id: format!("steam:{id}"),
            name: name.to_owned(),
            store: "Steam".into(),
            installed: false,
            launch: format!("steam://install/{id}"),
            description: description(name).into(),
            ..Game::default()
        });
    }
    if games.is_empty() {
        return Err("No games found. Include both appid and name in the Steam export.".into());
    }
    games.sort_by_cached_key(|g| g.name.to_lowercase());
    Ok(games)
}

pub(super) fn fetch(req: Request, max: usize) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut overflow = false;
    let response = http::send_stream(&req.timeout(9000), &mut |chunk| {
        if data.len() + chunk.len() > max {
            overflow = true;
            return false;
        }
        data.extend_from_slice(chunk);
        true
    })
    .map_err(|_| "Steam unavailable. Check your connection.")?;
    match response.status {
        200 if !overflow => Ok(data),
        401 | 403 => Err("Steam denied access. Check the Web API key and game privacy.".into()),
        429 => Err("Too many Steam requests. Try again later.".into()),
        _ => Err("Steam could not return these details.".into()),
    }
}

/// A one-time request. Only the Steam Web API receives the key, in an HTTPS
/// header. It is never added to an address, an error, the cache or a Game.
pub fn steam_owned(steam_id: &str, api_key: &str) -> Result<Vec<Game>, String> {
    let id = steam_id.trim();
    let api_key = api_key.trim();
    if id.len() != 17 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Enter a 17-digit SteamID64.".into());
    }
    if api_key.len() != 32 || !api_key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Enter a 32-character Steam Web API key.".into());
    }
    let url = format!("https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?steamid={id}&include_appinfo=1&include_played_free_games=1&format=json");
    let bytes = fetch(
        Request::get(&url).header("x-webapi-key", api_key),
        OWNED_LIMIT as usize,
    )?;
    let mut games = owned(
        &serde_json::from_slice(&bytes).map_err(|_| "Steam returned unreadable game data.")?,
    )?;
    manifests::cached_art(&mut games);
    Ok(games)
}

fn store_json(url: &str) -> Result<Value, String> {
    let bytes = fetch(Request::get(url), 2 << 20)?;
    serde_json::from_slice(&bytes).map_err(|_| "No Steam Store details available.".into())
}

fn title(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn store_id(game: &Game) -> Result<u32, String> {
    if let Some(id) = game.id.strip_prefix("steam:") {
        return id.parse().map_err(|_| "Invalid Steam app ID.".into());
    }
    if !matches!(
        game.store.as_str(),
        "Epic Games"
            | "Rockstar Games"
            | "Riot Games"
            | "Xbox"
            | "Ubisoft Connect"
            | "GOG"
            | "EA"
            | "Battle.net"
    ) || game.folder.is_empty()
        || game.name.contains(['\\', '/'])
        || game.name.len() > 256
        || game.name.is_empty()
    {
        return Err("Store lookup is unavailable for this entry.".into());
    }
    let term = http::url_encode(&game.name);
    let results = store_json(&format!(
        "https://store.steampowered.com/api/storesearch/?term={term}&l=english&cc=US"
    ))?;
    let wanted = title(&game.name);
    results["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| {
            item["type"] == "app" && item["name"].as_str().is_some_and(|s| title(s) == wanted)
        })
        .and_then(|item| u32::try_from(item["id"].as_u64()?).ok())
        .ok_or_else(|| "No exact match in the Steam Store.".into())
}

fn cover(id: u32, url: &str) -> Option<String> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    if !matches!(
        host,
        "shared.fastly.steamstatic.com"
            | "cdn.akamai.steamstatic.com"
            | "shared.akamai.steamstatic.com"
            | "cdn.cloudflare.steamstatic.com"
            | "shared.cloudflare.steamstatic.com"
            | "cdn.fastly.steamstatic.com"
    ) || !path.contains(&format!("apps/{id}/"))
    {
        return None;
    }
    let dest = pixo_core::paths::data(&format!("gaming-art/steam-{id}.jpg"));
    if dest.is_file() {
        return Some(text(&dest));
    }
    let jpg = fetch(Request::get(url), 2 << 20).ok()?;
    (jpg.starts_with(&[0xff, 0xd8, 0xff])
        && jpg.ends_with(&[0xff, 0xd9])
        && pixo_core::store::write_bytes(&dest, &jpg, false))
    .then(|| text(&dest))
}

/// Enrich the selected game only. Cross-store matches affect art and text,
/// never identity, ownership or how the game launches.
pub fn metadata(game: &Game) -> Result<Game, String> {
    let id = store_id(game)?;
    let response = store_json(&format!(
        "https://store.steampowered.com/api/appdetails?appids={id}&l=english&filters=basic,developers,genres"
    ))?;
    let info = &response[id.to_string()]["data"];
    if info["steam_appid"] != id || !matches!(info["type"].as_str(), Some("game" | "demo" | "mod"))
    {
        return Err("No Steam Store description for this game.".into());
    }
    let mut game = game.clone();
    game.byline = [
        info["genres"][0]["description"].as_str(),
        info["developers"][0].as_str(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
    .collect::<Vec<_>>()
    .join("  ·  ");
    let description = info["short_description"]
        .as_str()
        .unwrap_or_default()
        .trim();
    if !description.is_empty() {
        game.description = description
            .chars()
            .take(1600)
            .collect::<String>()
            .replace("&quot;", "\"")
            .replace("&#039;", "'")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
    }
    if let Some(path) = info["header_image"].as_str().and_then(|url| cover(id, url)) {
        game.cover = path;
    }
    Ok(game)
}

/// Concise offline descriptions, including games without a Steam listing.
pub(super) fn description(name: &str) -> &'static str {
    match title(name).as_str() {
        "valorant" => "Two squads of five use agent abilities and precise gunplay to plant or defuse the Spike.",
        "leagueoflegends" => "Choose a champion, fight for control of the lanes and destroy the enemy Nexus with your team.",
        "teamfighttactics" => "Recruit champions, combine items and position your team between rounds in an eight-player strategy game.",
        "legendsofruneterra" => "Build a deck around Runeterra champions and take turns playing units and spells.",
        "2xko" => "Pair League of Legends champions and switch fighters mid-combo in two-on-two battles.",
        "grandtheftautov" | "grandtheftautovlegacy" | "grandtheftautovenhanced" => {
            "Switch between Michael, Franklin and Trevor as they plan heists and evade the law across Los Santos and Blaine County."
        }
        "reddeadredemption2" => "Ride with Arthur Morgan and the Van der Linde gang as they try to stay ahead of the law in 1899.",
        "fortnite" => "Drop onto the island, collect weapons and outlast rival squads, or explore games made by other players.",
        "rocketleague" => "Drive a rocket-powered car, take to the air and score goals in fast team matches.",
        "overwatch2" | "overwatch" => "Pick a hero and combine abilities with teammates to capture points and escort payloads.",
        "minecraft" | "minecraftforwindows" => "Mine resources, craft tools and build in a block world, alone or with friends.",
        "counterstrike2" => "Play round-based tactical matches where teams plant or defuse a bomb and manage equipment between rounds.",
        "dota2" => "Coordinate five heroes, control the map and break through to the opposing team’s Ancient.",
        "apexlegends" => "Choose a Legend and use squad abilities, movement and scavenged gear to survive the closing ring.",
        "thesims4" => "Create a household, design its home and shape your Sims’ careers and relationships.",
        "worldofwarcraft" => "Explore Azeroth, level your character and team up to take on dungeons and raids.",
        "diabloiv" => "Hunt demons across Sanctuary, gather loot and build your character around new skills and equipment.",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_never_provides_a_launch_target() {
        let games = owned(&serde_json::json!({"response":{"games":[
            {"appid":42,"name":"Été","launch":"cmd.exe","icon":"https://example.com/"},
            {"appid":"42","name":"Same ID"}, {"appid":"7/?","name":"Malformed"},
            {"appid":228980,"name":"Redistributables"}]}}))
        .unwrap();
        assert_eq!(games.len(), 1);
        assert!(!games[0].installed);
        assert!(games[0].icon.is_empty());
        assert_eq!(launch_target(&games[0]).unwrap().0, "steam://install/42");
        assert!(owned(&serde_json::json!({"response":{}})).is_err());
        assert!(steam_owned("not-a-steamid", "").is_err());
        assert!(steam_owned("76561190000000000", "\r\ninvalid").is_err());
    }
}
