# Privacy in Pixo

You can use Pixo without creating an account. This page explains what stays on your PC, when Pixo contacts an outside service and what to check before sharing a screenshot.

## On your PC

Pixo 4 keeps using `%APPDATA%\Pixo3` so you can pick up where you left off after an update. On first launch, Pixo can copy settings, notes, reminders, chats, clipboard items and activity history from the older `%APPDATA%\Pixo` folder. Your Pixo 2 profile stays separate. Changes you make later don’t sync between the two profiles.

- **Caps Lock** shows the current on or off state reported by Windows. The indicator doesn’t record what you type or add an entry to your notifications. You can turn it off with **Preferences → Alerts → System alerts**.

- **Audio** processes local files on your PC. When you start Live, Pixo processes the mix of every app on the playback device you select. Live does not use the microphone, save the stream or upload it.
- **Home, Hardware and Music** read system status, active media, audio devices and available sensor data. Optional battery helpers can query supported wireless receivers.
- **Gaming** reads local game libraries, shortcuts and folders you select. Game profiles, time in focus and performance reports stay on your PC. Pixo can also read local Steam achievement data and Playnite SuccessStory records. Clearing a recap leaves game saves and platform achievements alone.
- **Desks** saves layout names, app paths, window classes, display positions and window sizes in your local profile.
- **Search and Flow** can use file names, recent activity, app and window titles, notification text and information exposed through Windows accessibility. If Discord provides only an unread badge, **Load preview** opens the selected DM and reads its last visible message through Windows accessibility. This can mark the DM as read. The manual preview stays in memory until you leave the chat or close the notch. A reply goes through the destination app. Check the recipient and draft before sending.
- **Calls → Discord** reads room names, participants and chat controls through Windows accessibility. With the room open, Pixo can check the colored edges of visible call tiles for speaking activity. The Chat tab can show visible messages and small previews sampled from uncovered Discord attachments. These previews stay in memory on your PC. Replies go through the Discord desktop app when you send them. Check the destination above the tabs before pressing Enter.
- **Remote control** is optional. Pixo asks the local TailRemote app for its status and pairing link. The link can grant access to your PC, so keep it private. TailRemote can keep running after Pixo closes. Stop the host when you’re done. [Setup and access options](docs/PHONE-REMOTE.md).
- **Clipboard and Phone** can contain sensitive material. Use a trusted local network, keep the pairing link and QR code private, and end the session when you finish. Anyone with the link and network access may be able to reach the session.
- **AI usage** can read local usage logs. Claude and ChatGPT limits are off by default. When you enable a provider, Pixo uses the sign-in saved on this PC by Claude, Claude Code or Codex. It sends that sign-in only to the corresponding provider, Anthropic or OpenAI. The **Cost** tab shows estimates. Your bill may differ.
- **Notifications** are kept for the days you choose so Flow can show them. One-time codes are hidden before anything is saved.
- **Diagnostics** can include app names, activity, errors and file paths. Review screenshots and logs before posting them publicly.

Uninstalling the app may leave your profile and downloaded files on disk. Back up anything you want to keep before removing a profile.

## When information leaves your PC

### AI chat and voice

You can leave AI turned off. If you use it, your chosen provider (Google Gemini, Groq or OpenRouter) may receive your prompt, relevant conversation history, attachments, saved context, tool results or audio.

When you ask about your screen or the current page, Pixo can include a screenshot or text from the active window. Pixo excludes its own windows from the screenshot and doesn’t save the image in chat history.

The assistant uses your Windows permissions. It can read files, open apps, click, type, run commands and change data. By default, it asks for confirmation before running PowerShell scripts, typing into apps, pressing Enter or taking other actions it identifies as risky. After reading local data, it asks before going online again. Pixo treats text from files, websites and your screen as information. Check each proposed action before approving it.

### Other features

- **Search, media and downloads.** Looking things up, translating text, identifying songs and fetching lyrics, artwork or files can contact other services. When you paste a music link, Pixo may ask Spotify, Apple Music or Deezer for track details. To find a recording, Pixo sends the song title and artist, or the search words you typed, to YouTube or YouTube Music. Pixo downloads optional tools as needed.
- **Weather and Salat times.** Location searches or forecasts can send a place name or coordinates to the service used for that page. Enter a city manually if you prefer.
- **Search shortcut.** If Windows reports that your shortcut is already registered, Pixo uses a local keyboard hook to recognize that combination. The hook does not record or send keystrokes. Changing or disabling the shortcut removes the old hook.
- **Connectivity and updates.** Pixo checks GitHub for the latest release. Turn automatic checks on or off in **Preferences → Updates**. If you choose Install and restart, Pixo downloads the Windows installer from GitHub and checks its size and SHA-256 against the release information. It replaces the installed app and keeps your profile. Pixo stores the installer temporarily in your profile so it can reuse a verified download. The welcome page reads the version and release highlights locally. Network diagnostics can also contact external servers. As with other online requests, the service receives connection details such as your IP address.

## Services Pixo contacts

The table lists the services used by each feature and the information they can receive.

| Service | When | What it receives |
| --- | --- | --- |
| Steam Store and Steam Web API | Looking up game details or artwork, or choosing online library or achievement lookup | A game title or app ID. Online library and achievement requests also send your Steam ID and one-time Web API key to Steam. Pixo does not save the key. |
| Google Gemini, Groq, OpenRouter | AI chat, voice and pictures, with your own key | Your request and what goes with it (see above) |
| Bing, DuckDuckGo, Brave Search, Google News, Google Translate | AI searches, news and translations | The search words or the text to translate |
| Web pages the assistant reads | When it looks something up for you | An ordinary page request |
| Shazam | Song identification | A short audio fingerprint, never the recording, with an anonymous install ID |
| Apple iTunes Search, LRCLIB | Song details, artwork and lyrics | The song title and artist |
| Open-Meteo, Aladhan | Weather and Salat times | The place name or coordinates you chose |
| Yahoo Finance, CoinGecko, Frankfurter, ExchangeRate-API, open.er-api.com | Prices, charts and currency conversion | The symbol or the currencies |
| api.ipify.org, speedtest.net | Network check, when you run it | An ordinary request |
| api.qrserver.com | A QR code the assistant makes, if you ask for one | The text or link in the code |
| GitHub, Hugging Face | Update checks and first-time setup of yt-dlp, FFmpeg, QuickJS or Whisper | An ordinary download request |
| Anthropic, OpenAI | Claude and ChatGPT limits, only after you turn them on | The sign-in already kept on this PC by those apps |
| YouTube, Spotify, Apple Music, Deezer and other sites | Link lookups, music matching and pages you open | Page requests and search terms, such as song and artist names |

Pixo has no analytics, telemetry or account of its own.

For the previous app, see the [Pixo 2 privacy notes](https://github.com/Prism99-collab/Pixo/blob/v2.4.0/PRIVACY.md). Please leave personal files, access tokens and unredacted messages out of [public issues](https://github.com/Prism99-collab/Pixo/issues).
