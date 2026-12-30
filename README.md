<div align="center">

<img src="docs/logo.png" width="86" alt="Pixo" />

# Pixo for Windows · Built in Rust

A small notch at the top of your screen. Change the song, check your mic or jot down a thought without switching windows.

**[Download for Intel or AMD](https://github.com/Prism99-collab/Pixo/releases/download/v3.8.0/Pixo-Setup-3.8.0-x64.exe)** · **[Download for ARM64](https://github.com/Prism99-collab/Pixo/releases/download/v3.8.0/Pixo-Setup-3.8.0-arm64.exe)**

[What’s new in 3.8.0](https://github.com/Prism99-collab/Pixo/releases/tag/v3.8.0) · [Website](https://getpixo.github.io/) · [All releases](https://github.com/Prism99-collab/Pixo/releases) · [Privacy](PRIVACY.md)

<img src="docs/pixo3/music.png" width="660" alt="Pixo showing the album cover, lyrics and playback controls" />

</div>

## Getting started

Already installed the first 3.8.0 build? Run the installer above once more to get the revised build. The version number is unchanged, so the updater won’t prompt you.

Pixo runs on Windows 11 and Windows 10 version 2004 or later. Most PCs use the Intel or AMD download. Choose ARM64 for a Snapdragon PC.

1. Run the installer. Move your pointer to the top edge of the screen or press <kbd>Win</kbd> + <kbd>Alt</kbd> + <kbd>N</kbd>.
2. Pick a page along the bottom of the notch. You can also swipe sideways with two fingers on a touchpad.
3. Open **… → Reorder** in the notch. Drag a page or tap it and then tap its new spot. Home stays first. Choose **Done** to return.
4. Click the gear beside Search to open **Preferences**. In **Appearance → Idle**, choose what you want to see when the notch is closed. Drag a reading to move it or pull the edges to resize the preview. Choose **Adjust** to fit all your readings in one or two rows.
5. In **Appearance → Themes**, scroll to **Background effects**. Try the live preview, adjust motion and lighting, or turn off **Show particles** for a quieter notch.

**Updating from Pixo 3.0.3 or earlier?** Run this installer once over your existing copy. Your settings stay in place.

**On 3.0.4 or later?** Pixo checks for updates at startup and tries again if you’re offline. Choose **Install and restart** and Pixo will download the installer, check its SHA-256 against GitHub’s release information and reopen with a short list of changes. Choose **Later** if you’re busy. To check manually or turn off startup checks, go to **Preferences → Updates**.

**Coming from Pixo 2?** Quit it first. Setup offers to remove the old app and leaves its profile in place. On first launch, Pixo 3 copies supported settings, notes and reminders. If you keep both versions, disable startup for Pixo 2 so they don’t compete for shortcuts.

The installers are unsigned. You can compare your download with the [SHA-256 checksums for this release](https://github.com/Prism99-collab/Pixo/releases/download/v3.8.0/SHA256SUMS.txt).

## Gaming

Open **Gaming** after Hardware. Pick a game and press **Play**. When you’re done, **Recap** shows playtime and the performance readings available on your PC. Use a profile to quiet notifications, adjust game volume or set a break reminder.

<img src="docs/pixo3/gaming.png" width="550" alt="Gaming with a pinned library and a Play button for the last game" />

[Add games from another drive, check achievements or set up match tracking](docs/GAMING.md)

## Pixo Face 2.0

![Pixo waving, holding a message and catching a dropped file](docs/pixo3/face-2.png)

Open **Preferences → Appearance → Face** and hover over a personality to preview it. Choose Calm, Companion, Playful or Cyber, then adjust how often Pixo reacts and how much it moves.

## Inside the notch

| Home · Prism | Calls · Neon |
|:---:|:---:|
| [![Home with volume, brightness and playback controls](docs/pixo3/home.png)](docs/pixo3/home.png) | [![Calls with a microphone test and app shortcuts](docs/pixo3/call.png)](docs/pixo3/call.png) |
| Switch tracks, adjust brightness and check your headphones’ battery. | Hear how your mic sounds before you join a call. |
| **Focus · Dusk** | **Toolbox · Crystal** |
| [![A 25-minute focus timer](docs/pixo3/focus.png)](docs/pixo3/focus.png) | [![Two pictures ready to resize or convert](docs/pixo3/tools.png)](docs/pixo3/tools.png) |
| Set a timer for your next stretch of work or a break. | Resize several photos at once or put them in a single PDF. |

*Select a screenshot to see it at full size. The examples use sample data.*

- **Clipboard** organizes your snippets into collections. Filter by favorites or pinned clips to find something you saved.
- **Desks** saves up to 20 window layouts. Choose a monitor, customize the card color or turn on live thumbnails for a layout. Pixo can reopen missing apps when it knows how to launch them.
- **Shortcuts** in Preferences lets you assign a keyboard shortcut to a page.
- **Search** finds apps, files and folders. Press **Alt + Space** for the full launcher with previews. Switch to **Notes** to save an idea or **Ask AI** to ask about a document. AI chat needs a provider.
- **Flow** puts recent files, a project shortcut and unread chats on **Resume**. Open **Activity** for the weekly chart or **Day** for an hourly breakdown. Which messages appear and whether you can reply depend on the app and your Windows permissions.
- **Downloads** shows progress, speed and time left. Click a thumbnail to preview a file, or open a failed download to edit its link and retry.
- **Phone** sends files and text both ways over your local network. Scan the QR code with your phone and keep the link private. For desktop control, [set up Phone Remote](docs/PHONE-REMOTE.md) with TailRemote.
- **Hardware** shows recent activity and the readings your PC makes available.
- **AI usage** shows limits and estimated costs. To see Claude or ChatGPT limits, open **Limits → Choose providers** and choose which sign-ins Pixo can use.

### Seeing an unread badge without a message?

In **Windows Settings → System → Notifications → Discord**, allow notifications in Notification Center. You can leave banners off. Check that Discord’s desktop notifications are enabled too. Flow can show the text of new notifications when Discord shares it.

For a badge without text, open the conversation in **Flow → Chats** and choose **Load preview**. This opens the selected DM in Discord and may mark it read. Pixo shows the last visible message it can verify for that chat. If you’re scrolled up, the newest message may be farther down.

### Saving music

In **Downloads**, type a song title or paste a supported music link. For a Spotify track, select **Versions** to compare recordings before saving one. Pixo uses the track details to search YouTube or YouTube Music. The recording may differ from the one on Spotify. Only save audio you have permission to use.

The first download can take longer while Pixo sets up tools such as FFmpeg. The download row shows which tool is being installed and how far along it is.

## How Pixo runs

The Windows app is written in Rust and draws with Direct2D and DirectComposition. When the notch is still, Pixo can wait for input or a change instead of redrawing the same frame. The x64 installer is about **7 MiB**. Larger tools for downloads and conversion install when you first need them.

## Building from source

On Windows, install stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. From the repository root, run `cargo build --locked --release -p pixo`. You’ll find the app at `target/release/Pixo.exe`.

The current app lives in [crates](crates). The [installer](installer/Pixo3.iss) uses Inno Setup 6. The C# project in `src` and its scripts are for Pixo 2.

## Reporting a problem

[Open an issue](https://github.com/Prism99-collab/Pixo/issues) with your Windows and Pixo versions, what you did and what happened. Before sharing logs or screenshots, remove personal messages, file paths, keys and pairing codes.

Pixo is free to use at home and at work. See the [license](LICENSE), [trademarks](TRADEMARKS.md) and [third-party notices](THIRD-PARTY-NOTICES.md).
