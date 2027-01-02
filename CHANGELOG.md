# Changelog

## [4.2.0] — 2027-01-02

### Faster searches and smoother page changes

Start typing an app name, change your mind halfway through, then switch pages. Pixo now stops work on the old search sooner. It also picks up changes to your apps and files even when the total number of results stays the same.

- **Search** checks open windows in the background so you can keep typing.
- **Downloads** loads previews around the rows you can see. Removing a download while it’s stopping no longer lets another job take its slot too early.
- **Music** prepares cover art and the blurred background off the main thread. If you skip a few tracks, an older cover can’t replace the current one.
- **Navigation** keeps keystrokes and scrolling on the page you’re using while the previous page slides away.

### How to update

Open **Preferences → Updates** and choose **Install and restart**. Your profiles and settings stay in place.

For a first install, choose **x64** for Intel or AMD, or **ARM64** for Windows on Arm. Both installers are unsigned. You can check your download against **SHA256SUMS.txt** below.

[Setup and help](https://github.com/Prism99-collab/Pixo/blob/v4.2.0/docs/GUIDE.md) · [Full changes](https://github.com/Prism99-collab/Pixo/compare/v4.1.0...v4.2.0)

## [4.1.0] — 2027-01-01

### One setup for work, another for after hours

Try a quiet setup for work and a more colorful one for music or games. Open **Preferences → Profiles**, choose **Save as new**, and give it a name. You can switch from the top of the notch without reopening Preferences.

- Your current setup becomes **Default** on your first update to 4.1. Save up to 16 profiles with their own colors, layout, shortcuts, animation timing and sounds.
- Swipe left on a card or click its pencil to rename it, duplicate it or replace its saved settings. The pencil in the quick switcher opens that profile for editing without switching to it.
- Your accounts, keys and privacy choices stay separate from profiles.

### A closer look at your PC

Wondering when the network slowed down or how high the CPU spiked? Move the pointer across a **Hardware** chart to see the reading and how long ago it was recorded. You can still click through to the detailed view.

### Smaller changes you’ll notice

- **Music and Home** follow the most recently started media session. When you pause it, Pixo looks for another session that’s still playing. Click the shorter Music visualizer to try Helix, Comet or Halo.
- **Flow** puts notifications and alerts in one place. Open a recent file, jump to its folder or follow an alert to its source when available.
- **Ask AI** now has an **Open chat** button. You can also press **Tab** to open the full conversation without sending a message.
- **Neon** gets subtler page details and clearer sliders that reach the end of the track at 100%.

### How to update

Open **Preferences → Updates** and choose **Install and restart**. You can keep your existing installation and settings.

For a first install, choose **x64** for Intel or AMD, or **ARM64** for Windows on Arm. The installers are unsigned. **SHA256SUMS.txt** lists the checksum for each download.

[Setup and help](https://github.com/Prism99-collab/Pixo/blob/v4.1.0/docs/GUIDE.md) · [Full changes](https://github.com/Prism99-collab/Pixo/compare/v4.0.0...v4.1.0)

## [4.0.0] — 2026-12-31

### A quieter way to check Caps Lock

Tap Caps Lock and Pixo briefly shows **Caps On** or **Caps Off**. Even the thin Line opens just enough to show the change, then slips back into place. There’s no sound to interrupt you.

**Gaming** now takes your first keystroke when you click **Find a game**. Press **Ctrl+F** in the library to jump back to search. Large collections filter as you type without sorting every game again.

**Toolbox** reads photos directly from disk to use less memory while resizing. If a conversion needs FFmpeg, Pixo asks before downloading it and checks the files before reusing them.

### A few more fixes

- **Ask Pixo** loads the chat list without reading every attachment into memory.
- **Scrolling** stops at the spot where you let go, even in a short list. Holding the scrollbar still no longer keeps the page redrawing.
- **First launch** starts with the Original theme, the Classic island, page transitions, Pixo’s face and sounds. You choose whether Pixo starts with Windows. Updating keeps your saved preferences.
- **Preferences** now finds the System alerts switch when you search for “Caps Lock”. That switch also controls Wi-Fi and power alerts.

### Getting Pixo 4

Already using Pixo 3.0.4 or later? Open **Preferences → Updates** and choose **Install and restart**. You can leave the existing installation and profile folders in place.

For a new installation, download **x64** for Intel or AMD, or **ARM64** for Windows on Arm. The installers are unsigned. You can compare your download with **SHA256SUMS.txt** on the [release page](https://github.com/Prism99-collab/Pixo/releases/tag/v4.0.0).

[Setup and help](https://github.com/Prism99-collab/Pixo/blob/v4.0.0/docs/GUIDE.md) · [Full changes](https://github.com/Prism99-collab/Pixo/compare/v3.9.0...v4.0.0)

## [3.9.0] — 2026-12-31

### A smaller alert for the little things

Copy an image and you’ll see a small **Copied** banner with **Open** right beside it. Longer messages get more room. This works in Notch, Dynamic Island and Line mode.

- **Line** has a softer finish and a rounded edge. Even at 2 px, you can see how far a song has played. Hovering over a long line no longer makes it shrink.
- **Gaming** has a compact grid for larger libraries. Use the grid button to fit more titles on screen without losing your place. Select a game and its icon colors carry into the highlight.
- **Music** checks again when a browser sends artwork late. Pixo also checks the artist and track title more closely so a remix is less likely to get the original cover.

### Get 3.9.0

Already on 3.8.0? Open **Preferences → Updates** and choose **Install and restart** when offered. Both builds of 3.8.0 can update this way.

For a fresh install, choose **x64** for Intel or AMD, or **ARM64** for Windows on Arm. The installers are unsigned. You can check your download against `SHA256SUMS.txt`.

[Full changes](https://github.com/Prism99-collab/Pixo/compare/v3.8.0...v3.9.0)

## [3.8.0] — 2026-12-30

**Already on 3.8.0?** Run the installer again to get these changes. This revision adds new face reactions and removes League match tracking. Your playtime and performance history stay in place. The version number hasn’t changed, so Pixo won’t offer this build automatically.

### Your games, one click from the notch

Open **Gaming** right after Hardware. Pin a favorite, hit **Play**, then come back after the match. **Recap** shows how long you played and, when frame data is available, your average FPS and 1% lows.

- **Missing a game?** Drop its folder onto Gaming, scan a library on another drive, or choose **+** to add a shortcut.
- **Play on your terms.** Set volume, quiet notifications, choose an FPS overlay and add a break reminder for each game.
- **Dig into a session.** Browse performance charts and compare recent runs. Steam achievements and local Playnite SuccessStory records are available for supported games. League of Legends and Valorant show playtime and available performance data only.

### See what your CPU is doing

In **Hardware → CPU**, each logical processor has a tiny piston. Open a demanding app and watch the busy threads rise. The pistons settle when the readings do, and smaller charts switch to a compact view.

### Watch the little face next to each page title

Pixo bundles up on cold days, peers through a magnifying glass in Search and notices unread chats in Flow. Play a song on Home and watch Pixo nod along. You can turn the movement down in Preferences.

### A few details you’ll feel

- **Flow → Chats** shows the message when Windows supplies the text. If Discord sends only an unread badge, choose **Load preview** to open that DM and see the last visible message. Discord may mark it read. You can leave Windows banners off and keep Notification Center on.
- **Music** shows the time under your pointer before you seek.
- **Tools** has a minute marker that follows the wheel. **Cleanup** has a clearer gauge for RAM and disk usage.
- The quick menu opens and closes more smoothly. File stacks fan out, equalizer faders respond to your touch, and progress bars follow transfers in smaller steps.

## [3.7.3] — 2026-12-29

Spin the mouse wheel over the bottom icons, then reverse direction. The page and its marker now turn back together, even if the last slide is still moving.

### Meet Pixo Face 2.0

Drop a file onto the notch and watch Pixo reach for it. A new message gets a tiny envelope, and the hat sways as Pixo turns. After a few quiet minutes, the face settles into a sleeping pose.

Open **Preferences → Appearance → Face** to preview **Calm**, **Companion**, **Playful** and **Cyber**. You can adjust expression intensity, reaction frequency and head movement separately. Companion is the default.

### Faster ways to get things done

- **Search** opens with a cleaner layout on **Alt + Space**. Use the filter beside the search box or press **Ctrl + 1–4** to switch between all results, apps, files and folders.
- **Ask Pixo** can save routines on this PC. With AI tools enabled, try `/routine Work = volume 30 then open Pixo Hardware`. Next time, type `/run Work` to review the steps before running them. Use `/routine` to see your saved routines.
- **Clipboard** lets you mark favorites, group clips into collections and filter pinned snippets.
- **Desks** adds a background color and optional live thumbnails for each workspace.
- **Flow** has a **Day** view for exploring tracked activity by hour.
- **Music** picks up colors from the album cover. **Hardware** keeps brief spikes visible and draws the newest reading at the edge of the chart.

### Get the update

In Pixo, open **Preferences → Updates**. For a fresh install, choose **x64** for Intel or AMD PCs and **arm64** for Windows on Arm. The installers are unsigned. You can verify them with [SHA256SUMS.txt](https://github.com/Prism99-collab/Pixo/releases/download/v3.7.3/SHA256SUMS.txt).

## [3.7.2] — 2026-12-28

Try typing **“Open Edge and Spotify”** in Ask Pixo. You can now launch several apps in one request, then ask Pixo to **“Minimize Edge”** or **“Restore Spotify”** when you want to switch focus.

### Ask Pixo

- **Find an app by what it does.** Try “Open my browser” or “Open a video editor.” If Pixo offers a few matches, type the name you want. With search learning enabled, your picks help rank future matches on this PC.
- **Jump to a folder.** “Open my downloads” goes straight to your Windows Downloads folder. App requests now use the launcher directly, so they don’t have to wait for a file search.
- **Keep control of AI tools.** Pixo checks your web, memory and tools preferences before offering an action to the assistant and again before running it.

### Around the notch

- Pixo’s eyes lead and its head follows with a slight tilt. Move the pointer away and it settles back into place.
- Sliders catch quick clicks and the last bit of a drag. Changing scroll direction feels more immediate, especially in long lyrics.
- **Calls** keeps your latest call at the top even if it ends while history is loading. In **Weather**, picking another day in week two no longer sends you back to week one.
- Multi-step AI requests use fewer copies of your chat and images. **Music** spends less time laying out lyrics you can’t see.

### Get the update

Open **Preferences → Updates** in Pixo. For a fresh install, choose **x64** for Intel or AMD PCs and **arm64** for Windows on Arm. The installers are unsigned. You can check your download against [SHA256SUMS.txt](https://github.com/Prism99-collab/Pixo/releases/download/v3.7.2/SHA256SUMS.txt).

## [3.7.1] — 2026-12-27

You’re in a Discord call, someone starts talking, and a link lands in chat. Open **Calls → Room** to see who’s speaking and read the message without leaving what you’re doing.

### Inside the room

- **People** shows up to nine members at a time. Scroll or use the arrows to move through the room. When someone on another page starts talking, click **Show speakers** to jump to them.
- **Chat** fits up to four messages, even when one includes a file. Hold a row for a quick look or click to read a longer message. Press **Esc** to return to the conversation with your draft intact.
- **Quick replies** puts a saved phrase in the reply box. Edit it if you like, check the chat name above the tabs, then press **Enter** to send through Discord.

Keep the Discord desktop app open with the room visible. If the chat name looks wrong, select the conversation in Discord and click **Sync** in Pixo. The voice room and text chat can be different. If Pixo can’t confirm a send, check Discord before retrying.

Speaker indicators and attachment previews depend on what Discord shows. Animated previews follow the visible media in Discord.

### Get the update

Open **Preferences → Updates** in Pixo, or choose **x64** for Intel and AMD PCs or **arm64** for Windows on Arm. The installers are unsigned. You can verify your download with **SHA256SUMS.txt** below.

## [3.7.0] — 2026-12-27

Drag a file toward the notch and watch Pixo’s eyes follow it. Finish a download and you’ll get a little smile. In 3.7.0, the face gives you a quick hint about what’s happening, even when there’s no room for another line of text.

### Try these first

- **Give Pixo a new sound.** Open **Preferences → Sounds → Actions** and try **Ripple**. You can turn down swipes and scrolling without making your notifications quieter. The new Mixer, Actions, Face and Alerts tabs let you preview sounds as you adjust them.
- **Check a reading without leaving your page.** Hover over Hardware for CPU usage or Weather for the temperature. If you’ve assigned a shortcut, Pixo shows that instead. Previews use readings already on hand.
- **Watch the face while you work.** Pixo looks around during file searches, moves to the beat on Music and looks concerned when Hardware raises a warning.

### Around the notch

Tabs and page icons are easier to pick out, especially on custom backgrounds. Change direction halfway through a swipe and the selection moves smoothly from where it was. Empty pages now offer a useful next step, like creating your first window layout in Desks.

## [3.6.4] — 2026-12-27

Pixo 3.6.4 fixes a few things that could get in the way when you switch apps or move quickly between pages.

- **Music** keeps playback controls tied to the player you selected. Changing tracks quickly no longer leaves the previous cover on screen while the new one loads.
- **Phone and file drops** handle large groups of files more efficiently. A delayed drop can’t land on a different page if you switch away.
- **Hardware** keeps network traffic readings moving while a ping is pending and clears stale latency values.
- **Search** refreshes its file index even when files change frequently.
- **Appearance** makes selected tabs easier to spot, tones down Neon highlights and improves spacing on Home and Settings. Cleanup now shows exactly which items you selected.

To update, open **Preferences → Updates** in Pixo. For a fresh install, choose **x64** for Intel or AMD PCs, or **arm64** for Windows on Arm.

## [3.6.3] — 2026-12-26

### What’s using your PC?

Open **Hardware → Network** to see the last five minutes of traffic, even after you close the notch. Switch between 30 seconds, one minute and five minutes to spot a sudden spike.

- **Hardware** gives graphs more room and uses color to flag spikes and high temperatures. The app list and alert reports are easier to scan.
- **Cleanup** lets you review minimized apps and disk caches before you free up memory or remove files. Check the Drives tab for space on each drive.
- **Music** has a single visualizer and better handling of multiple media sessions.

#### Want to try Audio?

Turn it on in **Preferences → Pages → Audio**. It’s hidden by default. Use the mixer for Windows app volumes or open a local file to try the equalizer, pitch and presets.

Live effects are optional and start off. They need two playback devices and manual routing in Windows Volume Mixer. All audio sent to the spare output goes through Pixo. When you finish, set the app’s output back to Default.

## [3.6.2] — 2026-12-26

### Give your notch a little motion

Open **Preferences → Appearance → Themes** and scroll to **Background effects**. Try **Tide** with the particles switched off for a slow wash of light, or use **Orbit** with a few gently spinning stars.

- **Particles** lets you change the shape, color, speed and density. Switch them off without losing your choices.
- **Motion** controls left and right, up and down, depth and rotation. Click a slider and use the arrow keys for small adjustments.
- **Lighting** adds Aurora, Tide and Orbit with separate speed and brightness controls. Choose Still or Off for a quieter background.

Mono starts black and Neon keeps its digital rain. Each has separate controls. The other seven themes share your effects settings.

### Also fixed

- Downloads keeps both files when two downloads finish with the same name. Clicking Stop just as a download finishes no longer triggers a different action.
- Clearing notification history keeps messages that arrive while the change is being saved.
- Desks makes better use of the screens still connected when you unplug a monitor.
- Phone previews refresh when you edit or remove the original file.

## [3.6.1] — 2026-12-25

If your Dynamic Island turned into a thin line after you resized it, this update fixes that. Pixo now keeps your custom size when you hide the face or turn off idle information, even over a maximized window.

### Try it in Preferences → Appearance

- **Layout or Idle** — Drag the sides to change the width and the bottom edge to change the height. The closed notch follows as you drag. For a round Dynamic Island, try 44 × 44.
- **Idle → Adjust** — Pick the readings you want, then click **Adjust** below **Hide face when collapsed**. Pixo fits them in one or two rows, with room for all 16. Drag readings between rows to reorder them.
- **Line** — Adjust its length and thickness separately. Switching back keeps your notch or island dimensions.

Use **Undo** to step back or **Save** to keep the layout.

### Updating from 3.6.0

Open **Preferences → Updates → Check now** and choose **Install and restart**. Finish any transfers first. Your settings carry over.

For a fresh install, choose **x64** for Intel or AMD, or **ARM64** for Windows on Arm. The installers are unsigned. SHA-256 checksums are included below.

## [3.6.0] — 2026-12-25

Pixo 3.6.0 lets you decide what’s worth seeing when the notch is closed. You can also control your PC from your phone, and the notch should be easier to find after a fullscreen video or game.

## Make the closed notch yours

Open **Preferences → Appearance → Idle**. Pick from 16 readings, then drag them into place in the preview. Prefer a list? **Edit order** is still there.

- Keep the time, weather and device batteries in view. **Battery time** shows an estimate of how long you have left, or how long until your PC is charged, when that information is available.
- Drag the edges to resize the notch or Dynamic Island. Adjust text and icon sizes, hide the face, or let extra readings rotate. Line mode stays minimal.
- Pin a running timer or leave room for music. Use **Undo** if you liked the previous layout better.

## Take the controls with you

Go to **Phone → Remote control**. **Get TailRemote** and **Get Tailscale** download the Windows installers directly. Once installed, each button changes to **Open**. Run setup yourself, then scan the Remote QR code with your phone. The original Phone QR still handles files and text.

[Read the setup guide](https://github.com/Prism99-collab/Pixo/blob/v3.6.0/docs/PHONE-REMOTE.md) for Tailscale and trusted local networks. Keep the pairing code private. Closing Pixo doesn’t stop the remote host.

## Everyday fixes

- Pixo now checks that the notch actually returns after fullscreen, sleep and display changes. A parked cursor won’t keep it faded indefinitely.
- Home avoids repeating hardware scans when you reopen it quickly. Sound effects reconnect after sleep, even when the output device has the same name.
- Open Preferences from the gear beside Search. Sound volume sliders now move in 1% steps.
- A YouTube video link saves one video, even when you copied it from a mix. Paste the playlist’s own link to save the whole list.

## [3.5.0] — 2026-12-24

### Pixo AI 2.0

Try asking “Why is my PC slow?” Pixo checks recent hardware readings on your PC. You can also restore a saved Desk by name or save a useful reply straight to Notes.

Pixo’s face follows your cursor and moves into the conversation when you start chatting. Replies appear line by line. In **Preferences → AI chat**, pick a personality, adjust expressions or turn off face sounds.

### Commands you can review

Action cards show the current step and what comes next. You can edit a proposed command before it runs. Undo is available for supported changes to reminders, memory and model selection.

### YouTube playlists

Paste a YouTube playlist or a video link containing a playlist ID into Downloads. Pixo saves available videos in order in one folder. Stop whenever you like and keep completed files. For just one video, use its link without the playlist ID.

## [3.4.2] — 2026-12-23

### Neon

The Japanese rain stays brighter at the edges and fades behind the text. Tabs are easier to tell apart, and a brief split of color follows you from page to page. Turn on reduced motion to skip the effect.

### AI usage

Open **AI usage → Cost** to see today’s estimate or the last seven days. Choose a provider to compare models, or select **Chart** for a day-by-day view.

If a price is missing, Pixo shows the known minimum when available and compares token counts instead. The estimate covers local usage at API rates and excludes subscriptions.

## [3.4.1] — 2026-12-23

### Flow

Open **Resume** to pick up a recent file, jump into a project or catch up on unread chats. Choose **Activity** for the seven-day chart. You can pin a project from the list and see how many items are in it.

Opening Chats keeps unread conversations marked until you open them. This count belongs to the current Flow session. It leaves the read status in your other apps alone.

### Downloads

- See how much has transferred, the current speed and the time left when available.
- Click a thumbnail to preview a file. If a link expires, open the failed download to edit the link or try again.
- A failed download notification takes you straight to that job. Artwork and media details load separately so the next download can start sooner.

### Music and performance

- Spotify links recognize more spellings and featured artists. Long playlists show how many entries Spotify made available. Pixo looks for matching public recordings and lets you choose a version if an exact match is missing.
- Scrolling past files cancels unnecessary icon lookups. Text and image caches hold less old data, and clicks and page slides start more smoothly after a delayed frame.

## [3.1.0] — 2026-12-23

### Put your pages in order

Open **… → Reorder** at the bottom of the notch. Drag a page to its new spot, or tap the page and then tap where you want it to go. Choose **Done** when you’re finished.

Home stays first. The new order follows you when you swipe, and your hidden pages and pinned icons keep their settings. The three dots are now available in Neon too.

### Other fixes

- Spotify links match more bilingual song titles. If a match fails, click the row to choose another public recording.
- SoundCloud tracks now save as audio even if your previous download was a video or file.
- Editing a long note uses less memory. Cut keeps your selection intact if Windows can’t copy it.
- The AI usage charts reuse their calculations while you scroll.
- If a Terminal command is still running, Pixo asks you to finish it before restarting for an update.

## [3.0.4] — 2026-12-22

### What’s new

- **Desks** saves up to 20 window layouts. Pick a monitor, bring back a workspace or clear the screen. Pixo can reopen missing apps when it knows how to launch them.
- **Alt + Space** opens a dedicated launcher. Apps show up sooner, and a preview helps you tell files with similar names apart.
- **Page shortcuts** let you jump straight to a favorite page. Right-click the tray icon and go to **Preferences → Shortcuts**.

Flow has a simpler overview of recent work and projects. Hardware keeps five minutes of readings. We also fixed a problem that could block clicks and drags near the notch.

### Updating from 3.0.3 or earlier

Run the installer once over your existing copy. You can keep your settings. Choose **x64** for Intel or AMD, or **ARM64** for a Windows on Arm PC.

### Next time

Pixo checks for a new release when it starts. Choose **Install and restart** to download and verify the update inside Pixo. It reopens with a short summary of what changed. Select **All caught up** to get back to work.

You can choose **Later**, check manually or turn off automatic checks in **Preferences → Updates**.

## [3.0.3] — 2026-12-21

Saving your first song used to look like it was stuck at **0 B** while Pixo downloaded FFmpeg. You’ll now see the tool’s name, the bytes downloaded and a percentage when the file size is available.

### Music and downloads

- Pixo looks for a matching track before downloading FFmpeg. It checks the artist, title and duration to help avoid picking a live version or remix by mistake.
- For a Spotify track, select **Versions** to compare recordings. If a download fails, use **Choose a matching recording** on that row. Any other link you’ve typed stays in the box.
- Album downloads show how many songs were saved and how many were skipped. Cancelling while Pixo writes song details keeps the original audio file intact.

Spotify links help Pixo find a recording on YouTube or YouTube Music. It may differ from the Spotify version. Only save audio you have permission to use.

### Around the notch

- Scroll up in a long note and it stays where you left it. Start typing and the cursor comes back into view.
- Home and Music share playback details between frames. Pixo also keeps a smaller cache of album covers and ignores late artwork from the previous song.
- You can clear your download history while it’s loading without old entries reappearing.

**[Download for Intel or AMD](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.3/Pixo-Setup-3.0.3-x64.exe)** · **[Download for ARM64](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.3/Pixo-Setup-3.0.3-arm64.exe)**

Run the installer over your current Pixo 3 installation. Your settings stay in place. The installers are unsigned. You can check your download against [SHA256SUMS.txt](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.3/SHA256SUMS.txt).

## [3.0.2] — 2026-12-21

**Pixo 3.0.2 for Windows** brings back a choice of recordings in Downloads, makes AI usage easier to set up and fixes a search shortcut conflict.

**[Download Windows x64](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.2/Pixo-Setup-3.0.2-x64.exe)** for Intel or AMD · **[Download Windows ARM64](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.2/Pixo-Setup-3.0.2-arm64.exe)** for Snapdragon

- **Downloads.** Type a song title or paste a supported Spotify, Apple Music or Deezer link. Pixo looks for a matching recording on YouTube Music or YouTube. For a Spotify track, use **Versions** to choose the recording yourself. Matches can differ from the original. Only save audio you have permission to use.
- **AI usage.** If Claude or ChatGPT is missing, open **AI usage → Limits → Choose providers**. You decide whether Pixo can use each app’s sign-in. Cost now shows a clear lower bound when some models have no price and the known amount is less than a cent.
- **Search.** If another app already has Alt+Space, Pixo can still answer the shortcut. You can change it or turn it off in Preferences.
- **Updates.** When automatic checks are on, Pixo checks GitHub in the background and lets you know when a newer version is available. You choose when to install. Open **Preferences → Updates** for a manual check or the installer link.
- **Upgrading from Pixo 2.** Setup offers to remove the older app so two notches don’t compete for the same shortcuts. Your profile stays on the PC.

Run the installer over your current Pixo 3 installation. The installers are unsigned. You can compare your download with [SHA256SUMS.txt](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.2/SHA256SUMS.txt).

## [3.0.1] — 2026-12-21

**The assistant can now see what you see, and it's much harder to trick.** Ask what's on your screen, have it summarize or translate the page you're reading, or let it press buttons in an open app. It still waits for your OK on anything that matters.

**[Download x64 for Intel and AMD](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.1/Pixo-Setup-3.0.1-x64.exe)** · **[Download ARM64 for Snapdragon](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.1/Pixo-Setup-3.0.1-arm64.exe)**

### New in the assistant

- **"What's on my screen?"** It looks at the screen (Pixo's own windows stay out of the picture) and also reads the exact words on it, so quotes and translations are word for word. Models that can't see pictures still get the text.
- **"Summarize this", "translate this", "explain what I selected".** It reads the page, document or selection in the window you're looking at. With the Pixo Media extension it reads the browser tab as you see it.
- **Working inside apps.** It can look at an open app's buttons and boxes, click, type, press shortcuts and scroll, then look again to check. It never types into terminals or chat apps, and messages to people still go through your own review.
- **Weather.** Ask for the forecast for any city, or the one saved on your Weather page.

### Safer by default

- Every PowerShell script the assistant wants to run waits for your OK, shown in full.
- After it has read your files, clipboard, screen or history, it asks before going online again, so a page can't make it send your data anywhere.
- It only writes documents and text files, never programs or shortcuts, and never into app data, startup, Windows or Program Files.
- Text it reads on web pages, in files or on screen can no longer change what it remembers.
- It skips clipboard items that password managers mark as private.
- Files dragged in from the web, pictures saved by Toolbox and files unpacked from a downloaded zip keep Windows' "from the internet" check.
- One-time codes are hidden in your notification history.
- Claude and ChatGPT limits on the AI usage page are now off until you turn them on, because they use those apps' own sign-ins.
- The browser extension link only talks to programs of your own Windows account. Update the Pixo Media extension to 1.1.1.

### Smoother everywhere

- Steadier controls and chat scrolling, and quicker page changes.
- Phone transfers queue up, and battery readings for wireless mice, headsets and Bluetooth devices no longer slow down the notch.
- Clearer hardware alerts and better notification delivery in Flow.
- Spotify matches let you pick the right source, and shared links are handled better.

The installers are unsigned. You can verify your download against **SHA256SUMS.txt** below.


## [3.0.0] — 2026-12-20

**Pixo is now a native Windows app written entirely in Rust.** The idea is still simple. If all you want to do is pause a song, check your microphone or send a file to your phone, you should be able to stay in the middle of what you’re doing.

**[Download x64 for Intel and AMD](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.0/Pixo-Setup-3.0.0-x64.exe)** · **[Download ARM64 for Snapdragon](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.0/Pixo-Setup-3.0.0-arm64.exe)**

![Music in the Dusk theme with a sample song and synced lyrics](https://raw.githubusercontent.com/Prism99-collab/Pixo/v3.0.0/docs/pixo3/music.png)

### Start here

- **Find your way around.** Open Pixo with **Win + Alt + N**. Swipe sideways with two fingers over the open notch to change pages. Touch and pen input are supported too.
- **Make it yours.** Choose a theme, a font and the pages you want within reach. Set how quickly the notch opens and closes.
- **Take a call.** Test your mic before joining. Check Flow for messages from supported apps. Replies depend on the app and permissions.
- **Get a small job done.** Convert pictures in Toolbox, move text between your phone and PC, or ask the assistant to turn a table into a chart. Connect an AI provider first if you want to use the assistant.

![Calls in Neon with the microphone test ready](https://raw.githubusercontent.com/Prism99-collab/Pixo/v3.0.0/docs/pixo3/call.png)

### What it costs to keep open

The x64 app executable is about **7.4 MiB**. With the notch closed, the x64 build averaged **0.07% CPU** and **75 MiB of RAM** on one Windows laptop. We measured the Pixo process across two 15-second idle samples in an isolated profile with notification monitoring off. RAM is the working set. Your numbers will vary with hardware, background services and open pages.

### Updating from Pixo 2

Open **Settings → Updates** in your current version or choose the installer above. Quit Pixo 2 before running the installer. Pixo 3 installs alongside it and copies supported settings, notes, reminders and other saved items into a separate profile on first launch. Your old profile stays intact. Check your shortcuts and AI connections, then turn off startup for Pixo 2 to keep two notches from opening.

The installers are unsigned. You can verify your download against **SHA256SUMS.txt** below. [See more screenshots and setup tips](https://github.com/Prism99-collab/Pixo#readme). All screenshots use sample data.


## [2.4.0] — 2026-12-18

### A little more room on Home

Wi-Fi, Bluetooth and the other quick controls now have separate buttons. The labels stay still when you press them, and the whole area around each label is clickable. Neon keeps its original look and motion.

On a laptop, you’ll also see your battery percentage right on Home. Hover for the charging status and a time estimate when one is available. Click for Hardware, or right-click for Windows power settings. If you prefer a shorter row, turn off **Battery on Home** in Settings → General.

### Ask AI files you can use

- Open a finished document straight from the chat. Pixo checks that the save succeeded before reporting it.
- Excel keeps multiplication formulas intact and leaves totals outside filtered rows.
- Word gives wide tables a landscape page. PowerPoint keeps speaker notes off the slides and repeats column headings when a table spans several slides.
- Generated pictures keep their full frame. If an attached picture can’t be edited, Pixo explains what’s missing instead of generating a different picture.

### Your settings

New profiles start with face hints, music cover backgrounds and call controls enabled. Sliding between pages stays optional. Your saved choices carry over.

## [2.3.0] — 2026-12-17

If you use Pixo to switch songs, send a quick message or move a file to your phone, this update is for you.

### A steadier notch

Home has a new row of quick controls, and Prism has a new background and animations. Pages stay lined up as you scroll, even when you change direction quickly. Hardware, Music and AI Usage stop their timers as soon as you leave.

### Ask AI remembers the conversation

You can tell Pixo who to message, which app to use and what to say in separate replies. If a name matches more than one account, Pixo can ask you to choose. You’ll also get clearer feedback when a player or Windows control refuses a command.

### Small fixes that matter every day

- Switching players while adjusting volume won’t send the last change to the wrong player.
- A delayed mute or hang-up is tied to the call you started it on.
- Phone keeps both files when two uploads use the same name. Incomplete transfers no longer look successful.
- Queued downloads remember the folder and format you chose when you added them.
- Terminal can recover from an unfinished command, and Toolbox cleans up interrupted ZIP operations.
- Weather switches cities without waiting for the old forecast. Converter saves your last valid value even if you quit right away.

If you’re already using Pixo, open **Settings → Updates** to check for the release. If your version doesn’t have that page, run the installer for your PC below. You can keep your existing installation and settings.

## [2.2.0] — 2026-12-16

All your pages are still on the bottom bar when you open Pixo. Now you can give the ones you use most a little more room.

### Choose what stays on the bar

Open **… → Customize bar** or right-click any page icon. Click a page to take it off the bar, then click it again to bring it back. Home stays put. There’s no limit on how many other pages you can keep.

Every page you take off the bar is still under **…**. Choose **Show all icons** to get the full row back. **Restore custom** brings back your selection.

### A clearer answer after you send a message

If Discord doesn’t confirm a send, Ask AI now shows **Unconfirmed**. Check the conversation before sending again. If the text is still in the message box, you’ll see **Check draft**. Those results stay visible when you reopen a saved chat, and a blocked retry won’t earn another checkmark.

### A few smaller changes

- Home groups the playback controls together and makes the volume and brightness sliders easier to tell apart.
- A slim progress line lets you follow a song or timer with the notch closed.
- The new page menu, bar controls and action statuses are available in French and Arabic. Neon keeps its original layout.

Already using Pixo? Open **Settings → Updates** to check for the new version.

## [2.1.0] — 2026-12-16

You remember downloading a PDF yesterday. The filename? No idea. Open **Search** and type **“the PDF I downloaded yesterday”**. Pixo checks your Downloads folders on this PC, using the date each file was created there.

### A little more control in Ask AI

- **Check the plan before it runs.** When Pixo groups several actions together, you can review the steps first. If you change your mind, press **Ctrl + Alt + Backspace** while Pixo is working, or **Esc** in chat. This stops the current request and clears the queue. It won’t undo steps that already finished.
- **Pick the right person on Discord.** If several accounts match and Pixo can verify their handles, you’ll get a choice. Pressing Enter alone won’t pick the first one. Pixo also checks for an existing draft and guards against sending the same message twice when you retry.
- **See what happened.** Type `/actions` or open **Settings → Diagnostics** to review the last 50 assistant steps. The list stays in memory until you clear it or quit Pixo. It leaves out message text, file paths and command arguments.

### Keep an eye on AI spending

**AI usage** now breaks down costs by provider and model. In **Settings → Diagnostics**, you can turn on a daily or monthly spending alert in USD. Both start off. Alerts use the local records and prices Pixo can find, so the totals can differ from your bill. Reaching an alert won’t stop your requests.

### Smaller fixes

- Old search results no longer replace newer ones while you type. Searching also stays responsive while Pixo refreshes its file index.
- We fixed cases where asking for a particular song could start your liked songs instead.
- The notch adjusts its position when you move between displays with different scaling.

To update, open **Settings → Updates** in Pixo or download the installer below. Choose **x64** for Intel or AMD PCs and **ARM64** for Windows on Arm.

## [2.0.0] — 2026-12-16

If you’ve ever opened the notch to do one quick thing and spent more time finding the right button than doing it, this update is for you.

We went through all 17 pages, right down to the little things like keeping a draft in place, making a small button easier to hit, and giving long names enough room.

### A few things to try first

- **Pick up where you left off.** Ask AI puts recent conversations next to the prompt box. In Notes, you can see what’s left on a checklist while you edit it. In Flow, leave a note on a project so you know where to start tomorrow.
- **Convert something in one step.** Type a number under **From**, choose your units, and the answer appears under **To**. Swap directions, copy the result, or open **Other results** to see the same number in more units.
- **Plan a little further ahead.** Open Weather, choose **Next week**, and select a day to see how the temperature and chance of rain change throughout the day.
- **Give the notch a new look.** Eight themes have new colors, controls, and motion. If Neon is your favorite, we left its look alone.

### Fixes you’ll feel

- **Hardware keeps up.** CPU and memory readings keep moving while a slow network check runs. We also fixed stale ping readings and the speed spikes you could see after reconnecting.
- **Replies get a second look.** Pixo checks the conversation and the message box before sending. If it can’t verify a Flow reply, it can copy the text for you to paste. If a send can’t be confirmed, Pixo tells you to check the chat before trying again.
- **Less waiting and fewer lost drafts.** Long histories in Phone, Downloads, and Flow load in batches. Changing download formats keeps your link, and you can type your next Terminal command while the current one runs.
- We fixed a crash when switching themes after opening Colors and reduced background work while the notch is closed.

### A little more control

Under **Settings → Appearance**, pin Pixo to one display or let it follow your active window. **Settings → About** shows recent errors and restarts on your PC. If an update gives you trouble, **Settings → Updates** can find and verify the previous stable installer.

### Getting the update

Using **1.0.10**? Open **Settings → Updates** and check for updates. On an earlier version, download the installer below to start receiving update alerts.

Choose **x64** for Intel or AMD PCs, or **ARM64** for Windows on Arm, including Snapdragon PCs. Run the installer to finish updating.

If something still feels off, [tell us which page and theme you were using](https://github.com/Prism99-collab/Pixo/issues). Those details help us reproduce it.

## [1.0.10] — 2026-12-15

- **Smoother phone transfers.** Pixo reuses the pairing code and looks up the network address in the background.
  Scrolling the file list stays responsive while transfers report progress.
- **Update alerts.** Pixo checks GitHub after startup and every 12 hours and alerts you once per new version.
  Open Settings → Updates to check manually, read release notes, download the x64 or ARM64 installer or turn off checks.
- **Upgrading from 1.0.9 or earlier.** Install this release manually once to start receiving future alerts.

## [1.0.9] — 2026-12-14

- Swiping between pages feels smoother, even if you pause before letting go or change direction.
- Switching pages quickly takes less work, and interrupting a fade no longer leaves the page off-centre.
- Labels and page icons are easier to read across all nine themes. Neon's rain now clears when you switch themes.
- In Colors, the hint has more room. Click the code or the hint to copy the colour.

## [1.0.8] — 2026-12-12

- Smoother motion. On PCs with capable graphics the notch is now drawn the fast way, so opening it and moving
  between pages keeps up with a fast screen. Dragging a page follows your hand more evenly too.
- The Phone page's code no longer goes blank after you change the theme.
- Point at a long song name on the Music page to read all of it.
- The Notifications page says when older ones aren't shown, and its rows are tidier.
- A few small fixes: a rare crash when closing the colour picker, and page labels in the Neon theme.

## [1.0.7] — 2026-12-09

- Your Wi-Fi name stays off screen by default. The Home tile, search and the "connected" pop-up just say Wi-Fi,
  so a stream or a screen share never shows your network. Turn it back on in Settings → General.
- The Hardware page's network row no longer shows this PC's address when you point at it. A click still copies it.

## [1.0.6] — 2026-12-09

- New look: a fresh logo across the app, the installer and the extension.
- A Toolbox page. Drop a file (or use what you copied) and it offers only what fits: shrink, resize or convert
  pictures, turn videos into MP4, MP3 or GIF, join or split PDFs, tidy text, make a QR code, zip anything. It all
  happens on your PC and never touches the original.
- A Sounds section in Settings. Set how loud each kind of sound is, pick a sound set and the face's voice, and switch
  any single sound off.
- Page options in Settings: timer lengths and auto-start, how much copy history to keep, °C or °F, how long
  notifications stay, the wind unit, the music seek step, how quiet other apps get in a call, what happens after a
  download, whole playlists, GIF size and frame rate, and links from your phone opening in the browser.
- Smoother pages. A page is ready before it moves, far pages slide in from right beside you, and the fade uses the
  real pages, so there's no flash or reshaping.
- The Phone page no longer shows your PC's address on screen. The code still works, and you can copy the address or
  turn it back on in Settings.
- French and Arabic now cover every page and every setting, and long words fit.
- Settings: long choices drop under their title, and every section uses the full window.
- Pixo now uses PolyForm Strict. Official builds remain free to use. Earlier versions keep their MIT license.

## [1.0.5] — 2026-12-02

- Call alerts only show for real calls. A message, a missed call or a call that already ended no longer rings.
- Fresh page designs:
  - Hardware: a tile for each part with a big number and a soft live graph.
  - Weather: a sky that follows the hour and the weather, and the next hours as a smooth curve.
  - Clipboard: pictures as a grid, text as a list. Pin, remove or drag one out on hover.
  - AI usage: a ring for each provider, with the closest limit in front and when it resets.
  - Downloads: each job as a card with its cover, its speed and the time left.
  - Converter: one big number, every unit or currency updating as you type.
  - Calls: the people you called last, one tap to open the app again.
  - Search, Terminal and the reply boxes show their keys as small keycaps.
- Pages glide in from their side when you switch.

## [1.0.4] — 2026-12-01

- A new Phone page. Scan its code with your phone's camera, and photos, videos, files, text and links come to your PC
  over your Wi-Fi, with nothing to install on the phone and nothing going through the internet. Pick what to send,
  look it over, then send it with a live bar for each file. Files you drop on the page (or what you copied) go the
  other way, ready to save on the phone. Everything arrives dated the moment it arrives. Options in Settings → Phone.
- What's playing reads better: "Artist - Song (Official Video)" becomes the song by the artist, video thumbnails lose
  their black bars, and a song with no cover gets its album's.
- The song's progress on the thin line takes the song's colour, and the lyrics take a soft tint of the cover.
- Sharper text and pictures on 100–125% screens.
- The page icons at the bottom always fit, however many pages you show.

## [1.0.3] — 2026-11-30

- Choose how long alerts and notifications stay in the notch, from 0.1 s to 30 s, in Settings → Alerts → Alert
  length.
- Calls are calmer: once you answer, the ringing card simply goes and the call shows in the notch, with no second
  card. The ringing card also leaves sooner when the caller hangs up.

## [1.0.2] — 2026-11-29

- A new Downloads page: paste a link and get the video, the music, every picture on the page, the page itself as a
  PDF or HTML file, or any file. It works with YouTube, TikTok, Instagram, X and about 1,800 more sites, and
  everything it needs comes with Pixo.
- Each download shows a small picture, a clean name, its length and quality. Click one to open it, or drag it into
  any app. You can pick the folder, clear the list, and follow the progress in the closed notch.
- Its options are in Settings → Downloads: quality, MP3 or M4A, PDF or HTML, and how many download at once.
- The Tools page has a new layout: larger Snip and Keep awake keys, the other tools in quiet rows, Lock and Sleep
  side by side, and a bigger timer ring.

## [1.0.1] — 2026-11-28

- A new Settings window: calm rows with each control on the right, a search, and a Themes section. It can follow
  the notch's theme, Windows, or stay dark or light.
- Moving between pages is smoother: the page you pick is ready before it shows and fades in cleanly.
- The Converter has a new look: one card with two lines, unit and currency names, a currency search, copy, and the
  mouse wheel to step a number. Currency rates now come every day and include more currencies, like the Moroccan
  dirham.
- The timer on the Tools page is quieter: a thin ring that takes the colour of its mode once you start it (Focus
  uses your accent).
- Music: a softer, cleaner cover behind the words, with its blur and strength in Settings → Appearance. The player
  buttons are better aligned.
- Hints on hover can be turned off in Settings → General.
- Many small design fixes across the pages, and the page edges fade in under the top bar.

## [1.0.0] — 2026-11-28

The first release of Pixo: a notch for Windows that's quick, calm and yours to shape.

- A notch at the top of the screen that grows for what's happening: music, calls, timers, downloads, notifications.
- A control center under it, with pages you choose and order: Home, Music with lyrics in time, Flow, Search,
  Calls, Hardware, AI usage, Weather, Tools, Terminal, Converter, Clipboard & Files, Colors and Settings.
- Music: the song's words scrolling with it, click a line to jump there, three views, the app's own volume and a
  sleep timer.
- A search that finds apps, files and settings, and understands short instructions; an AI chat that can act on your PC.
- Shape it your way: a notch, a capsule or a thin line, its size and place, what shows beside the face, the open
  panel's size, the font and how sharp the text looks.
- Themes, starting with Mono: plain white on black.
- Light on your PC: smooth while the computer is busy, and nearly idle at rest.
