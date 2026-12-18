using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace DynamicNotch;

/// <summary>User preferences, stored as JSON in %APPDATA%\DynamicNotch\settings.json.</summary>
public sealed class Settings
{
    public bool MinimalWhenIdle { get; set; } = true;
    public bool EcoOnBattery { get; set; } = true;
    /// <summary>The pages after Home in the order chosen in Preferences (empty: the usual order).</summary>
    public List<int> PageOrder { get; set; } = new();
    // Null shows all enabled pages in the configured order. An empty list pins only Home.
    public List<int>? PinnedPages { get; set; }
    public bool ShowAllPageIcons { get; set; }
    /// <summary>Clicking another page slides the strip to it (off: the page fades in where you look, faster).</summary>
    public bool PageSlide { get; set; } = false;
    /// <summary>The closed notch's size: small, standard, large or xl (NotchWindow.NotchSize).</summary>
    public string NotchSize { get; set; } = "standard";
    /// <summary>How solid the notch's body is, 40 to 100 %.</summary>
    public int BodyOpacity { get; set; } = 100;
    /// <summary>The closed notch: notch, capsule or line ("": from IslandLook). Its sizes (0: from NotchSize's step).</summary>
    public string ClosedStyle { get; set; } = "";
    public double NotchWidth { get; set; }
    public double NotchHeight { get; set; }
    public double EdgeGap { get; set; } = 7;
    public double LineLength { get; set; } = 118;
    public double LineThickness { get; set; } = 6;
    public string DisplayTarget { get; set; } = ""; // primary, active, or a Windows display name
    /// <summary>Where the notch sits along the top: -1 all the way left, 0 the centre, 1 all the way right.</summary>
    public double PosX { get; set; }
    /// <summary>The line's distance from the edge (the capsule's is EdgeGap).</summary>
    public double LineGap { get; set; }
    /// <summary>The line fills as the song plays (NotchWindow.ClosedParts).</summary>
    public bool LineProgress { get; set; } = true;
    /// <summary>The open panel's size: compact, standard, large or xl (NotchWindow.PanelScale).</summary>
    public string PanelSize { get; set; } = "standard";
    /// <summary>The notch's font ("": Segoe UI Variable) and how sharp its text is drawn: soft, standard, sharp or crisp (NotchWindow.Type).</summary>
    public string NotchFont { get; set; } = "";
    public string TextSharpness { get; set; } = "standard";
    /// <summary>The Music page (NotchWindow.Music): its view (lyrics, stage, cover), the words' size (s, m, l), the cover as its
    /// background, the words looked up online (LRCLIB), and the time shown as what's left.</summary>
    public string MusicView { get; set; } = "lyrics";
    public string MusicSize { get; set; } = "m";
    public bool MusicCoverBg { get; set; } = true;
    /// <summary>How blurred that cover is, 0-100 (%).</summary>
    public int MusicBgBlur { get; set; } = 65;
    /// <summary>How clearly it shows through, 10-100 (%).</summary>
    public int MusicBgClear { get; set; } = 58;
    public bool LyricsOnline { get; set; } = true;
    public bool MusicRemaining { get; set; } = true;
    /// <summary>How far one notch of the wheel on the song's bar moves, in seconds.</summary>
    public int MusicSeekStep { get; set; } = 5;
    /// <summary>What the closed notch shows beside the face, in this order (clock, date, battery, weather, cpu, claude); and the order of all of them in Preferences.</summary>
    public List<string> ClosedParts { get; set; } = new();
    public List<string> ClosedPartOrder { get; set; } = new();
    /// <summary>Every Pixo window left out of screen captures (calls, recordings, screenshots): Services/CaptureGuard.</summary>
    public bool HideFromCapture { get; set; }
    /// <summary>Scripts can show a notice with <c>Pixo.exe --notify</c> (Services/ScriptNotices).</summary>
    public bool ScriptNotices { get; set; } = true;
    /// <summary>The Terminal page: the folder it was last in, and the last 50 commands (none that look like a password or a key).</summary>
    public string TerminalFolder { get; set; } = "";
    public List<string> TerminalHistory { get; set; } = new();
    public bool NotificationAlerts { get; set; } = true;
    /// <summary>The sound for messages, reminders and finished answers: bubble, glass, wood, pluck, ding, rise or none.</summary>
    public string AlertSound { get; set; } = "soft";
    /// <summary>Pinitor: batteries of wireless devices of most brands, read by the bundled BatteryHub (Services/BatteryHubReader).</summary>
    public bool DeviceHub { get; set; } = true;
    /// <summary>The Search page opens on its AI side (it remembers the last one picked).</summary>
    public bool SearchPageAi { get; set; }
    /// <summary>The Search page opens on Notes.</summary>
    public bool SearchPageNotes { get; set; }
    /// <summary>The day the face last said hello (once a day, not at every start).</summary>
    public string FaceHelloDay { get; set; } = "";
    /// <summary>Flow → Chats: conversations cleared, up to the message they were cleared at (a newer one brings them back).</summary>
    public Dictionary<string, DateTime> ChatsCleared { get; set; } = new();
    /// <summary>Calm alerts: shorter pop-ups; offers and floods don't pop up (the face glances, they wait in Notifs &amp; alerts).</summary>
    public bool CalmAlerts { get; set; } = true;
    /// <summary>Check public releases and remember which version has already been announced.</summary>
    public bool CheckUpdates { get; set; } = true;
    public string UpdateNotified { get; set; } = "";

    // ── the Phone page (NotchWindow.PhoneLink, Services/PhoneLink)
    /// <summary>Receiving from the phone when the page opens.</summary>
    public bool PhoneOn { get; set; } = true;
    /// <summary>Where files from the phone go ("" : the Downloads folder).</summary>
    public string PhoneFolder { get; set; } = "";
    /// <summary>When something arrives: "nothing", "open" (it opens) or "folder" (its folder, with it selected).</summary>
    public string PhoneOpen { get; set; } = "nothing";
    public bool PhoneCopyText { get; set; } = true;
    /// <summary>A link sent from the phone also opens in the browser (only http and https).</summary>
    public bool PhoneOpenLinks { get; set; }
    /// <summary>Show this PC's local address on the Phone page (off: hidden, so a stream or a screen share never shows it).</summary>
    public bool PhoneShowAddress { get; set; }
    public bool ShowBatteryTile { get; set; } = true;
    /// <summary>Show the Wi-Fi network's name on the Home tile, in search and in the "connected" pop-up (off: just "Wi-Fi").</summary>
    public bool ShowWifiName { get; set; }
    public bool PhoneNotify { get; set; } = true;
    /// <summary>Minutes of quiet (the page not open) before it stops receiving; 0: never.</summary>
    public int PhoneStopAfter { get; set; } = 15;
    /// <summary>The same code every time (a bookmark on the phone keeps working); off: a new one each time.</summary>
    public bool PhoneKeepCode { get; set; }
    public string PhoneToken { get; set; } = "";
    public int PhonePort { get; set; } = 48654;

    // ── the Toolbox page (NotchWindow.Toolbox, Services/Toolbox)
    /// <summary>Where results go: "beside" (next to the original), "downloads", or "folder" (<see cref="ToolboxFolder"/>).</summary>
    public string ToolboxSaveTo { get; set; } = "beside";
    public string ToolboxFolder { get; set; } = "";
    /// <summary>When a file is made: "nothing", "open" (it opens) or "folder" (its folder, with it selected).</summary>
    public string ToolboxThen { get; set; } = "nothing";
    /// <summary>Text results (tidy JSON, a case, Base64, a PDF's text, a fingerprint) go straight on the clipboard; off: a Copy button.</summary>
    public bool ToolboxCopyText { get; set; } = true;
    /// <summary>Pictures and videos: "small" (lighter files), "balanced" or "best" (closest to the original).</summary>
    public string ToolboxPictureQuality { get; set; } = "balanced";
    public string ToolboxVideoQuality { get; set; } = "balanced";
    /// <summary>How much of a video a GIF takes, from the start, in seconds.</summary>
    public int ToolboxGifSeconds { get; set; } = 10;
    /// <summary>A GIF's frames a second, and its widest (a smaller video stays its size).</summary>
    public int ToolboxGifFps { get; set; } = 15;
    public int ToolboxGifWidth { get; set; } = 480;
    /// <summary>The page offers what you copied (a file, a picture, some text).</summary>
    public bool ToolboxOfferCopied { get; set; } = true;
    /// <summary>The page lists what you made lately; <see cref="ToolboxKeep"/>: the list is kept when Pixo restarts.</summary>
    public bool ToolboxShowRecent { get; set; } = true;
    public bool ToolboxKeep { get; set; } = true;
    /// <summary>What was made lately, newest first: "path\tnote".</summary>
    public List<string> ToolboxRecent { get; set; } = new();
    /// <summary>The drop zone offers the Toolbox next to the shelf.</summary>
    public bool ToolboxInDrop { get; set; } = true;
    /// <summary>Every alert and notification stays the same time (<see cref="AlertSeconds"/>); off: each its own.</summary>
    public bool AlertSame { get; set; }
    /// <summary>How long each alert stays when <see cref="AlertSame"/> is on, in seconds (0.1 to 30).</summary>
    public double AlertSeconds { get; set; } = 3;
    /// <summary>Back on Home after a while: one short line beside the face (new messages, someone waiting, a reminder soon).</summary>
    public bool FaceHints { get; set; } = true;
    /// <summary>Apps whose notifications never pop up (kept in Notifs &amp; alerts; the face glances), in lower case.</summary>
    public List<string> QuietApps { get; set; } = new();
    public bool ClipboardAlerts { get; set; } = true;
    /// <summary>Clipboard &amp; Files: what you copy is kept in the history (off: nothing new, what's there stays); how many texts (pictures: 12).</summary>
    public bool ClipHistoryOn { get; set; } = true;
    public int ClipKeepTexts { get; set; } = 40;
    /// <summary>Flow: how many days of notifications are kept, and how many hours "Later" hides one.</summary>
    public int NotifKeepDays { get; set; } = 14;
    public int SnoozeHours { get; set; } = 3;
    public bool SystemAlerts { get; set; } = true;
    /// <summary>"Opening Spotify" when an app starts.</summary>
    public bool AppLaunchAlerts { get; set; } = true;
    public bool ShowMediaActivity { get; set; } = true;
    public bool AnimatedVisualizer { get; set; } = true;
    /// <summary>How the music shows in the closed notch: "ribbon", "pillars", "bounce" or "pulse".</summary>
    public string MusicWave { get; set; } = "ribbon";
    /// <summary>How the resting notch looks: "classic" (the pill), "horizon", "mercury" or "eclipse".</summary>
    public string IslandStyle { get; set; } = "classic";
    public bool HoverToOpen { get; set; } = true;
    public bool HideInFullscreen { get; set; } = true;
    /// <summary>Game mode: a tiny frame-rate pill while a game is in front.</summary>
    public bool GameStats { get; set; } = true;
    public bool SlimOverWindows { get; set; } = true;
    public bool StartWithWindows { get; set; } = true;
    public bool KeepRunning { get; set; } = true;
    /// <summary>Dragging a file onto the notch keeps it on the shelf.</summary>
    public bool ShelfDrop { get; set; } = true;
    /// <summary>The notch shows things but reacts to nothing (unlocked from the tray icon).</summary>
    public bool Locked { get; set; }
    /// <summary>The neon skin (the yellow button in the control center).</summary>
    public bool Neon { get; set; }
    /// <summary>The same switch under its name in settings saved before 1.8.1: read, never written again.</summary>
    [JsonPropertyName("Cyberpunk"), JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    public bool LegacyNeon { get => false; set { if (value) Neon = true; } }
    /// <summary>"original", "neon", "liquid", "crystal", "abyss", "g6" (Dusk), "coffee", "minimal" or "mono" (the default).</summary>
    public string Theme { get; set; } = "mono";
    /// <summary>The Settings window's look: "notch" (its theme's colours), "system", "dark" or "light".</summary>
    public string SettingsLook { get; set; } = "notch";
    /// <summary>The little hints under a button when the pointer rests on it, in the open notch.</summary>
    public bool HoverHints { get; set; } = true;

    // ── the Downloads page (NotchWindow.Downloads, Services/Grab)
    /// <summary>Where downloads go ("" : the Downloads folder).</summary>
    public string DlFolder { get; set; } = "";
    /// <summary>How a link is taken: "auto" (Pixo picks), "video", "audio", "images", "page" or "file".</summary>
    public string DlKind { get; set; } = "auto";
    /// <summary>A page saved as "pdf" or "html".</summary>
    public string DlPage { get; set; } = "pdf";
    /// <summary>Pictures of a page: leave out the small ones (icons, buttons).</summary>
    public bool DlLargeImages { get; set; } = true;
    /// <summary>The sharpest video wanted: "best", "2160", "1440", "1080", "720" or "480".</summary>
    public string DlQuality { get; set; } = "best";
    /// <summary>Music as "mp3" or "m4a".</summary>
    public string DlAudio { get; set; } = "mp3";
    /// <summary>How many download at the same time (the others wait their turn).</summary>
    public int DlAtOnce { get; set; } = 2;
    public bool DlNotify { get; set; } = true;
    /// <summary>When one is done: "nothing", "open" (it opens) or "folder" (its folder, with it selected).</summary>
    public string DlThen { get; set; } = "nothing";
    /// <summary>A link to a playlist takes the whole list (off: only the video the link is on).</summary>
    public bool DlPlaylist { get; set; }

    // ── the Tools page's timer (NotchWindow.Pages): its lengths in minutes, the rounds before the long break, and
    // what starts by itself ("off": the next one waits for a click, "breaks", or "both")
    public int TimerFocusMin { get; set; } = 25;
    public int TimerBreakMin { get; set; } = 5;
    public int TimerLongBreakMin { get; set; } = 15;
    public int TimerRounds { get; set; } = 4;
    public string TimerAutoNext { get; set; } = "off";
    /// <summary>The Hardware page's temperatures in "c" or "f".</summary>
    public string TempUnit { get; set; } = "c";
    /// <summary>The Weather page's wind: "auto" (km/h, or mph with °F), "kmh", "mph", "ms" or "kn".</summary>
    public string WindUnit { get; set; } = "auto";
    /// <summary>Strain warnings ("Overload risk" in Neon) and what they watch.</summary>
    public bool StrainWarnings { get; set; } = true;
    public bool StrainCpu { get; set; } = true;
    public bool StrainGpu { get; set; } = true;
    public bool StrainRam { get; set; } = true;
    public bool StrainGpuTemp { get; set; } = true;
    public bool StrainCpuTemp { get; set; }
    /// <summary>Where each strain target's line is (% or °C).</summary>
    public double StrainCpuLine { get; set; } = 90;
    public double StrainGpuLine { get; set; } = 95;
    public double StrainRamLine { get; set; } = 90;
    public double StrainGpuTempLine { get; set; } = 85;
    public double StrainCpuTempLine { get; set; } = 90;
    /// <summary>The FPS pill's extras (off by default) and their colours (#RRGGBB; null = soft white).</summary>
    public bool FpsCpu { get; set; }
    public bool FpsGpu { get; set; }
    public bool FpsCpuTemp { get; set; }
    public bool FpsGpuTemp { get; set; }
    public string? FpsCpuColor { get; set; }
    public string? FpsGpuColor { get; set; }
    /// <summary>The whole FPS pill's size in games (0.85 small, 1 normal, 1.2 large, 1.4 extra large).</summary>
    public double FpsScale { get; set; } = 1;
    /// <summary>Your colours from the Colors page (#RRGGBB); null = the notch decides.</summary>
    public string? ColorAccent { get; set; }
    public string? ColorGlow { get; set; }
    public string? ColorEdge { get; set; }
    public string? ColorClock { get; set; }
    /// <summary>The notch's own body (kept dark, so text stays readable).</summary>
    public string? ColorPanel { get; set; }
    /// <summary>The side pills' outline and glow (instead of each activity's own colour).</summary>
    public string? ColorPills { get; set; }
    /// <summary>"en", "fr" or "ar".</summary>
    public string Language { get; set; } = "en";
    /// <summary>Control-center pages switched off in Preferences (1 System, 2 Tools, 3 Clipboard &amp; Files, 4 Colors).</summary>
    public List<int> HiddenPages { get; set; } = new();
    /// <summary>The first-start hello was shown (a new install says where the notch is and how to open it).</summary>
    public bool Welcomed { get; set; }

    // Smart page: every helper can be switched off; meeting mode is opt-in
    public bool SmartBatteryDrain { get; set; } = true;
    public bool SmartChargeReminder { get; set; } = true;
    public bool SmartConnection { get; set; } = true;
    public bool SmartDownloads { get; set; } = true;
    public bool SmartBreaks { get; set; } = true;
    public int BreakMinutes { get; set; } = 90;
    public bool MeetingMode { get; set; }

    /// <summary>The little hacker who drops by on her swing.</summary>
    public bool Companion { get; set; } = true;
    public bool CompanionInCalls { get; set; } = true;
    /// <summary>The little face that lives in the idle notch.</summary>
    public bool NotchFace { get; set; } = true;
    /// <summary>The companion: the face comes down from the notch now and then for a little moment.</summary>
    public bool FaceCompanion { get; set; } = true;
    /// <summary>How much you enjoy its visits (-10..10), learned from what you do when it's out: it sets how often it comes.</summary>
    public int CompanionLike { get; set; }
    /// <summary>The face's hat: auto (the season's), none, beanie, cap, party, crown, santa, witch.</summary>
    public string FaceOutfit { get; set; } = "auto";
    /// <summary>Unused for 5 s, the idle notch and the music pill tuck in small.</summary>
    public bool CompactWhenResting { get; set; } = true;
    /// <summary>At rest the notch floats just below the top edge as a rounded island.</summary>
    public bool IslandLook { get; set; } = true;
    /// <summary>A soft click for each key typed in Pixo's boxes, and a tiny tick for Caps Lock.</summary>
    public bool TypingSounds { get; set; } = true;
    /// <summary>The side pills tuck into the notch as a small light, sliding out when they start or the pointer is near.</summary>
    public bool TuckPills { get; set; } = true;
    /// <summary>The face's little sounds (hello, a poke, an answer done).</summary>
    public bool FaceSounds { get; set; } = true;
    /// <summary>Small sounds for what you do in the notch (pick, copy, pin, delete, done...).</summary>
    public bool UiSounds { get; set; } = true;
    /// <summary>Preferences → Sounds: the set the interface sounds come from (theme, soft, warm or synth).</summary>
    public string SoundKit { get; set; } = "theme";
    /// <summary>The face's voice: look (follows the face's look), warm or robot.</summary>
    public string FaceVoice { get; set; } = "look";
    /// <summary>How loud, in percent (100 = as made, up to 200).</summary>
    public int UiVolume { get; set; } = 100;
    public int FaceVolume { get; set; } = 100;
    public int TypingVolume { get; set; } = 100;
    /// <summary>Sounds turned off one by one: an interface sound's name, or "face:" and a feeling.</summary>
    public List<string> SoundsOff { get; set; } = new();
    /// <summary>Now and then a one-line tip from the face, each said once (NotchWindow.FaceTips).</summary>
    public bool FaceTips { get; set; } = true;
    public List<string> FaceTipsSeen { get; set; } = new();
    /// <summary>Games already told that the way they draw hides the FPS pill (once each).</summary>
    public List<string> FpsHiddenTips { get; set; } = new();
    /// <summary>The companion's size: 0.85 small, 1 medium, 1.2 large.</summary>
    public double CompanionSize { get; set; } = 1.0;
    public DateTime? LastDownloadsNag { get; set; }

    // ── calls (the Calls page)
    /// <summary>Opening the notch during a call lands on the Calls page.</summary>
    public bool CallsOpenOnCall { get; set; } = true;
    /// <summary>Camera, share, hang up and raise hand press the call app's own shortcut (Teams, Zoom, Meet).</summary>
    public bool CallShortcuts { get; set; } = true;
    /// <summary>Answer and Decline on a ringing call's pop-up, End call on a call's: off until you turn it on.</summary>
    public bool CallButtons { get; set; } = true;
    /// <summary>When a call starts: pause the music, quiet the other apps, hold notifications.</summary>
    public bool CallPauseMusic { get; set; }
    public bool CallQuietOthers { get; set; }
    /// <summary>How low the other apps go then, in percent of where they were.</summary>
    public int CallQuietLevel { get; set; } = 25;
    public bool CallFocus { get; set; }
    /// <summary>"You're muted" when you talk with the call's mic off.</summary>
    public bool MutedTalkWarning { get; set; } = true;
    /// <summary>Presenter mode also hides the desktop icons.</summary>
    public bool PresenterHidesIcons { get; set; } = true;
    /// <summary>A short list of past calls (app, when, how long) on the Calls page.</summary>
    public bool CallHistory { get; set; } = true;
    /// <summary>One-click messages for the call's chat.</summary>
    public List<string> CallReplies { get; set; } = new() { "Be right back", "Can you hear me?", "One sec, I'm muted", "I'll call you back", "Sharing my screen now" };

    /// <summary>Files hidden from Clipboard &amp; Files → Recent (the files themselves stay where they are).</summary>
    public List<string> RecentHidden { get; set; } = new();

    // ── the search
    /// <summary>The key that opens the search: "alt-space", "ctrl-space", "ctrl-alt-space", "win-alt-space" or "off".</summary>
    public string SearchHotkey { get; set; } = "alt-space";
    /// <summary>With the notch open and the pointer on it, typing opens the search.</summary>
    public bool SearchTypeToOpen { get; set; } = true;
    /// <summary>The magnifier in the control center's header.</summary>
    public bool SearchButton { get; set; } = true;
    /// <summary>The empty search: your most-used apps, recent searches, things to try.</summary>
    public bool SearchFrequent { get; set; } = true;
    public bool SearchRecent { get; set; } = true;
    public bool SearchTry { get; set; } = true;
    /// <summary>Apps taken out of "Frequent" (their Start menu ids).</summary>
    public List<string> SearchHiddenApps { get; set; } = new();
    /// <summary>Files anywhere on the PC from Windows' index, and the words inside documents.</summary>
    public bool SearchWholePc { get; set; } = true;
    public bool SearchInsideFiles { get; set; } = true;
    /// <summary>Open windows, and what you copied or kept on the shelf.</summary>
    public bool SearchWindows { get; set; } = true;
    public bool SearchClipboard { get; set; } = true;
    /// <summary>Plain-language commands ("volume 30", "remind me…") and quick answers (sums, time zones…).</summary>
    public bool SearchCommands { get; set; } = true;
    /// <summary>What you pick for what you type moves to the top.</summary>
    public bool SearchLearn { get; set; } = true;
    /// <summary>The web search at the bottom: "google", "bing", "duckduckgo" or "brave".</summary>
    public string SearchEngine { get; set; } = "google";
    /// <summary>The AI assistant offered for questions: "chatgpt", "claude", "perplexity", "copilot" or "off".</summary>
    public string SearchAssistant { get; set; } = "chatgpt";
    /// <summary>The AI chat inside the search (OpenRouter; the key is kept apart, encrypted).</summary>
    public decimal AiDayBudget { get; set; }
    public decimal AiMonthBudget { get; set; }
    public string AiDayAlert { get; set; } = "";
    public string AiMonthAlert { get; set; } = "";
    public bool AiChat { get; set; } = true;
    /// <summary>The Work page: Recent folded away; what you work on not noted (paused).</summary>
    public bool WorkRecentHidden { get; set; }
    public bool WorkPaused { get; set; }
    /// <summary>The OpenRouter model id ("openrouter/free" picks a free one).</summary>
    public string AiModel { get; set; } = "openrouter/free";
    /// <summary>It may act on the PC (commands, files, clipboard, opening things).</summary>
    public bool AiTools { get; set; } = true;
    /// <summary>It may search the web and read pages.</summary>
    public bool AiWeb { get; set; } = true;
    /// <summary>Chats are kept on the PC to come back to.</summary>
    public bool AiHistory { get; set; } = true;
    /// <summary>Asking from the search goes on with the last chat when it was used in the last 30 minutes.</summary>
    public bool AiContinue { get; set; } = true;
    /// <summary>How it answers: "brief", "balanced" or "detailed".</summary>
    public string AiStyle { get; set; } = "brief";
    /// <summary>"precise", "balanced" or "creative" (the model's temperature).</summary>
    public string AiCreativity { get; set; } = "balanced";
    /// <summary>What it should always know or do (the user's own words).</summary>
    public string AiInstructions { get; set; } = "";
    /// <summary>How much taller the chat was pulled in the notch (px).</summary>
    public double AiChatExtra { get; set; }
    /// <summary>Where the popped-out chat window was ("x,y,w,h"), and whether it stays on top.</summary>
    public string AiPopBounds { get; set; } = "";
    public bool AiPopTopmost { get; set; } = true;
    /// <summary>Risky commands (deleting, installing, changing settings...) wait for your OK.</summary>
    public bool AiConfirm { get; set; } = true;
    /// <summary>What waits for your OK: "risky" (deleting, installing, killing, downloads, registry, security), "changes" (anything that changes something) or "never".</summary>
    public string AiAsk { get; set; } = "risky";
    /// <summary>Talking to the AI (the mic, Ctrl+M) and hearing its answers.</summary>
    public bool AiVoice { get; set; } = true;
    /// <summary>
    /// "auto" (on this PC once its model is here, else Gemini with a Google key, else Windows), "local" (on this PC),
    /// "windows" (Windows' dictation: words as you speak; needs Windows' online speech setting), "ai" (Gemini / OpenRouter).
    /// </summary>
    public string AiVoiceEngine { get; set; } = "auto";
    /// <summary>The offline model: "fast" (56 MB, about a second) or "accurate" (181 MB, slower).</summary>
    public string AiVoiceModel { get; set; } = "fast";
    /// <summary>Speech the offline engine isn't sure of (Darija, mixed languages) is checked again with Gemini (sends that recording to Google).</summary>
    public bool AiVoiceDoubleCheck { get; set; } = true;
    /// <summary>(Once: "windows", the old default, became "auto": on most PCs Windows' dictation needs a privacy setting turned on first.)</summary>
    public bool AiVoiceAutoMoved { get; set; }
    /// <summary>The language last heard (offline voice): the first words of the next recording are written in it at once.</summary>
    public string AiVoiceLastLang { get; set; } = "";
    /// <summary>The language you speak ("auto": Windows' speech language), e.g. "fr-FR".</summary>
    public string AiVoiceLanguage { get; set; } = "en-US"; // English unless you pick another (Settings → AI chat → Voice); "auto" detects it among yours
    /// <summary>(Once: "auto", the old default, became English: the language is picked in Preferences.)</summary>
    public bool AiVoiceLangMoved { get; set; }
    /// <summary>What you say is sent as soon as you stop talking.</summary>
    public bool AiVoiceSend { get; set; } = false;
    /// <summary>(Once: "send what I say right away" off for everyone: words stay in the box to check, Enter sends.)</summary>
    public bool AiVoiceSendMoved { get; set; }
    /// <summary>Answers read aloud: "voice" (when you talked), "always" or "never".</summary>
    public string AiSpeak { get; set; } = "voice";
    /// <summary>The Windows voice that reads (empty: the default one), and how fast.</summary>
    public string AiVoiceId { get; set; } = "";
    public double AiVoiceRate { get; set; } = 1.0;
    /// <summary>The model that makes pictures (empty: a free one if any, else the cheapest).</summary>
    public string AiImageModel { get; set; } = "";
    /// <summary>The engine the AI searches with first: "google", "brave" or "duckduckgo".</summary>
    public string AiSearchEngine { get; set; } = "google";
    /// <summary>The AI's provider: "gemini" (Google, free, the default) or "openrouter".</summary>
    public string AiProvider { get; set; } = "gemini";
    /// <summary>The Gemini model ("openrouter/free" = Auto: the best that still has free requests today).</summary>
    public string AiGeminiModel { get; set; } = "openrouter/free";
    /// <summary>It keeps short facts about you (what you tell it to remember) and uses them.</summary>
    public bool AiMemory { get; set; } = true;
    /// <summary>Long alerts from apps put in a few words by the AI (never messages from people).</summary>
    public bool AiAlerts { get; set; } = true;
    /// <summary>The free Groq key was offered once (after Google was connected).</summary>
    public bool AiGroqAsked { get; set; }
    /// <summary>Chats older than this many days are deleted (0: keep the newest 60, whatever their age).</summary>
    public int AiKeepDays { get; set; }

    /// <summary>%APPDATA%\Pixo. The first time, the old %APPDATA%\DynamicNotch moves there whole (settings, keys, history).</summary>
    public static string Folder => _folder ??= FindFolder();
    static string? _folder;

    /// <summary>A developer's test copy (DYNAMICNOTCH_DATA=folder): its own data, beside the installed Pixo, nothing set up in Windows.</summary>
    public static readonly string DevData = Environment.GetEnvironmentVariable("DYNAMICNOTCH_DATA") ?? "";

    static string FindFolder()
    {
        if (DevData.Length > 0) { Directory.CreateDirectory(DevData); return DevData; }
        string roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        string now = Path.Combine(roaming, "Pixo"), old = Path.Combine(roaming, "DynamicNotch");
        try { if (!Directory.Exists(now) && Directory.Exists(old)) Directory.Move(old, now); } catch { }
        // a move that couldn't happen (a file in use): keep using the old folder, nothing is lost
        return Directory.Exists(now) || !Directory.Exists(old) ? now : old;
    }

    static string FilePath => Path.Combine(Folder, "settings.json");

    static string BackupPath => Path.Combine(Folder, "settings.bak.json");
    static readonly object SaveLock = new();

    // A damaged settings.json (power cut mid-write, disk hiccup, a bad hand edit) must never wipe the user's
    // preferences: fall back to the last good copy, and keep the damaged file aside instead of saving over it.
    public static Settings Load()
    {
        if (TryRead(FilePath) is { } main) return Upgrade(main);
        bool damaged = File.Exists(FilePath);
        if (TryRead(BackupPath) is { } backup)
        {
            if (damaged) KeepAside();
            return Upgrade(backup);
        }
        if (damaged) KeepAside();
        return new Settings();
    }

    /// <summary>Settings saved by older versions, in today's words (the neon theme had another name before 1.8.1).</summary>
    static Settings Upgrade(Settings s)
    {
        if (string.Equals(s.Theme, "cyber" + "punk", StringComparison.OrdinalIgnoreCase)) s.Theme = "neon";
        return s;
    }

    static Settings? TryRead(string path)
    {
        try
        {
            if (!File.Exists(path)) return null;
            string? text = null;
            for (int attempt = 0; attempt < 4 && text == null; attempt++)
                try { text = File.ReadAllText(path); }
                catch (IOException) when (attempt < 3) { Thread.Sleep(150); } // another app (antivirus, a sync tool) has it this moment
            if (text == null) return null;
            if (string.IsNullOrWhiteSpace(text) || text.IndexOf('\0') >= 0) return null;
            return JsonSerializer.Deserialize<Settings>(text);
        }
        catch { return null; }
    }

    static void KeepAside()
    {
        try { File.Copy(FilePath, Path.Combine(Folder, "settings.damaged.json"), true); } catch { }
    }

    static long _saveStamp, _writtenStamp;
    static bool _sealed;

    // made once: a new one per save threw away what the serializer had learned about the settings (tens of ms each time)
    static readonly JsonSerializerOptions Indented = new() { WriteIndented = true };

    /// <summary>
    /// Writes these settings now and keeps them: nothing else saved this session lands over them (a reset, just before
    /// Pixo restarts: the old preferences it still holds must not come back on its way out).
    /// </summary>
    public void SaveAndSeal()
    {
        SaveNow();
        _sealed = true;
    }

    /// <summary>
    /// Saves in the background (the screen never waits for the disk): what's saved is a copy made right now, and an
    /// older copy never lands after a newer one.
    /// </summary>
    public void Save()
    {
        string json;
        try { json = JsonSerializer.Serialize(this, Indented); } catch { return; }
        long stamp = Interlocked.Increment(ref _saveStamp);
        Task.Run(() => Write(json, stamp));
    }

    /// <summary>Saves now, on this thread (Pixo closing, Windows shutting down).</summary>
    public void SaveNow()
    {
        string json;
        try { json = JsonSerializer.Serialize(this, Indented); } catch { return; }
        Write(json, Interlocked.Increment(ref _saveStamp));
    }

    // Written to a temp file first, then swapped in, the previous good file becoming the backup:
    // at every moment either the old or the new settings are whole on disk.
    static void Write(string json, long stamp)
    {
        lock (SaveLock)
        {
            if (_sealed || stamp < _writtenStamp) return; // sealed (a reset), or a newer copy is already on the disk
            _writtenStamp = stamp;
            string tmp = FilePath + ".tmp";
            try
            {
                Directory.CreateDirectory(Folder);
                using (var fs = new FileStream(tmp, FileMode.Create, FileAccess.Write, FileShare.None))
                using (var w = new StreamWriter(fs))
                {
                    w.Write(json);
                    w.Flush();
                    fs.Flush(true);
                }
                if (TryRead(FilePath) != null)
                {
                    try { File.Replace(tmp, FilePath, BackupPath, true); return; }
                    catch { File.Copy(FilePath, BackupPath, true); }
                }
                File.Move(tmp, FilePath, true);
            }
            catch
            {
                try { File.Delete(tmp); } catch { }
            }
        }
    }
}
