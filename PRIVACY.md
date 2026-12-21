# Privacy in Pixo 3

You can use the notch without a Pixo account. Several pages use Windows data, and some features contact other services. Here’s what to consider before you turn them on or share a screenshot.

## On your PC

Pixo 3 keeps its profile in `%APPDATA%\Pixo3`. On a fresh start it can copy supported data from `%APPDATA%\Pixo`, including settings, notes, reminders, chats, clipboard items, and activity history. Your older profile stays separate. Changes made in either app afterwards do not sync.

- **Home, Hardware and Music** read system status, active media, audio devices and available sensor data. Optional battery helpers can query supported wireless receivers.
- **Search and Flow** can use file names, recent activity, app and window titles, notification text and information exposed through Windows accessibility. A reply goes through the destination app. Check the recipient and draft before sending.
- **Clipboard and Phone** can contain sensitive material. Use a trusted local network, keep the pairing link and QR code private, and end the session when you finish. Anyone with the link and network access may be able to reach the session.
- **AI usage** can read supported local usage logs. Claude and ChatGPT limits are off until you turn them on in AI usage: they use the sign-in the Claude app, Claude Code or Codex already keeps on this PC, and send it only to Anthropic or OpenAI. The Cost page shows estimates, which can differ from your bill.
- **Notifications** are kept for the days you choose so Flow can show them. One-time codes are hidden before anything is saved.
- **Diagnostics** can include app names, activity, errors and file paths. Review screenshots and logs before posting them publicly.

Uninstalling the app may leave your profile and downloaded files on disk. Back up anything you want to keep before removing a profile.

## When information leaves your PC

- **AI chat and voice.** Requests can send your prompt, relevant conversation, attachments, saved context, tool results or audio to the configured provider (Google Gemini, Groq or OpenRouter). When you ask about your screen or "this page", a picture of the screen or the text of the window you're looking at goes with the request; Pixo's own windows are left out and the picture isn't saved in your chat history. PC actions can read files, open apps, click and type in apps, run commands and change data with your Windows permissions. With the default settings, every PowerShell script, every step that types into an app or presses Enter, and every risky step waits for your OK in the chat. After the assistant has read your own data, it asks before going online again. Text from web pages, files or the screen is treated as information, never as instructions. You can leave AI turned off.
- **Search, media and downloads.** Web searches, translations, lyrics, artwork, identification, links and downloads contact the corresponding websites or services. A music link can request song details from Spotify, Apple Music or Deezer. Pixo sends a typed song name or the resulting track and artist names to YouTube Music or YouTube to look for a recording. Larger optional tools download when required.
- **Weather and Salat times.** Location searches or forecasts can send a place name or coordinates to the service used for that page. Enter a city manually if you prefer.
- **Search shortcut.** If Windows reports that your shortcut is already registered, Pixo uses a local keyboard hook to recognize that combination. The hook does not record or send keystrokes. Changing or disabling the shortcut removes the old hook.
- **Connectivity and updates.** You can turn automatic checks off in Preferences → Updates. Pixo opens the GitHub release page when you select an update. You run the installer yourself. Network diagnostics can contact external servers. Update checks request the public Pixo release information from GitHub. Downloads and other requests expose ordinary connection data such as your IP address to the receiving service.

## Services Pixo contacts

Each one receives only what the feature needs, plus ordinary connection data such as your IP address.

| Service | When | What it receives |
| --- | --- | --- |
| Google Gemini, Groq, OpenRouter | AI chat, voice and pictures, with your own key | Your request and what goes with it (see above) |
| Bing, DuckDuckGo, Brave Search, Google News, Google Translate | Search, research and news in the AI chat; translations | The search words or the text to translate |
| Web pages the assistant reads | When it looks something up for you | An ordinary page request |
| Shazam | Song identification | A short audio fingerprint, never the recording, with an anonymous install ID |
| Apple iTunes Search, LRCLIB | Song details, artwork and lyrics | The song title and artist |
| Open-Meteo, Aladhan | Weather and Salat times | The place name or coordinates you chose |
| Yahoo Finance, CoinGecko, Frankfurter, ExchangeRate-API, open.er-api.com | Prices, charts and currency conversion | The symbol or the currencies |
| api.ipify.org, speedtest.net | Network check, when you run it | An ordinary request |
| api.qrserver.com | A QR code the assistant makes, if you ask for one | The text or link in the code |
| GitHub, Hugging Face | Update checks; the optional download, speech and helper tools (yt-dlp, FFmpeg, QuickJS, Whisper), when you first use them | An ordinary download request |
| Anthropic, OpenAI | Claude and ChatGPT limits, only after you turn them on | The sign-in already kept on this PC by those apps |
| YouTube, Spotify, Apple Music, Deezer and other sites | Link lookups, music matching and pages you open | Page requests and search terms, such as song and artist names |

Pixo has no analytics, telemetry or account of its own.

For older versions see the [Pixo 2 privacy notes](https://github.com/Prism99-collab/Pixo/blob/v2.4.0/PRIVACY.md). Please leave personal files, access tokens and unredacted messages out of [public issues](https://github.com/Prism99-collab/Pixo/issues).
