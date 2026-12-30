# Gaming recaps

Riot Games does not endorse Pixo. Pixo is independent and does not represent the views of Riot Games or the teams that make and manage its games. Riot Games and its game properties are trademarks or registered trademarks of Riot Games, Inc.

If a game is missing, choose **Gaming → … → Scan a games folder** or drop a folder onto the page. Pick the game's own folder or a library that contains the games. Pixo checks local files without launching them. For games it can't identify, use **+** and select the game executable or a Windows shortcut.

Choose a game in **Gaming**, then open **Recap**. Pixo counts time while the game has focus. It keeps per-game totals and the latest 30 performance reports per game, up to 240 reports across the library. FPS requires a working frame counter.

- **League of Legends** — Turn on **Track K / D / A** in Recap. After the game exits, open **Matches** and choose a row for its performance chart. A match needs a final event and one exact match for the local player in the [League Live Client Data API](https://developer.riotgames.com/docs/lol#live-client-data-api). Missing results stay blank. Closing early can leave a session with performance data only.
- **Valorant** — Playtime and available performance readings work locally. Online match data requires [Riot Sign On and a production key](https://developer.riotgames.com/docs/valorant#rso-integration). Pixo does not use private client credentials.
- **Steam** — Open **Achievements** to check the current user's local cache. This can show just highlights. **Steam online** checks the signed-in account through [GetPlayerAchievements](https://partner.steamgames.com/doc/webapi/ISteamUserStats#GetPlayerAchievements) with a one-time Web API key. Pixo sends the key only in a request header and doesn't save it. **Scan local** goes back to on-device data.
- **Other stores and standalone games** — If [SuccessStory](https://github.com/Lacro59/playnite-successstory-plugin) has already synced the game in Playnite, Pixo looks for an exact title in its local database when you open **Achievements**. Choose **Game stats** when the record contains named stats. Use **Link JSON** for a portable library, multiple matches, or a large database. For Steam games, a linked file takes priority until you choose **Unlink**. A local snapshot can be older than the last match.

**Clear scores** removes League match data and keeps playtime and performance. **Clear** removes that game's local recap and charts. Both require confirmation and the game must be closed. Neither changes platform achievements, linked files, or game saves.

## Implementation references

These are references for independent Rust code. Pixo does not redistribute their source, assets, SDKs or executables.

- [Riven](https://github.com/MingweiSamuel/Riven/tree/b7ceeff2c4b56ae78089b53b6edf5749ace1120f) — bounded backoff for unavailable endpoints. [License](https://github.com/MingweiSamuel/Riven/blob/b7ceeff2c4b56ae78089b53b6edf5749ace1120f/LICENSE)
- [SuccessStory](https://github.com/Lacro59/playnite-successstory-plugin/tree/36a09ba06e1e4875d6f7fc1ce5c832f37681d87f) — game record fields, unlock markers and named game stats. [License](https://github.com/Lacro59/playnite-successstory-plugin/blob/36a09ba06e1e4875d6f7fc1ce5c832f37681d87f/LICENSE)
- [Overwolf event sample](https://github.com/overwolf/events-sample-app/tree/73fa5f70b6e69620ad224a070f232d9570f02375) — enable only supported events for the relevant game. [License](https://github.com/overwolf/events-sample-app/blob/73fa5f70b6e69620ad224a070f232d9570f02375/LICENSE.md)

Before public distribution, check [Riot product registration](https://developer.riotgames.com/docs/lol#registration) and the applicable game policies. Code licenses do not grant access to platform data.
