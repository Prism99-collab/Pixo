<div align="center">

<img src="docs/logo.png" width="86" alt="Pixo" />

# Pixo 3 · A Windows notch built in Rust

Change the song, check your mic or start a focus timer without leaving the window you’re working in.

**[Download x64 for Intel and AMD](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.2/Pixo-Setup-3.0.2-x64.exe)** · **[Download ARM64 for Snapdragon](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.2/Pixo-Setup-3.0.2-arm64.exe)**

[What’s new in 3.0.2](https://github.com/Prism99-collab/Pixo/releases/tag/v3.0.2) · [All releases](https://github.com/Prism99-collab/Pixo/releases) · [Privacy](PRIVACY.md)

<img src="docs/pixo3/music.png" width="660" alt="Music in Dusk with a sunset cover, synced lyrics and playback controls" />

</div>

## Try it in a minute

1. Install Pixo on Windows 10 version 2004 or later, or Windows 11. Choose **x64** for Intel and AMD, or **ARM64** for Snapdragon.
2. Move your pointer to the top edge or press <kbd>Win</kbd> + <kbd>Alt</kbd> + <kbd>N</kbd>. Pick a page icon or swipe sideways with two fingers on the touchpad.
3. Right-click the tray icon and open **Preferences**. Pick a theme, then put the pages you use most at the front.

**Coming from Pixo 2?** Quit Pixo 2 before running the installer. Setup offers to remove Pixo 2 to avoid shortcut conflicts. It keeps the old profile. On first launch Pixo 3 copies supported settings, notes and reminders into its own profile. If you keep both apps, turn off startup for Pixo 2.

The installers are unsigned. If Windows shows an unknown publisher warning, check that you downloaded from this repository and compare the installer’s SHA-256 with [the published checksums](https://github.com/Prism99-collab/Pixo/releases/download/v3.0.2/SHA256SUMS.txt).

## A few favorites

| Home · Prism | Calls · Neon |
|:---:|:---:|
| [![Home with quick controls and a playing record](docs/pixo3/home.png)](docs/pixo3/home.png) | [![Calls with the microphone test and app shortcuts](docs/pixo3/call.png)](docs/pixo3/call.png) |
| Adjust volume and brightness, check device batteries and switch tracks. | Listen to a mic test before joining a call. |
| **Focus · Dusk** | **Toolbox · Crystal** |
| [![A 25-minute focus timer with quick tools](docs/pixo3/focus.png)](docs/pixo3/focus.png) | [![Two pictures ready to resize or convert](docs/pixo3/tools.png)](docs/pixo3/tools.png) |
| Start a focus session and keep your break one tap away. | Resize a batch of pictures or turn them into one PDF. |

*Screenshots use Pixo’s sample data. Select an image to see it at full size.*

## Beyond the controls

- **AI usage** shows limits and estimated costs. Select **Choose providers** to enable Claude or ChatGPT. Each switch lets Pixo use that app’s existing sign-in.
- **Downloads** accepts song titles and music links. For a Spotify track, choose **Versions** to compare matches. Pixo looks for available audio on YouTube, so the recording may differ. Only save material you have permission to use.
- **Search** finds apps, files and folders. Open **Ask AI** for help with a document, a chart or a PC task. AI features require a configured provider.
- **Phone** moves text and files over your local network. Scan the code on your phone and keep the pairing link private.
- **Flow** brings recent work, projects and supported message notifications together. What appears and whether you can reply depend on the app and Windows permissions.
- **Hardware** shows recent activity and available sensor readings.
- **Appearance** lets you switch between a notch, an island and a line. Try the black Mono theme or the falling characters in Neon.

## Light on CPU and memory

We rewrote the Windows app from the ground up in **Rust**. It uses Direct2D and DirectComposition. When the notch is still, it can wait for input instead of drawing the same frame over and over. The x64 executable is about **7.4 MiB**. Larger tools for tasks like video conversion download when you need them.

With the notch closed, the x64 build averaged **0.07% CPU** and **75 MiB of RAM** on one Windows laptop. We measured the Pixo process across two 15-second idle samples in an isolated profile with notification monitoring off. RAM is the working set. Your numbers will vary with hardware, background services and open pages.

## Build and support

The Rust workspace lives in [crates](crates). On Windows, install stable Rust with the MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. Run `cargo build --locked --release -p pixo`. The executable is `target/release/Pixo.exe`. The [installer](installer/Pixo3.iss) uses Inno Setup 6. The C# project under `src` and its scripts belong to the earlier app.

If something goes wrong, [open an issue](https://github.com/Prism99-collab/Pixo/issues) with your Windows version, Pixo version and steps to reproduce it. Remove private text, file paths, keys and pairing codes from screenshots and logs first.

Pixo is free to use at home and at work. See the [license](LICENSE), [trademarks](TRADEMARKS.md) and [third-party notices](THIRD-PARTY-NOTICES.md).
