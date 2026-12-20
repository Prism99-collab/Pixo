# Privacy in Pixo 3

You can use the notch without a Pixo account. Several pages use Windows data, and some features contact other services. Here’s what to consider before you turn them on or share a screenshot.

## On your PC

Pixo 3 keeps its profile in `%APPDATA%\Pixo3`. On a fresh start it can copy supported data from `%APPDATA%\Pixo`, including settings, notes, reminders, chats, clipboard items, and activity history. Your older profile stays separate. Changes made in either app afterwards do not sync.

- **Home, Hardware and Music** read system status, active media, audio devices and available sensor data. Optional battery helpers can query supported wireless receivers.
- **Search and Flow** can use file names, recent activity, app and window titles, notification text and information exposed through Windows accessibility. A reply goes through the destination app. Check the recipient and draft before sending.
- **Clipboard and Phone** can contain sensitive material. Use a trusted local network, keep the pairing link and QR code private, and end the session when you finish. Anyone with the link and network access may be able to reach the session.
- **AI usage** can read supported local usage logs. Limits may use an existing provider session. The Cost page shows estimates, which can differ from your bill.
- **Diagnostics** can include app names, activity, errors and file paths. Review screenshots and logs before posting them publicly.

Uninstalling the app may leave your profile and downloaded files on disk. Back up anything you want to keep before removing a profile.

## When information leaves your PC

- **AI chat and voice.** Requests can send your prompt, relevant conversation, attachments, saved context, tool results or audio to the configured provider. PC actions can read files, open apps, run commands and change data with your Windows permissions. Review tool access and use trusted documents. You can leave AI turned off.
- **Search, media and downloads.** Web searches, translations, lyrics, artwork, identification, links and downloads contact the corresponding websites or services. Larger optional tools download when required.
- **Weather and Salat times.** Location searches or forecasts can send a place name or coordinates to the service used for that page. Enter a city manually if you prefer.
- **Connectivity and updates.** Network diagnostics can contact external servers. Update checks request the public Pixo release information from GitHub. Downloads and other requests expose ordinary connection data such as your IP address to the receiving service.

For older versions see the [Pixo 2 privacy notes](https://github.com/Prism99-collab/Pixo/blob/v2.4.0/PRIVACY.md). Please leave personal files, access tokens and unredacted messages out of [public issues](https://github.com/Prism99-collab/Pixo/issues).
