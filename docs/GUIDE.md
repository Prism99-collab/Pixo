# Using Pixo

## Install or update

Choose the [official Windows installer](https://github.com/Prism99-collab/Pixo/releases/latest) for your processor. Intel and AMD PCs use x64. Snapdragon PCs use ARM64. If you’re unsure, check **Settings → System → About → System type** in Windows.

The installers are unsigned. Each release includes a file called **SHA256SUMS.txt**. Compare the SHA-256 of your installer with the entry for its exact filename. If Windows flags a file, leave it quarantined and [report the detection](https://github.com/Prism99-collab/Pixo/issues/new). Include the Pixo version and detection name. Keep private messages, personal paths, keys and pairing codes out of public reports.

- **Pixo 3.0.4 or later** checks for updates at startup when enabled. Choose **Install and restart** when you’re ready. To check manually or change that setting, open **Preferences → Updates**.
- **Pixo 3.0.3 or earlier** needs one manual upgrade. Install over your existing copy to keep your settings.
- **Pixo 2** should be closed before setup. You can remove the old app and keep its profile. Pixo copies supported settings, notes and reminders on first launch. If you keep both, turn off startup for Pixo 2 to avoid shortcut conflicts.

Pixo 4 uses the same installation and profile folders as Pixo 3. You can leave those folders in place. To launch Pixo at sign-in, turn on **Preferences → General → Start with Windows**.

## Make it yours

Move the pointer to the top edge of your screen or press **Win + Alt + N**. Select a page along the bottom, or swipe sideways with two fingers on the touchpad.

Choose **… → Reorder** to move pages. Drag a page into place or select it and then select its new position. Home stays first.

The gear beside Search opens Preferences. Under **Appearance → Idle**, choose what you want to see when Pixo folds away. Drag a reading to move it, or drag the preview edges to resize the notch. **Adjust** fits the selected readings. For a quieter background, turn off **Show particles** under **Appearance → Themes**.

### Switch between saved setups

In **Preferences → Profiles**, choose **Save as new** to capture your current layout, colors, timing, shortcuts and sounds. The first profile keeps the setup you had before the update. You can rename it, but you can’t delete it.

Select the profile icon at the top of the notch to switch. Click the pencil beside a name to edit it without switching. In Preferences you can also swipe left on a profile card. **Duplicate** copies that saved setup. **Replace with current settings** overwrites it after confirmation.

## Common questions

**Can I turn off the Caps Lock indicator?**

Search for **Caps Lock** in Preferences. The **System alerts** switch also controls Wi-Fi and power notices.

**Why does Flow show an unread badge without a message?**

Flow can show the text an app shares with Windows. For Discord, enable desktop notifications in Discord and allow Notification Center entries under **Windows Settings → System → Notifications → Discord**. Banners can stay off. **Load preview** in Flow opens the conversation in Discord and may mark it as read.

**Why is the first conversion slower?**

Toolbox uses Windows’ built-in picture tools where possible. If a conversion needs FFmpeg and a verified copy isn’t available, Toolbox asks before downloading it. The files you convert stay on your PC.

**Why does a song sound different from the one I linked?**

A Spotify link in Downloads looks up matching recordings on other services. The result can differ from the original. Only save material you have permission to use.

**Where are the other guides?**

See [Gaming](GAMING.md) for libraries and recaps, [Phone Remote](PHONE-REMOTE.md) for remote access and [Privacy](../PRIVACY.md) for app permissions and online services.

## Build from source

Read the [license](../LICENSE) before building. On Windows, install stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Run `cargo build --locked --release -p pixo` from the repository root. The executable is `target/release/Pixo.exe`.

The Rust app lives in [crates](../crates). The [Windows installer](../installer/Pixo3.iss) uses Inno Setup 6. The C# project in `src` and its scripts belong to Pixo 2.
