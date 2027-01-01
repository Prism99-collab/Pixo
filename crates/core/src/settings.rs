//! The user's preferences, `settings.json` in the data folder: every setting Pixo 2 had, under the same names in the
//! file (so a settings.json from Pixo 2 reads as it is), each field the snake_case of its C# name.
//!
//! A damaged settings.json (power cut mid-write, disk hiccup, a bad hand edit) never wipes the preferences: the last
//! good copy (settings.bak.json) is used, and the damaged file is kept aside (settings.damaged.json) instead of being
//! saved over.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

const FILE: &str = "settings.json";
const BACKUP: &str = "settings.bak.json";
const DAMAGED: &str = "settings.damaged.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Particles {
    pub enabled: bool,
    pub shape: String,
    pub colors: String,
    pub speed: u16,
    pub density: u16,
    pub horizontal: i16,
    pub vertical: i16,
    pub depth: i16,
    pub spin: i16,
    pub lighting: String,
    pub brightness: u16,
    pub tempo: u16,
    pub rain: bool,
}

impl Default for Particles {
    fn default() -> Self {
        Self {
            enabled: true, shape: "Shuffle".into(), colors: "Theme".into(), speed: 100, density: 100,
            horizontal: 0, vertical: 100, depth: 0, spin: 0,
            lighting: "Still".into(), brightness: 100, tempo: 100, rain: true,
        }
    }
}
impl Particles {
    pub fn mono() -> Self {
        Self { enabled: false, lighting: "Off".into(), ..Self::default() }
    }
    pub fn neon() -> Self {
        Self { shape: "Default".into(), ..Self::default() }
    }
    fn unchanged(&self) -> bool { self.enabled && self.matches_defaults("Shuffle", 100, "Still") }
    fn mono_default(&self) -> bool { !self.enabled && self.matches_defaults("Shuffle", 100, "Off") }
    fn neon_default(&self) -> bool { self.enabled && self.matches_defaults("Default", 100, "Still") }
    fn matches_defaults(&self, shape: &str, density: u16, light: &str) -> bool {
        self.shape == shape && self.colors == "Theme" && self.speed == 100 && self.density == density
            && self.horizontal == 0 && self.vertical == 100 && self.depth == 0 && self.spin == 0
            && self.lighting == light && self.brightness == 100 && self.tempo == 100 && self.rain
    }
}

/// Output effects. A live connection is always started explicitly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioFx {
    pub bands: [i8; 10],
    pub bass: i8,
    pub treble: i8,
    pub pitch: i8,
    pub gain: i8,
    pub balance: i8,
    pub width_delta: i8,
    pub effects: [i8; 6],
    pub bypass: bool,
    pub manual_gain: bool,
}
/// Stable page ID shared with the navigation layer.
pub const AUDIO_PAGE_ID: i32 = 20;

/// User preferences. Fields missing from the file take their default; fields the file has and Pixo doesn't know are
/// ignored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub minimal_when_idle: bool,
    pub eco_on_battery: bool,
    /// Seconds of animation, independent of pointer dwell and leave delays.
    #[serde(skip_serializing_if = "default_notch_open")]
    pub notch_open_seconds: f64,
    #[serde(skip_serializing_if = "default_notch_close")]
    pub notch_close_seconds: f64,
    /// The pages after Home in the order chosen in Preferences (empty: the usual order).
    pub page_order: Vec<i32>,
    /// Last page chosen by the user, by stable ID rather than its position in the bar.
    #[serde(skip_serializing_if = "is_home")]
    pub last_page: usize,

    // Null shows all enabled pages in the configured order. An empty list pins only Home.
    pub pinned_pages: Option<Vec<i32>>,
    pub show_all_page_icons: bool,
    /// On for new and partial profiles. An explicit false selects a crossfade.
    pub page_slide: bool,
    /// The closed notch's size: small, standard, large or xl (NotchWindow.NotchSize).
    pub notch_size: String,
    /// How solid the notch's body is, 40 to 100 %.
    pub body_opacity: i32,
    /// The closed notch: notch, capsule or line ("": from IslandLook). Its sizes (0: from NotchSize's step).
    pub closed_style: String,
    pub notch_width: f64,
    pub notch_height: f64,
    pub edge_gap: f64,
    pub line_length: f64,
    pub line_thickness: f64,
    pub display_target: String,  // primary, active, or a Windows display name
    /// Where the notch sits along the top: -1 all the way left, 0 the centre, 1 all the way right.
    pub pos_x: f64,
    /// The line's distance from the edge (the capsule's is EdgeGap).
    pub line_gap: f64,
    /// The line fills as the song plays (NotchWindow.ClosedParts).
    pub line_progress: bool,
    /// The open panel's size: compact, standard, large or xl (NotchWindow.PanelScale).
    pub panel_size: String,
    /// The notch's font ("": Segoe UI Variable) and how sharp its text is drawn: soft, standard, sharp or crisp (NotchWindow.Type).
    pub notch_font: String,
    pub text_sharpness: String,
    /// The Music page (NotchWindow.Music): its view (lyrics, stage, cover), the words' size (s, m, l), the cover as its
    /// background, the words looked up online (LRCLIB), and the time shown as what's left.
    pub music_view: String,
    pub music_size: String,
    pub music_cover_bg: bool,
    /// How blurred that cover is, 0-100 (%).
    pub music_bg_blur: i32,
    /// How clearly it shows through, 10-100 (%).
    pub music_bg_clear: i32,
    pub lyrics_online: bool,
    pub music_remaining: bool,
    /// How far one notch of the wheel on the song's bar moves, in seconds.
    pub music_seek_step: i32,
    /// Selected idle readings in display order. Preserve legacy ordering when present.
    pub closed_parts: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_idle_info: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_closed_face: bool,
    #[serde(skip_serializing_if = "default_idle_icon_size")]
    pub idle_icon_size: i32,
    #[serde(skip_serializing_if = "default_idle_text_size")]
    pub idle_text_size: i32,
    #[serde(skip_serializing_if = "default_idle_rotate_seconds")]
    pub idle_rotate_seconds: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_idle_timer: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_media_info: bool,
    pub closed_part_order: Vec<String>,
    /// Every Pixo window left out of screen captures (calls, recordings, screenshots): Services/CaptureGuard.
    pub hide_from_capture: bool,
    /// Scripts can show a notice with `Pixo.exe --notify` (Services/ScriptNotices).
    pub script_notices: bool,
    /// The Terminal page: the folder it was last in, and the last 50 commands (none that look like a password or a key).
    pub terminal_folder: String,
    pub terminal_history: Vec<String>,
    pub notification_alerts: bool,
    /// The sound for messages, reminders and finished answers: bubble, glass, wood, pluck, ding, rise or none.
    pub alert_sound: String,
    /// Gain for notification and reminder sounds, independent of UI and face volume.
    #[serde(skip_serializing_if = "default_alert_volume")]
    pub alert_volume: i32,
    /// Pinitor: batteries of wireless devices of most brands, read by the bundled BatteryHub (Services/BatteryHubReader).
    pub device_hub: bool,
    /// The Search page opens on its AI side (it remembers the last one picked).
    pub search_page_ai: bool,
    /// The Search page opens on Notes.
    pub search_page_notes: bool,
    /// The day the face last said hello (once a day, not at every start).
    pub face_hello_day: String,
    /// Flow → Chats: conversations cleared, up to the message they were cleared at (a newer one brings them back).
    /// (C# DateTime values: ISO-8601 text, see `time::parse_iso`)
    pub chats_cleared: BTreeMap<String, String>,
    /// Calm alerts: shorter pop-ups; offers and floods don't pop up (the face glances, they wait in Notifs & alerts).
    pub calm_alerts: bool,
    /// Check public releases and remember which version has already been announced.
    pub check_updates: bool,
    pub update_notified: String,

    // ── the Phone page (NotchWindow.PhoneLink, Services/PhoneLink)
    /// Receiving from the phone when the page opens.
    pub phone_on: bool,
    /// Where files from the phone go ("" : the Downloads folder).
    pub phone_folder: String,
    /// When something arrives: "nothing", "open" (it opens) or "folder" (its folder, with it selected).
    pub phone_open: String,
    pub phone_copy_text: bool,
    /// A link sent from the phone also opens in the browser (only http and https).
    pub phone_open_links: bool,
    /// Show this PC's local address on the Phone page (off: hidden, so a stream or a screen share never shows it).
    pub phone_show_address: bool,
    pub show_battery_tile: bool,
    /// Show the Wi-Fi network's name on the Home tile, in search and in the "connected" pop-up (off: just "Wi-Fi").
    pub show_wifi_name: bool,
    pub phone_notify: bool,
    /// Minutes of quiet (the page not open) before it stops receiving; 0: never.
    pub phone_stop_after: i32,
    /// The same code every time (a bookmark on the phone keeps working); off: a new one each time.
    pub phone_keep_code: bool,
    pub phone_token: String,
    pub phone_port: i32,

    // ── the Toolbox page (NotchWindow.Toolbox, Services/Toolbox)
    /// Where results go: "beside" (next to the original), "downloads", or "folder" (`toolbox_folder`).
    pub toolbox_save_to: String,
    pub toolbox_folder: String,
    /// When a file is made: "nothing", "open" (it opens) or "folder" (its folder, with it selected).
    pub toolbox_then: String,
    /// Text results (tidy JSON, a case, Base64, a PDF's text, a fingerprint) go straight on the clipboard; off: a Copy button.
    pub toolbox_copy_text: bool,
    /// Pictures and videos: "small" (lighter files), "balanced" or "best" (closest to the original).
    pub toolbox_picture_quality: String,
    pub toolbox_video_quality: String,
    /// How much of a video a GIF takes, from the start, in seconds.
    pub toolbox_gif_seconds: i32,
    /// A GIF's frames a second, and its widest (a smaller video stays its size).
    pub toolbox_gif_fps: i32,
    pub toolbox_gif_width: i32,
    /// The page offers what you copied (a file, a picture, some text).
    pub toolbox_offer_copied: bool,
    /// The page lists what you made lately; `toolbox_keep`: the list is kept when Pixo restarts.
    pub toolbox_show_recent: bool,
    pub toolbox_keep: bool,
    /// What was made lately, newest first: "path\tnote".
    pub toolbox_recent: Vec<String>,
    /// The drop zone offers the Toolbox next to the shelf.
    pub toolbox_in_drop: bool,
    /// Every alert and notification stays the same time (`alert_seconds`); off: each its own.
    pub alert_same: bool,
    /// Shared display duration, in tenths of a second from 0.1 to 5.0 seconds.
    pub alert_seconds: f64,
    /// Back on Home after a while: one short line beside the face (new messages, someone waiting, a reminder soon).
    pub face_hints: bool,
    /// Apps whose notifications never pop up (kept in Notifs & alerts; the face glances), in lower case.
    pub quiet_apps: Vec<String>,
    pub clipboard_alerts: bool,
    /// Clipboard & Files: what you copy is kept in the history (off: nothing new, what's there stays); how many texts (pictures: 12).
    pub clip_history_on: bool,
    pub clip_keep_texts: i32,
    /// Flow: how many days of notifications are kept, and how many hours "Later" hides one.
    pub notif_keep_days: i32,
    pub snooze_hours: i32,
    pub system_alerts: bool,
    /// "Opening Spotify" when an app starts.
    pub app_launch_alerts: bool,
    pub show_media_activity: bool,
    pub animated_visualizer: bool,
    /// How the music shows in the closed notch: "ribbon", "pillars", "bounce" or "pulse".
    pub music_wave: String,
    /// How the resting notch looks: "classic" (the pill), "horizon", "mercury" or "eclipse".
    pub island_style: String,
    pub hover_to_open: bool,
    pub hide_in_fullscreen: bool,
    /// Game mode: a tiny frame-rate pill while a game is in front.
    pub game_stats: bool,
    pub gaming_history: bool,
    pub gaming_reports: bool,
    pub slim_over_windows: bool,
    pub start_with_windows: bool,
    pub keep_running: bool,
    /// Dragging a file onto the notch keeps it on the shelf.
    pub shelf_drop: bool,
    /// The notch shows things but reacts to nothing (unlocked from the tray icon).
    pub locked: bool,
    /// The neon skin (the yellow button in the control center).
    pub neon: bool,
    /// The same switch under its name in settings saved before 1.8.1: read, never written again.
    #[doc(hidden)]
    #[serde(rename = "Cyberpunk", skip_serializing)]
    pub legacy_neon: bool,
    /// "original" (the default), "neon", "liquid", "crystal", "abyss", "g6" (Dusk), "coffee", "minimal" or "mono".
    pub theme: String,
    #[serde(skip_serializing_if = "Particles::unchanged")]
    pub particles: Particles,
    #[serde(skip_serializing_if = "Particles::mono_default")]
    pub mono_particles: Particles,
    #[serde(skip_serializing_if = "Particles::neon_default")]
    pub neon_particles: Particles,
    #[serde(skip_serializing_if = "default_salat_clock")]
    pub salat_clock: String,
    /// The Settings window's look: "notch" (its theme's colours), "system", "dark" or "light".
    pub settings_look: String,
    /// The little hints under a button when the pointer rests on it, in the open notch.
    pub hover_hints: bool,

    // ── the Downloads page (NotchWindow.Downloads, Services/Grab)
    /// Where downloads go ("" : the Downloads folder).
    pub dl_folder: String,
    /// How a link is taken: "auto" (Pixo picks), "video", "audio", "images", "page" or "file".
    pub dl_kind: String,
    /// A page saved as "pdf" or "html".
    pub dl_page: String,
    /// Pictures of a page: leave out the small ones (icons, buttons).
    pub dl_large_images: bool,
    /// The sharpest video wanted: "best", "2160", "1440", "1080", "720" or "480".
    pub dl_quality: String,
    /// Music as "mp3" or "m4a".
    pub dl_audio: String,
    /// How many download at the same time (the others wait their turn).
    pub dl_at_once: i32,
    pub dl_notify: bool,
    /// When one is done: "nothing", "open" (it opens) or "folder" (its folder, with it selected).
    pub dl_then: String,
    /// A link to a playlist takes the whole list (off: only the video the link is on).
    pub dl_playlist: bool,

    // ── the Tools page's timer (NotchWindow.Pages): its lengths in minutes, the rounds before the long break, and
    // what starts by itself ("off": the next one waits for a click, "breaks", or "both")
    pub timer_focus_min: i32,
    pub timer_break_min: i32,
    pub timer_long_break_min: i32,
    pub timer_rounds: i32,
    pub timer_auto_next: String,
    /// The Hardware page's temperatures in "c" or "f".
    pub temp_unit: String,
    /// Hardware rail order and pins use stable section names, independent of translation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hardware_order: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hardware_pins: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hardware_apps_top: bool,
    /// The Weather page's wind: "auto" (km/h, or mph with °F), "kmh", "mph", "ms" or "kn".
    pub wind_unit: String,
    /// Strain warnings ("Overload risk" in Neon) and what they watch.
    pub windows_incidents: bool,
    pub strain_warnings: bool,
    pub strain_cpu: bool,
    pub strain_gpu: bool,
    pub strain_ram: bool,
    pub strain_gpu_temp: bool,
    pub strain_cpu_temp: bool,
    /// Where each strain target's line is (% or °C).
    pub strain_cpu_line: f64,
    pub strain_gpu_line: f64,
    pub strain_ram_line: f64,
    pub strain_gpu_temp_line: f64,
    pub strain_cpu_temp_line: f64,
    /// The FPS pill's extras (off by default) and their colours (#RRGGBB; null = soft white).
    pub fps_cpu: bool,
    pub fps_gpu: bool,
    pub fps_cpu_temp: bool,
    pub fps_gpu_temp: bool,
    pub fps_cpu_color: Option<String>,
    pub fps_gpu_color: Option<String>,
    /// The whole FPS pill's size in games (0.85 small, 1 normal, 1.2 large, 1.4 extra large).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fps_ram: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fps_ping: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_cpu_temp_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_gpu_temp_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_ram_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_ping_color: Option<String>,
    pub fps_scale: f64,
    /// Your colours from the Colors page (#RRGGBB); null = the notch decides.
    pub color_accent: Option<String>,
    pub color_glow: Option<String>,
    pub color_edge: Option<String>,
    pub color_clock: Option<String>,
    /// The notch's own body (kept dark, so text stays readable).
    pub color_panel: Option<String>,
    /// The side pills' outline and glow (instead of each activity's own colour).
    pub color_pills: Option<String>,
    /// "en", "fr" or "ar".
    pub language: String,
    /// Control-center pages switched off in Preferences (1 System, 2 Tools, 3 Clipboard & Files, 4 Colors).
    pub hidden_pages: Vec<i32>,
    // Always persist this field to distinguish pre-Audio profiles on upgrade.
    pub audio_fx: AudioFx,
    /// The first-start hello was shown (a new install says where the notch is and how to open it).
    pub welcomed: bool,

    // Smart page: every helper can be switched off; meeting mode is opt-in
    pub smart_battery_drain: bool,
    pub smart_charge_reminder: bool,
    pub smart_connection: bool,
    pub smart_downloads: bool,
    pub smart_breaks: bool,
    pub break_minutes: i32,
    pub meeting_mode: bool,
    /// The little hacker who drops by on her swing.
    pub companion: bool,
    pub companion_in_calls: bool,
    /// The little face that lives in the idle notch.
    pub notch_face: bool,
    /// The companion: the face comes down from the notch now and then for a little moment.
    pub face_companion: bool,
    /// How much you enjoy its visits (-10..10), learned from what you do when it's out: it sets how often it comes.
    pub companion_like: i32,
    /// The face's hat: auto (the season's), none, beanie, cap, party, crown, santa, witch.
    pub face_outfit: String,
    /// The notch companion's appearance is independent of the chat answer style.
    #[serde(skip_serializing_if = "default_personality")]
    pub face_personality: String,
    #[serde(skip_serializing_if = "default_face_expression")]
    pub face_expression: i32,
    #[serde(skip_serializing_if = "default_face_frequency")]
    pub face_frequency: i32,
    #[serde(skip_serializing_if = "default_face_movement")]
    pub face_movement: i32,
    /// Unused for 5 s, the idle notch and the music pill tuck in small.
    pub compact_when_resting: bool,
    /// At rest the notch floats just below the top edge as a rounded island.
    pub island_look: bool,
    /// A soft click for each key typed in Pixo's boxes, and a tiny tick for Caps Lock.
    pub typing_sounds: bool,
    /// The side pills tuck into the notch as a small light, sliding out when they start or the pointer is near.
    pub tuck_pills: bool,
    /// The face's little sounds (hello, a poke, an answer done).
    pub face_sounds: bool,
    /// Small sounds for what you do in the notch (pick, copy, pin, delete, done...).
    pub ui_sounds: bool,
    /// Preferences → Sounds: the set the interface sounds come from (theme, soft, warm, synth or ripple).
    pub sound_kit: String,
    /// The face's voice: look (automatic), warm, robot, pip or velvet.
    pub face_voice: String,
    /// How loud, in percent (100 = as made, up to 200).
    pub ui_volume: i32,
    /// Page, tab, wheel and list sounds, relative to interface volume.
    pub motion_volume: i32,
    pub face_volume: i32,
    pub typing_volume: i32,
    /// Sounds turned off one by one: an interface sound's name, or "face:" and a feeling.
    pub sounds_off: Vec<String>,
    /// Relative tuning, in semitones. Unchanged cues require no storage.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sound_pitch: std::collections::BTreeMap<String, i8>,
    /// Now and then a one-line tip from the face, each said once (NotchWindow.FaceTips).
    pub face_tips: bool,
    pub face_tips_seen: Vec<String>,
    /// Games already told that the way they draw hides the FPS pill (once each).
    pub fps_hidden_tips: Vec<String>,
    /// The companion's size: 0.85 small, 1 medium, 1.2 large.
    pub companion_size: f64,
    /// (C# DateTime: ISO-8601 text, see `time::parse_iso`)
    pub last_downloads_nag: Option<String>,

    // ── calls (the Calls page)
    /// Opening the notch during a call lands on the Calls page.
    pub calls_open_on_call: bool,
    /// Camera, share, hang up and raise hand press the call app's own shortcut (Teams, Zoom, Meet).
    pub call_shortcuts: bool,
    /// Answer and Decline on a ringing call's pop-up, End call on a call's: off until you turn it on.
    pub call_buttons: bool,
    /// When a call starts: pause the music, quiet the other apps, hold notifications.
    pub call_pause_music: bool,
    pub call_quiet_others: bool,
    /// How low the other apps go then, in percent of where they were.
    pub call_quiet_level: i32,
    pub call_focus: bool,
    /// "You're muted" when you talk with the call's mic off.
    pub muted_talk_warning: bool,
    /// Presenter mode also hides the desktop icons.
    pub presenter_hides_icons: bool,
    /// A short list of past calls (app, when, how long) on the Calls page.
    pub call_history: bool,
    /// One-click messages for the call's chat.
    pub call_replies: Vec<String>,
    /// Files hidden from Clipboard & Files → Recent (the files themselves stay where they are).
    pub recent_hidden: Vec<String>,

    // ── the search
    /// The key that opens the search: "alt-space", "ctrl-space", "ctrl-alt-space", "win-alt-space" or "off".
    pub search_hotkey: String,
    /// Optional Windows-wide layout shortcuts. Never reserve them on first launch.
    pub desks_hotkeys: bool,
    /// Stable page ID to a Windows key combination. Empty on existing installs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub page_hotkeys: BTreeMap<usize, String>,
    /// With the notch open and the pointer on it, typing opens the search.
    pub search_type_to_open: bool,
    /// The magnifier in the control center's header.
    pub search_button: bool,
    /// The empty search: your most-used apps, recent searches, things to try.
    pub search_frequent: bool,
    pub search_recent: bool,
    pub search_try: bool,
    /// Apps taken out of "Frequent" (their Start menu ids).
    pub search_hidden_apps: Vec<String>,
    /// Files anywhere on the PC from Windows' index, and the words inside documents.
    pub search_whole_pc: bool,
    pub search_inside_files: bool,
    /// Open windows, and what you copied or kept on the shelf.
    pub search_windows: bool,
    pub search_clipboard: bool,
    /// Plain-language commands ("volume 30", "remind me…") and quick answers (sums, time zones…).
    pub search_commands: bool,
    /// What you pick for what you type moves to the top.
    pub search_learn: bool,
    /// The web search at the bottom: "google", "bing", "duckduckgo" or "brave".
    pub search_engine: String,
    /// The AI assistant offered for questions: "chatgpt", "claude", "perplexity", "copilot" or "off".
    pub search_assistant: String,
    /// The AI chat inside the search (OpenRouter; the key is kept apart, encrypted).
    /// (C# decimal)
    pub ai_day_budget: f64,
    /// (C# decimal)
    pub ai_month_budget: f64,
    pub ai_day_alert: String,
    pub ai_month_alert: String,
    pub ai_chat: bool,
    /// The Work page: Recent folded away; what you work on not noted (paused).
    pub work_recent_hidden: bool,
    pub work_paused: bool,
    /// The OpenRouter model id ("openrouter/free" picks a free one).
    pub ai_model: String,
    /// It may act on the PC (commands, files, clipboard, opening things).
    pub ai_tools: bool,
    /// It may search the web and read pages.
    pub ai_web: bool,
    /// Chats are kept on the PC to come back to.
    pub ai_history: bool,
    /// Asking from the search goes on with the last chat when it was used in the last 30 minutes.
    pub ai_continue: bool,
    /// How it answers: "brief", "balanced" or "detailed".
    pub ai_style: String,
    /// Chat tone and face animation. Existing profiles retain the companion.
    #[serde(skip_serializing_if = "default_personality")]
    pub ai_personality: String,
    #[serde(skip_serializing_if = "default_alert_volume")]
    pub ai_expression: i32,
    #[serde(skip_serializing_if = "default_chat_sounds")]
    pub ai_face_sounds: bool,
    /// "precise", "balanced" or "creative" (the model's temperature).
    pub ai_creativity: String,
    /// What it should always know or do (the user's own words).
    pub ai_instructions: String,
    /// How much taller the chat was pulled in the notch (px).
    pub ai_chat_extra: f64,
    /// Where the popped-out chat window was ("x,y,w,h"), and whether it stays on top.
    pub ai_pop_bounds: String,
    pub ai_pop_topmost: bool,
    /// Risky commands (deleting, installing, changing settings...) wait for your OK.
    pub ai_confirm: bool,
    /// What waits for your OK: "risky" (deleting, installing, killing, downloads, registry, security), "changes" (anything that changes something) or "never".
    pub ai_ask: String,
    /// Talking to the AI (the mic, Ctrl+M) and hearing its answers.
    pub ai_voice: bool,
    /// "auto" (on this PC once its model is here, else Gemini with a Google key, else Windows), "local" (on this PC),
    /// "windows" (Windows' dictation: words as you speak; needs Windows' online speech setting), "ai" (Gemini / OpenRouter).
    pub ai_voice_engine: String,
    /// The offline model: "fast" (56 MB, about a second) or "accurate" (181 MB, slower).
    pub ai_voice_model: String,
    /// Speech the offline engine isn't sure of (Darija, mixed languages) is checked again with Gemini (sends that recording to Google).
    pub ai_voice_double_check: bool,
    /// (Once: "windows", the old default, became "auto": on most PCs Windows' dictation needs a privacy setting turned on first.)
    pub ai_voice_auto_moved: bool,
    /// The language last heard (offline voice): the first words of the next recording are written in it at once.
    pub ai_voice_last_lang: String,
    /// The language you speak ("auto": Windows' speech language), e.g. "fr-FR".
    pub ai_voice_language: String,  // English unless you pick another (Settings → AI chat → Voice); "auto" detects it among yours
    /// (Once: "auto", the old default, became English: the language is picked in Preferences.)
    pub ai_voice_lang_moved: bool,
    /// What you say is sent as soon as you stop talking.
    pub ai_voice_send: bool,
    /// (Once: "send what I say right away" off for everyone: words stay in the box to check, Enter sends.)
    pub ai_voice_send_moved: bool,
    /// Answers read aloud: "voice" (when you talked), "always" or "never".
    pub ai_speak: String,
    /// The Windows voice that reads (empty: the default one), and how fast.
    pub ai_voice_id: String,
    pub ai_voice_rate: f64,
    /// The model that makes pictures (empty: a free one if any, else the cheapest).
    pub ai_image_model: String,
    /// The engine the AI searches with first: "google", "brave" or "duckduckgo".
    pub ai_search_engine: String,
    /// The AI's provider: "gemini" (Google, free, the default) or "openrouter".
    pub ai_provider: String,
    /// The Gemini model ("openrouter/free" = Auto: the best that still has free requests today).
    pub ai_gemini_model: String,
    /// It keeps short facts about you (what you tell it to remember) and uses them.
    pub ai_memory: bool,
    /// Long alerts from apps put in a few words by the AI (never messages from people).
    pub ai_alerts: bool,
    /// The free Groq key was offered once (after Google was connected).
    pub ai_groq_asked: bool,
    /// Chats older than this many days are deleted (0: keep the newest 60, whatever their age).
    pub ai_keep_days: i32,
    #[serde(skip_serializing_if = "crate::profiles::Profiles::implicit")]
    pub profiles: crate::profiles::Profiles,
}

// Home is implicit in the original 241-field preferences format.
fn default_salat_clock(style: &str) -> bool { style == "mosque" }
fn default_notch_open(v: &f64) -> bool { *v == 0.35 }
fn default_notch_close(v: &f64) -> bool { *v == 0.25 }
fn is_home(page: &usize) -> bool { *page == 0 }

impl Default for Settings {
    fn default() -> Self {
        Settings {
            profiles: Default::default(),
            minimal_when_idle: true,
            eco_on_battery: false,
            notch_open_seconds: 0.35,
            notch_close_seconds: 0.25,
            audio_fx: AudioFx::default(),
            page_order: Vec::new(),
            last_page: 0,
            pinned_pages: None,
            show_all_page_icons: false,
            page_slide: true,
            notch_size: "standard".into(),
            body_opacity: 100,
            closed_style: String::new(),
            notch_width: 0.0,
            notch_height: 0.0,
            edge_gap: 7.0,
            line_length: 118.0,
            line_thickness: 6.0,
            display_target: String::new(),
            pos_x: 0.0,
            line_gap: 0.0,
            line_progress: true,
            panel_size: "standard".into(),
            notch_font: String::new(),
            text_sharpness: "standard".into(),
            music_view: "lyrics".into(),
            music_size: "m".into(),
            music_cover_bg: true,
            music_bg_blur: 65,
            music_bg_clear: 58,
            lyrics_online: true,
            music_remaining: true,
            music_seek_step: 5,
            closed_parts: Vec::new(),
            hide_idle_info: false,
            hide_closed_face: false,
            idle_icon_size: 17,
            idle_text_size: 12,
            idle_rotate_seconds: 5,
            hide_idle_timer: false,
            hide_media_info: false,
            closed_part_order: Vec::new(),
            hide_from_capture: false,
            script_notices: true,
            terminal_folder: String::new(),
            terminal_history: Vec::new(),
            notification_alerts: true,
            alert_sound: "soft".into(),
            alert_volume: 100,
            device_hub: true,
            search_page_ai: false,
            search_page_notes: false,
            face_hello_day: String::new(),
            chats_cleared: BTreeMap::new(),
            calm_alerts: true,
            check_updates: true,
            update_notified: String::new(),
            phone_on: true,
            phone_folder: String::new(),
            phone_open: "nothing".into(),
            phone_copy_text: true,
            phone_open_links: false,
            phone_show_address: false,
            show_battery_tile: true,
            show_wifi_name: false,
            phone_notify: true,
            phone_stop_after: 15,
            phone_keep_code: false,
            phone_token: String::new(),
            phone_port: 48654,
            toolbox_save_to: "beside".into(),
            toolbox_folder: String::new(),
            toolbox_then: "nothing".into(),
            toolbox_copy_text: true,
            toolbox_picture_quality: "balanced".into(),
            toolbox_video_quality: "balanced".into(),
            toolbox_gif_seconds: 10,
            toolbox_gif_fps: 15,
            toolbox_gif_width: 480,
            toolbox_offer_copied: true,
            toolbox_show_recent: true,
            toolbox_keep: true,
            toolbox_recent: Vec::new(),
            toolbox_in_drop: true,
            alert_same: false,
            alert_seconds: 3.0,
            face_hints: true,
            quiet_apps: Vec::new(),
            clipboard_alerts: true,
            clip_history_on: true,
            clip_keep_texts: 40,
            notif_keep_days: 14,
            snooze_hours: 3,
            system_alerts: true,
            app_launch_alerts: true,
            show_media_activity: true,
            animated_visualizer: true,
            music_wave: "ribbon".into(),
            island_style: "classic".into(),
            hover_to_open: true,
            hide_in_fullscreen: true,
            game_stats: true,
            gaming_history: true,
            gaming_reports: true,
            slim_over_windows: true,
            // Signing in and automatic recovery are separate, opt-in choices.
            start_with_windows: false,
            keep_running: false,
            shelf_drop: true,
            locked: false,
            neon: false,
            legacy_neon: false,
            theme: "original".into(),
            particles: Particles::default(),
            mono_particles: Particles::mono(),
            neon_particles: Particles::neon(),
            salat_clock: "mosque".into(),
            settings_look: "notch".into(),
            hover_hints: true,
            dl_folder: String::new(),
            dl_kind: "auto".into(),
            dl_page: "pdf".into(),
            dl_large_images: true,
            dl_quality: "best".into(),
            dl_audio: "mp3".into(),
            dl_at_once: 2,
            dl_notify: true,
            dl_then: "nothing".into(),
            dl_playlist: false,
            timer_focus_min: 25,
            timer_break_min: 5,
            timer_long_break_min: 15,
            timer_rounds: 4,
            timer_auto_next: "off".into(),
            temp_unit: "c".into(),
            hardware_order: Vec::new(),
            hardware_pins: Vec::new(),
            hardware_apps_top: false,
            wind_unit: "auto".into(),
            windows_incidents: true,
            strain_warnings: true,
            strain_cpu: true,
            strain_gpu: true,
            strain_ram: true,
            strain_gpu_temp: true,
            strain_cpu_temp: false,
            strain_cpu_line: 90.0,
            strain_gpu_line: 95.0,
            strain_ram_line: 90.0,
            strain_gpu_temp_line: 85.0,
            strain_cpu_temp_line: 90.0,
            fps_cpu: false,
            fps_gpu: false,
            fps_cpu_temp: false,
            fps_gpu_temp: false,
            fps_cpu_color: None,
            fps_gpu_color: None,
            fps_ram: false,
            fps_ping: false,
            fps_color: None,
            fps_cpu_temp_color: None,
            fps_gpu_temp_color: None,
            fps_ram_color: None,
            fps_ping_color: None,
            fps_scale: 1.0,
            color_accent: None,
            color_glow: None,
            color_edge: None,
            color_clock: None,
            color_panel: None,
            color_pills: None,
            language: "en".into(),
            hidden_pages: vec![AUDIO_PAGE_ID],
            welcomed: false,
            smart_battery_drain: true,
            smart_charge_reminder: true,
            smart_connection: true,
            smart_downloads: true,
            smart_breaks: true,
            break_minutes: 90,
            meeting_mode: false,
            companion: true,
            companion_in_calls: true,
            notch_face: true,
            face_companion: true,
            companion_like: 0,
            face_outfit: "auto".into(),
            face_personality: "companion".into(),
            face_expression: Self::FACE_EXPRESSION,
            face_frequency: Self::FACE_FREQUENCY,
            face_movement: Self::FACE_MOVEMENT,
            compact_when_resting: true,
            island_look: true,
            typing_sounds: true,
            tuck_pills: true,
            face_sounds: true,
            ui_sounds: true,
            sound_kit: "theme".into(),
            face_voice: "look".into(),
            ui_volume: 100,
            motion_volume: 100,
            face_volume: 100,
            typing_volume: 100,
            sounds_off: Vec::new(),
            sound_pitch: Default::default(),
            face_tips: true,
            face_tips_seen: Vec::new(),
            fps_hidden_tips: Vec::new(),
            companion_size: 1.0,
            last_downloads_nag: None,
            calls_open_on_call: true,
            call_shortcuts: true,
            call_buttons: true,
            call_pause_music: false,
            call_quiet_others: false,
            call_quiet_level: 25,
            call_focus: false,
            muted_talk_warning: true,
            presenter_hides_icons: true,
            call_history: true,
            call_replies: vec!["Be right back".into(), "Can you hear me?".into(), "One sec, I'm muted".into(), "I'll call you back".into(), "Sharing my screen now".into()],
            recent_hidden: Vec::new(),
            search_hotkey: "alt-space".into(),
            desks_hotkeys: false,
            page_hotkeys: BTreeMap::new(),
            search_type_to_open: true,
            search_button: true,
            search_frequent: true,
            search_recent: true,
            search_try: true,
            search_hidden_apps: Vec::new(),
            search_whole_pc: true,
            search_inside_files: true,
            search_windows: true,
            search_clipboard: true,
            search_commands: true,
            search_learn: true,
            search_engine: "google".into(),
            search_assistant: "chatgpt".into(),
            ai_day_budget: 0.0,
            ai_month_budget: 0.0,
            ai_day_alert: String::new(),
            ai_month_alert: String::new(),
            ai_chat: true,
            work_recent_hidden: false,
            work_paused: false,
            ai_model: "openrouter/free".into(),
            ai_tools: true,
            ai_web: true,
            ai_history: true,
            ai_continue: true,
            ai_style: "brief".into(),
            ai_personality: "companion".into(),
            ai_expression: 100,
            ai_face_sounds: true,
            ai_creativity: "balanced".into(),
            ai_instructions: String::new(),
            ai_chat_extra: 0.0,
            ai_pop_bounds: String::new(),
            ai_pop_topmost: true,
            ai_confirm: true,
            ai_ask: "risky".into(),
            ai_voice: true,
            ai_voice_engine: "auto".into(),
            ai_voice_model: "fast".into(),
            ai_voice_double_check: true,
            ai_voice_auto_moved: false,
            ai_voice_last_lang: String::new(),
            ai_voice_language: "en-US".into(),
            ai_voice_lang_moved: false,
            ai_voice_send: false,
            ai_voice_send_moved: false,
            ai_speak: "voice".into(),
            ai_voice_id: String::new(),
            ai_voice_rate: 1.0,
            ai_image_model: String::new(),
            ai_search_engine: "google".into(),
            ai_provider: "gemini".into(),
            ai_gemini_model: "openrouter/free".into(),
            ai_memory: true,
            ai_alerts: true,
            ai_groq_asked: false,
            ai_keep_days: 0,
        }
    }
}

fn default_idle_icon_size(v: &i32) -> bool { *v == 17 }
fn default_idle_text_size(v: &i32) -> bool { *v == 12 }
fn default_idle_rotate_seconds(v: &i32) -> bool { *v == 5 }
fn default_personality(value: &str) -> bool { value == "companion" }
fn default_face_expression(v: &i32) -> bool { *v == Settings::FACE_EXPRESSION }
fn default_face_frequency(v: &i32) -> bool { *v == Settings::FACE_FREQUENCY }
fn default_face_movement(v: &i32) -> bool { *v == Settings::FACE_MOVEMENT }
fn default_chat_sounds(value: &bool) -> bool { *value }
fn default_alert_volume(v: &i32) -> bool { *v == 100 }

impl Settings {
    pub const FACE_EXPRESSION: i32 = 85;
    pub const FACE_FREQUENCY: i32 = 55;
    pub const FACE_MOVEMENT: i32 = 70;

    pub fn idle_info(&self) -> bool {
        !self.hide_idle_info && self.closed_style != "line" && self.closed_parts.iter().any(|key|
            matches!(key.as_str(), "clock" | "date" | "battery" | "weather" | "cpu" | "devices" | "ram" | "volume" | "mic" | "focus" | "uptime" | "weekday" | "battery_time" | "watts" | "saver" | "bluetooth"))
    }
    pub fn idle_part(&self, key: &str) -> bool {
        !self.hide_idle_info && self.closed_style != "line" && self.closed_parts.iter().any(|k| k == key)
    }
    pub fn closed_face(&self) -> bool {
        self.notch_face && (self.closed_style == "line" || !self.hide_closed_face)
    }
    pub fn shared_alert_seconds(&self) -> f64 {
        if !self.alert_seconds.is_finite() { return 3.; }
        (self.alert_seconds.clamp(0.1, 5.) * 10.).round() / 10.
    }

    pub fn alert_duration(&self, automatic: f64) -> f64 {
        if self.alert_same { self.shared_alert_seconds() } else { automatic }
    }

    /// Reads settings.json; damaged or missing, settings.bak.json; neither, the defaults. A damaged settings.json is
    /// copied to settings.damaged.json first. Settings saved by older versions come back in today's words.
    pub fn load() -> Settings {
        let mut settings = load_from(crate::paths::data_dir());
        crate::profiles::initialize(&mut settings);
        settings
    }

    /// Saves in the background (the screen never waits for the disk): what's saved is a copy made right now, and an
    /// older copy never lands after a newer one. Many saves in a row cost one write of the newest.
    pub fn save(&self) {
        self.enqueue_save(None);
    }

    /// Manual Save uses the same ordered writer as autosave. The window can
    /// report the actual result without waiting for filesystem or antivirus I/O.
    pub fn save_tracked(&self) -> std::sync::mpsc::Receiver<bool> {
        let (send, done) = std::sync::mpsc::channel();
        self.enqueue_save(Some(send));
        done
    }

    fn enqueue_save(&self, receipt: Option<std::sync::mpsc::Sender<bool>>) {
        // Clone only the live options here. Profile snapshots are shared and
        // the writer serializes only the newest queued copy.
        let job = (Box::new(self.clone()), next_stamp());
        let mut queue = lock(&QUEUE);
        if queue.next.as_ref().is_none_or(|waiting| waiting.1 < job.1) {
            queue.next = Some(job);
        }
        // Coalescing an autosave must not lose the manual save confirmation.
        if let Some(tx) = receipt { queue.receipts.push(tx); }
        if !queue.writing {
            queue.writing = std::thread::Builder::new().name("settings".into()).spawn(write_waiting).is_ok();
            if !queue.writing {
                // (no thread to be had: on this one)
                drop(queue);
                write_waiting();
            }
        }
    }

    /// Saves now, on this thread (Pixo closing, Windows shutting down). `false`: the file is as it was.
    pub fn save_now(&self) -> bool {
        self.snapshot().is_some_and(|(json, stamp)| commit(&json, stamp))
    }

    /// Writes these settings now and keeps them: nothing else saved this session lands over them (a reset, just
    /// before Pixo restarts: the old preferences it still holds must not come back on its way out).
    pub fn save_and_seal(&self) -> bool {
        let saved = self.save_now();
        lock(&DISK).sealed = true;
        saved
    }

    fn snapshot(&self) -> Option<(String, u64)> {
        let json = serde_json::to_string_pretty(self).ok()?;
        Some((json, next_stamp()))
    }
}

// ───────────────────────────── reading ─────────────────────────────

fn load_from(dir: &Path) -> Settings {
    let file = dir.join(FILE);
    if let Some(main) = try_read(&file) {
        return main;
    }
    let backup = try_read(&dir.join(BACKUP));
    if file.exists() {
        let _ = fs::copy(&file, dir.join(DAMAGED));
        crate::log::write(if backup.is_some() { "settings.json couldn't be read: using its backup (the damaged one is kept as settings.damaged.json)" } else { "settings.json couldn't be read and has no good backup: starting from the defaults (it is kept as settings.damaged.json)" });
    }
    backup.unwrap_or_default()
}

fn try_read(path: &Path) -> Option<Settings> {
    for attempt in 0..4 {
        match fs::read(path) {
            Ok(bytes) => return parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            // another app (antivirus, a sync tool) has it this moment
            Err(_) if attempt < 3 => std::thread::sleep(std::time::Duration::from_millis(150)),
            Err(_) => {}
        }
    }
    None
}

fn parse(bytes: &[u8]) -> Option<Settings> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    // (a null where a value is expected: that setting's default, not the whole file thrown away)
    json.as_object_mut()?.retain(|_, value| !value.is_null());
    let predates_audio = json.get("AudioFx").is_none();
    let profiles = json.as_object_mut()?.remove("Profiles");
    let mut settings: Settings = serde_json::from_value(json).ok()?;
    if predates_audio && !settings.hidden_pages.contains(&AUDIO_PAGE_ID) {
        settings.hidden_pages.push(AUDIO_PAGE_ID);
    }
    let mut settings = upgrade(settings);
    if let Some(data) = profiles {
        crate::profiles::load_gallery(&mut settings, data);
    }
    Some(settings)
}

/// Settings saved by older versions, in today's words (the neon theme had another name before 1.8.1).
fn upgrade(mut s: Settings) -> Settings {
    if !matches!(s.face_personality.as_str(), "calm" | "companion" | "playful" | "cyber") {
        s.face_personality = "companion".into();
    }
    s.face_expression = s.face_expression.clamp(0, 100);
    s.face_frequency = s.face_frequency.clamp(0, 100);
    s.face_movement = s.face_movement.clamp(0, 100);
    if std::mem::take(&mut s.legacy_neon) {
        s.neon = true;
    }
    if s.theme.eq_ignore_ascii_case("cyberpunk") {
        s.theme = "neon".into();
    }
    s
}

// ───────────────────────────── writing ─────────────────────────────

static STAMP: AtomicU64 = AtomicU64::new(0);

fn next_stamp() -> u64 {
    STAMP.fetch_add(1, Ordering::Relaxed) + 1
}

/// The newest copy waiting for the writer thread, and whether that thread is at work.
struct Queue {
    next: Option<(Box<Settings>, u64)>,
    receipts: Vec<std::sync::mpsc::Sender<bool>>,
    writing: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { next: None, receipts: Vec::new(), writing: false });

/// What's on the disk: the stamp of the last copy written, and whether it's sealed.
struct Disk {
    written: u64,
    sealed: bool,
}

static DISK: Mutex<Disk> = Mutex::new(Disk { written: 0, sealed: false });

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_waiting() {
    loop {
        let (job, receipts) = {
            let mut queue = lock(&QUEUE);
            let job = queue.next.take();
            queue.writing = job.is_some();
            (job, std::mem::take(&mut queue.receipts))
        };
        let Some((settings, stamp)) = job else { return };
        let saved = serde_json::to_string_pretty(&settings).is_ok_and(|json| commit(&json, stamp));
        for tx in receipts { let _ = tx.send(saved); }
    }
}

fn commit(json: &str, stamp: u64) -> bool {
    let mut disk = lock(&DISK);
    if disk.sealed || stamp <= disk.written {
        return false; // sealed (a reset), or a newer copy is already on the disk
    }
    disk.written = stamp;
    write_to(crate::paths::data_dir(), json)
}

/// Written to a temp file first, then swapped in, the previous good file becoming the backup: at every moment
/// either the old or the new settings are whole on disk. A damaged settings.json never becomes the backup.
fn write_to(dir: &Path, json: &str) -> bool {
    crate::store::write_atomic(&dir.join(FILE), json.as_bytes(), &dir.join(BACKUP), |current| try_read(current).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn audio_is_opt_in_and_stays_enabled_after_restart() {
        assert!(Settings::default().hidden_pages.contains(&AUDIO_PAGE_ID));
        let mut s = parse(br#"{"HiddenPages":[4]}"#).unwrap();
        assert_eq!(s.hidden_pages, [4, AUDIO_PAGE_ID]);
        s.hidden_pages.retain(|id| *id != AUDIO_PAGE_ID);
        assert_eq!(parse(&serde_json::to_vec(&s).unwrap()).unwrap().hidden_pages, [4]);
    }

    /// Every property of Pixo 2's Settings.cs, in its order.
    const CSHARP_NAMES: &str = "MinimalWhenIdle EcoOnBattery PageOrder PinnedPages ShowAllPageIcons PageSlide NotchSize BodyOpacity ClosedStyle NotchWidth NotchHeight EdgeGap LineLength LineThickness DisplayTarget PosX LineGap LineProgress PanelSize NotchFont TextSharpness MusicView MusicSize MusicCoverBg MusicBgBlur MusicBgClear LyricsOnline MusicRemaining MusicSeekStep ClosedParts ClosedPartOrder HideFromCapture ScriptNotices TerminalFolder TerminalHistory NotificationAlerts AlertSound DeviceHub SearchPageAi SearchPageNotes FaceHelloDay ChatsCleared CalmAlerts CheckUpdates UpdateNotified PhoneOn PhoneFolder PhoneOpen PhoneCopyText PhoneOpenLinks PhoneShowAddress ShowBatteryTile ShowWifiName PhoneNotify PhoneStopAfter PhoneKeepCode PhoneToken PhonePort ToolboxSaveTo ToolboxFolder ToolboxThen ToolboxCopyText ToolboxPictureQuality ToolboxVideoQuality ToolboxGifSeconds ToolboxGifFps ToolboxGifWidth ToolboxOfferCopied ToolboxShowRecent ToolboxKeep ToolboxRecent ToolboxInDrop AlertSame AlertSeconds FaceHints QuietApps ClipboardAlerts ClipHistoryOn ClipKeepTexts NotifKeepDays SnoozeHours SystemAlerts AppLaunchAlerts ShowMediaActivity AnimatedVisualizer MusicWave IslandStyle HoverToOpen HideInFullscreen GameStats SlimOverWindows StartWithWindows KeepRunning ShelfDrop Locked Neon Theme SettingsLook HoverHints DlFolder DlKind DlPage DlLargeImages DlQuality DlAudio DlAtOnce DlNotify DlThen DlPlaylist TimerFocusMin TimerBreakMin TimerLongBreakMin TimerRounds TimerAutoNext TempUnit WindUnit StrainWarnings StrainCpu StrainGpu StrainRam StrainGpuTemp StrainCpuTemp StrainCpuLine StrainGpuLine StrainRamLine StrainGpuTempLine StrainCpuTempLine FpsCpu FpsGpu FpsCpuTemp FpsGpuTemp FpsCpuColor FpsGpuColor FpsScale ColorAccent ColorGlow ColorEdge ColorClock ColorPanel ColorPills Language HiddenPages Welcomed SmartBatteryDrain SmartChargeReminder SmartConnection SmartDownloads SmartBreaks BreakMinutes MeetingMode Companion CompanionInCalls NotchFace FaceCompanion CompanionLike FaceOutfit CompactWhenResting IslandLook TypingSounds TuckPills FaceSounds UiSounds SoundKit FaceVoice UiVolume FaceVolume TypingVolume SoundsOff FaceTips FaceTipsSeen FpsHiddenTips CompanionSize LastDownloadsNag CallsOpenOnCall CallShortcuts CallButtons CallPauseMusic CallQuietOthers CallQuietLevel CallFocus MutedTalkWarning PresenterHidesIcons CallHistory CallReplies RecentHidden SearchHotkey SearchTypeToOpen SearchButton SearchFrequent SearchRecent SearchTry SearchHiddenApps SearchWholePc SearchInsideFiles SearchWindows SearchClipboard SearchCommands SearchLearn SearchEngine SearchAssistant AiDayBudget AiMonthBudget AiDayAlert AiMonthAlert AiChat WorkRecentHidden WorkPaused AiModel AiTools AiWeb AiHistory AiContinue AiStyle AiCreativity AiInstructions AiChatExtra AiPopBounds AiPopTopmost AiConfirm AiAsk AiVoice AiVoiceEngine AiVoiceModel AiVoiceDoubleCheck AiVoiceAutoMoved AiVoiceLastLang AiVoiceLanguage AiVoiceLangMoved AiVoiceSend AiVoiceSendMoved AiSpeak AiVoiceId AiVoiceRate AiImageModel AiSearchEngine AiProvider AiGeminiModel AiMemory AiAlerts AiGroqAsked AiKeepDays";

    /// A settings.json the way Pixo 2 writes it (System.Text.Json, indented), cut down to a few of each kind.
    const PIXO2: &str = r##"{
  "MinimalWhenIdle": false,
  "PageOrder": [
    3,
    1,
    2
  ],
  "PinnedPages": [],
  "NotchSize": "large",
  "EdgeGap": 9.5,
  "LineLength": 120,
  "PosX": -0.25,
  "ClosedParts": [
    "clock",
    "battery"
  ],
  "ChatsCleared": {
    "whatsapp|Sam": "2026-11-22T17:47:00.1234567Z",
    "teams|Lina": "2026-10-01T09:00:00+01:00"
  },
  "AlertSeconds": 4.5,
  "Cyberpunk": true,
  "Theme": "CyberPunk",
  "FpsCpuColor": "#FF8800",
  "FpsGpuColor": null,
  "ColorAccent": null,
  "Language": "fr",
  "HiddenPages": [
    4
  ],
  "LastDownloadsNag": "2026-11-20T08:15:30.5+01:00",
  "CallReplies": [
    "brb"
  ],
  "AiDayBudget": 1.5,
  "AiMonthBudget": 20,
  "AiModel": "google/gemini-flash",
  "AiVoiceRate": 1.25,
  "ARemovedSetting": {
    "Nested": [
      1,
      2
    ]
  }
}"##;

    fn write_settings(dir: &Path, text: &str) {
        fs::write(dir.join(FILE), text).unwrap();
    }

    #[test]
    fn reads_a_pixo2_file() {
        let s = parse(PIXO2.as_bytes()).expect("parses");
        assert!(!s.minimal_when_idle && !s.eco_on_battery && s.page_slide);
        assert_eq!((s.page_order.as_slice(), s.pinned_pages.as_deref(), s.notch_size.as_str()), (&[3, 1, 2][..], Some(&[][..]), "large"));
        assert_eq!((s.edge_gap, s.line_length, s.pos_x, s.alert_seconds), (9.5, 120.0, -0.25, 4.5));
        assert_eq!(s.closed_parts, ["clock", "battery"]);
        assert_eq!(s.chats_cleared.get("whatsapp|Sam").and_then(|t| crate::time::parse_iso(t)), Some(1_795_369_620));
        assert_eq!(s.chats_cleared.len(), 2);
        assert!(s.neon && !s.legacy_neon, "the old name of the neon switch");
        assert_eq!(s.theme, "neon", "the old name of the neon theme");
        assert_eq!((s.fps_cpu_color.as_deref(), s.fps_gpu_color.as_deref(), s.color_accent.as_deref()), (Some("#FF8800"), None, None));
        assert_eq!((s.language.as_str(), s.hidden_pages.as_slice(), s.call_replies.len()), ("fr", &[4, AUDIO_PAGE_ID][..], 1));
        assert_eq!(s.last_downloads_nag.as_deref().and_then(crate::time::parse_iso), Some(1_795_158_930));
        assert_eq!((s.ai_day_budget, s.ai_month_budget, s.ai_model.as_str(), s.ai_voice_rate), (1.5, 20.0, "google/gemini-flash", 1.25));
        // what the file doesn't say is the default
        assert_eq!((s.phone_port, s.alert_sound.as_str(), s.ai_provider.as_str(), s.timer_focus_min), (48654, "soft", "gemini", 25));

        // and back: the same names, the same values, the old switch and the unknown setting gone
        let text = serde_json::to_string_pretty(&s).unwrap();
        assert_eq!(parse(text.as_bytes()), Some(s));
        let out: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(out["PosX"], json!(-0.25));
        assert_eq!(out["ChatsCleared"]["teams|Lina"], json!("2026-10-01T09:00:00+01:00"));
        assert_eq!((&out["PinnedPages"], &out["FpsGpuColor"], &out["Neon"], &out["Theme"]), (&json!([]), &Value::Null, &json!(true), &json!("neon")));
        assert!(out.get("Cyberpunk").is_none() && out.get("ARemovedSetting").is_none() && out.get("LegacyNeon").is_none());
    }

    #[test]
    fn remembers_a_selected_page_without_changing_legacy_home_files() {
        let mut s = Settings::default();
        s.last_page = 7;
        let saved = serde_json::to_value(&s).unwrap();
        assert_eq!(saved["LastPage"], 7);
        assert_eq!(serde_json::from_value::<Settings>(saved).unwrap().last_page, 7);
        s.last_page = 0;
        let home = serde_json::to_value(&s).unwrap();
        assert!(home.get("LastPage").is_none());
        assert_eq!(serde_json::from_value::<Settings>(home).unwrap().last_page, 0);
    }

    #[test]
    fn has_every_setting_under_its_name() {
        let out = serde_json::to_value(Settings::default()).unwrap();
        let mut ours: Vec<&str> = out.as_object().unwrap().keys().map(String::as_str).collect();
        // Pixo 3's own settings, which Pixo 2 never had
        ours.retain(|k| !["WindowsIncidents", "DesksHotkeys", "AudioFx", "MotionVolume", "GamingHistory", "GamingReports"].contains(k));
        ours.sort();
        let mut theirs: Vec<&str> = CSHARP_NAMES.split(' ').collect();
        assert_eq!(theirs.len(), 241);
        theirs.sort();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn gaming_preferences_migrate_and_round_trip_independently() {
        let mut s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.gaming_history && s.gaming_reports);
        s.gaming_history = false;
        s.gaming_reports = false;
        let restored: Settings = serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap();
        assert!(!restored.gaming_history && !restored.gaming_reports);
    }

    #[test]
    fn sound_choices_round_trip_and_legacy_motion_uses_full_interface_level() {
        let mut s = parse(PIXO2.as_bytes()).unwrap();
        assert_eq!(s.motion_volume, 100);
        s.motion_volume = 37;
        s.face_voice = "pip".into();
        s.sound_kit = "ripple".into();
        let bytes = serde_json::to_vec(&s).unwrap();
        let loaded = parse(&bytes).unwrap();
        assert_eq!(loaded.motion_volume, 37);
        assert_eq!(loaded.face_voice, "pip");
        assert_eq!(loaded.sound_kit, "ripple");
    }

    #[test]
    fn idle_preferences_round_trip_without_overwriting_old_choices() {
        let mut s = parse(PIXO2.as_bytes()).unwrap();
        assert_eq!(s.closed_parts, ["clock", "battery"]);
        assert_eq!((s.idle_icon_size, s.idle_text_size, s.idle_rotate_seconds), (17,12,5));
        s.hide_closed_face = true;
        s.hide_idle_info = true;
        s.hide_idle_timer = true;
        s.hide_media_info = true;
        s.idle_icon_size = 22;
        s.idle_text_size = 14;
        s.idle_rotate_seconds = 9;
        assert_eq!(parse(&serde_json::to_vec(&s).unwrap()).unwrap(), s);
    }

    #[test]
    fn notch_face_settings_preserve_old_profiles_and_round_trip() {
        let mut s = parse(PIXO2.as_bytes()).unwrap();
        assert_eq!(s.face_personality, "companion");
        assert_eq!((s.face_expression, s.face_frequency, s.face_movement), (85, 55, 70));
        for personality in ["calm", "playful", "cyber", "companion"] {
            s.face_personality = personality.into();
            s.face_expression = 86;
            s.face_frequency = 0;
            s.face_movement = 100;
            assert_eq!(parse(&serde_json::to_vec(&s).unwrap()).unwrap(), s);
        }
        let repaired = parse(br#"{"FacePersonality":"none","FaceExpression":-1,"FaceMovement":101,"FaceFrequency":43,"AiPersonality":"professional"}"#).unwrap();
        assert_eq!(repaired.face_personality, "companion");
        assert_eq!((repaired.face_expression, repaired.face_frequency, repaired.face_movement), (0,43,100));
        assert_eq!(repaired.ai_personality, "professional");
    }

    #[test]
    fn companion_options_preserve_old_profiles_and_round_trip() {
        let mut s = parse(PIXO2.as_bytes()).unwrap();
        assert_eq!((s.ai_personality.as_str(), s.ai_expression, s.ai_face_sounds), ("companion", 100, true));
        s.ai_personality = "professional".into();
        s.ai_expression = 35;
        s.ai_face_sounds = false;
        assert_eq!(parse(&serde_json::to_vec(&s).unwrap()).unwrap(), s);
    }

    #[test]
    fn page_shortcuts_survive_restart_and_remain_optional() {
        let mut s = parse(PIXO2.as_bytes()).unwrap();
        assert!(s.page_hotkeys.is_empty());
        assert!(serde_json::to_value(&s).unwrap().get("PageHotkeys").is_none());
        s.page_hotkeys.insert(13, "Ctrl + Alt + M".into());
        s.page_hotkeys.insert(0, "Alt + Shift + F2".into());
        assert_eq!(parse(&serde_json::to_vec(&s).unwrap()).unwrap(), s);
    }

    #[test]
    fn desk_hotkeys_are_opt_in_and_survive_restart() {
        let mut settings: Settings = serde_json::from_str(PIXO2).unwrap();
        assert!(!settings.desks_hotkeys);
        settings.desks_hotkeys = true;
        let saved = serde_json::to_string(&settings).unwrap();
        assert!(serde_json::from_str::<Settings>(&saved).unwrap().desks_hotkeys);
    }

    #[test]
    fn presentation_preferences_round_trip() {
        let mut s = Settings::default();
        s.notch_open_seconds = 0.1;
        s.notch_close_seconds = 2.;
        s.notch_font = "Candara".into();
        s.salat_clock = "mosaic".into();
        s.particles.shape = "Petals".into();
        s.particles.colors = "Orchid".into();
        s.particles.speed = 70;
        s.particles.density = 120;
        s.particles.enabled = false;
        s.mono_particles.enabled = true;
        s.mono_particles.density = 35;
        s.neon_particles.rain = false;
        s.neon_particles.lighting = "Orbit".into();
        s.particles.spin = -47;
        s.particles.horizontal = -29;
        s.particles.vertical = 0;
        s.particles.depth = 92;
        s.fps_ram = true;
        s.fps_ping = true;
        s.fps_color = Some("#FFE36B".into());
        s.fps_ram_color = Some("#78DEFF".into());
        s.fps_ping_color = Some("#FF8DBA".into());
        s.fps_cpu_temp_color = Some("#CA91FF".into());
        s.fps_gpu_temp_color = Some("#61EBB2".into());
        let json = serde_json::to_vec(&s).unwrap();
        assert_eq!(serde_json::from_slice::<Settings>(&json).unwrap(), s);
    }

    #[test]
    fn alert_controls_round_trip_and_keep_legacy_audio_gain() {
        let mut s = parse(PIXO2.as_bytes()).unwrap();
        assert_eq!(s.alert_volume, 100);
        s.alert_same = false;
        assert_eq!(s.alert_duration(10.), 10.);
        s.alert_same = true;
        s.alert_volume = 0;
        for tick in 1..=50 {
            s.alert_seconds = tick as f64 / 10.;
            let restored = parse(&serde_json::to_vec(&s).unwrap()).unwrap();
            assert_eq!(restored.alert_volume, 0);
            assert_eq!(restored.alert_duration(10.), s.alert_seconds);
        }
        for (input, expected) in [(0., 0.1), (0.27, 0.3), (13., 5.), (f64::NAN, 3.)] {
            s.alert_seconds = input;
            assert_eq!(s.alert_duration(4.), expected);
        }
    }

    #[test]
    fn tuned_sounds_round_trip_without_changing_legacy_defaults() {
        let mut s = Settings::default();
        s.sound_pitch.insert("Pick".into(), -4);
        let saved = serde_json::to_value(&s).unwrap();
        assert_eq!(saved["SoundPitch"]["Pick"], -4);
        assert_eq!(serde_json::from_value::<Settings>(saved).unwrap().sound_pitch, s.sound_pitch);
    }

    #[test]
    fn animation_defaults_preserve_saved_choices() {
        let dir = crate::test_dir("motion-defaults");
        let defaults = |fresh: Settings| {
            assert!(fresh.page_slide && !fresh.eco_on_battery && fresh.animated_visualizer);
            assert_eq!(fresh.island_style, "classic");
            assert_eq!(fresh.theme, "original");
            assert!(fresh.notch_face && fresh.face_companion && fresh.face_sounds && fresh.ui_sounds);
            assert!(fresh.typing_sounds && fresh.face_movement > 0 && fresh.sounds_off.is_empty());
        };
        defaults(load_from(&dir));
        for old in [r#"{}"#, r#"{"Welcomed":true}"#, r#"{"PageSlide":null}"#] {
            fs::write(dir.join(FILE), old).unwrap();
            defaults(load_from(&dir));
        }
        fs::remove_dir_all(&dir).unwrap();

        let saved = parse(br#"{"PageSlide":false,"EcoOnBattery":true,"IslandStyle":"mercury","AnimatedVisualizer":false,"Theme":"mono","FaceSounds":false,"NotchFace":false}"#).unwrap();
        assert_eq!(saved.theme, "mono");
        assert!(!saved.face_sounds && !saved.notch_face);
        assert!(!saved.page_slide && saved.eco_on_battery && !saved.animated_visualizer);
        assert_eq!(saved.island_style, "mercury");
        assert_eq!(parse(&serde_json::to_vec(&saved).unwrap()), Some(saved));
    }

    #[test]
    fn default_preferences() {
        let s = Settings::default();
        assert!(!s.start_with_windows && !s.keep_running);
        let previous = parse(br#"{"StartWithWindows":true,"KeepRunning":true}"#).unwrap();
        assert!(previous.start_with_windows && previous.keep_running);
        assert!(s.minimal_when_idle && !s.show_all_page_icons && s.line_progress && s.check_updates);
        assert_eq!((s.pinned_pages.clone(), s.notch_size.as_str(), s.body_opacity, s.closed_style.as_str()), (None, "standard", 100, ""));
        assert_eq!((s.notch_width, s.edge_gap, s.line_length, s.line_thickness, s.pos_x), (0.0, 7.0, 118.0, 6.0, 0.0));
        assert_eq!((s.music_view.as_str(), s.music_size.as_str(), s.music_bg_blur, s.music_bg_clear, s.music_seek_step), ("lyrics", "m", 65, 58, 5));
        assert_eq!((s.alert_sound.as_str(), s.phone_open.as_str(), s.phone_stop_after, s.phone_port, s.phone_keep_code), ("soft", "nothing", 15, 48654, false));
        assert_eq!((s.toolbox_save_to.as_str(), s.toolbox_gif_seconds, s.toolbox_gif_fps, s.toolbox_gif_width), ("beside", 10, 15, 480));
        assert_eq!((s.alert_same, s.alert_seconds, s.clip_keep_texts, s.notif_keep_days, s.snooze_hours), (false, 3.0, 40, 14, 3));
        assert_eq!((s.music_wave.as_str(), s.island_style.as_str(), s.theme.as_str(), s.settings_look.as_str(), s.neon, s.locked), ("ribbon", "classic", "original", "notch", false, false));
        assert_eq!((s.dl_kind.as_str(), s.dl_page.as_str(), s.dl_quality.as_str(), s.dl_audio.as_str(), s.dl_at_once, s.dl_playlist), ("auto", "pdf", "best", "mp3", 2, false));
        assert_eq!((s.timer_focus_min, s.timer_break_min, s.timer_long_break_min, s.timer_rounds, s.timer_auto_next.as_str()), (25, 5, 15, 4, "off"));
        assert_eq!((s.temp_unit.as_str(), s.wind_unit.as_str(), s.strain_cpu_temp, s.strain_gpu_temp), ("c", "auto", false, true));
        assert_eq!((s.strain_cpu_line, s.strain_gpu_line, s.strain_ram_line, s.strain_gpu_temp_line, s.strain_cpu_temp_line, s.fps_scale), (90.0, 95.0, 90.0, 85.0, 90.0, 1.0));
        assert_eq!((s.language.as_str(), s.break_minutes, s.meeting_mode, s.companion_like, s.face_outfit.as_str(), s.companion_size), ("en", 90, false, 0, "auto", 1.0));
        assert_eq!((s.sound_kit.as_str(), s.face_voice.as_str(), s.ui_volume, s.face_volume, s.typing_volume, s.last_downloads_nag.clone()), ("theme", "look", 100, 100, 100, None));
        assert_eq!((s.call_buttons, s.call_pause_music, s.call_quiet_level, s.call_replies.len(), s.call_replies[2].as_str()), (true, false, 25, 5, "One sec, I'm muted"));
        assert_eq!((s.search_hotkey.as_str(), s.search_engine.as_str(), s.search_assistant.as_str(), s.ai_day_budget, s.ai_chat), ("alt-space", "google", "chatgpt", 0.0, true));
        assert_eq!((s.ai_model.as_str(), s.ai_style.as_str(), s.ai_creativity.as_str(), s.ai_ask.as_str(), s.ai_pop_topmost), ("openrouter/free", "brief", "balanced", "risky", true));
        assert_eq!((s.ai_voice_engine.as_str(), s.ai_voice_model.as_str(), s.ai_voice_language.as_str(), s.ai_voice_send, s.ai_speak.as_str(), s.ai_voice_rate), ("auto", "fast", "en-US", false, "voice", 1.0));
        assert_eq!((s.ai_search_engine.as_str(), s.ai_provider.as_str(), s.ai_gemini_model.as_str(), s.ai_memory, s.ai_groq_asked, s.ai_keep_days), ("google", "gemini", "openrouter/free", true, false, 0));
    }

    #[test]
    fn forgives_what_it_can_and_refuses_the_rest() {
        assert_eq!(parse(b"{}"), Some(Settings::default()));
        assert_eq!(parse("\u{FEFF}{ \"Theme\": null, \"EdgeGap\": null }".as_bytes()), Some(Settings::default()), "null: the default");
        assert_eq!(parse(br#"{"Theme":"a","Theme":"liquid"}"#).map(|s| s.theme), Some("liquid".to_string()), "said twice: the last one");
        assert_eq!(parse(br#"{"theme":"liquid"}"#).map(|s| s.theme), Some(Settings::default().theme), "names are case-sensitive, as in C#");
        for bad in [&b""[..], b"   ", b"null", b"[]", b"{\"Theme\": \"neo", b"\0\0\0\0", br#"{"BodyOpacity":"100"}"#, br#"{"BodyOpacity":99.5}"#, br#"{"PageOrder":[1,"2"]}"#] {
            assert_eq!(parse(bad), None, "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn a_damaged_file_never_wipes_the_settings() {
        let dir = crate::test_dir("settings-damaged");
        assert_eq!(load_from(&dir), Settings::default());
        assert!(!dir.join(DAMAGED).exists());

        let first = Settings { theme: "liquid".into(), body_opacity: 80, ..Default::default() };
        let second = Settings { theme: "coffee".into(), ..first.clone() };
        assert!(write_to(&dir, &serde_json::to_string_pretty(&first).unwrap()));
        assert!(!dir.join(BACKUP).exists());
        assert!(write_to(&dir, &serde_json::to_string_pretty(&second).unwrap()));
        assert_eq!(load_from(&dir), second);
        assert_eq!(try_read(&dir.join(BACKUP)), Some(first.clone()));
        assert!(!dir.join("settings.json.tmp").exists());

        // cut short by a power cut: the backup answers, the damaged file is kept aside
        write_settings(&dir, "{\n  \"Theme\": \"cof");
        assert_eq!(load_from(&dir), first);
        assert_eq!(fs::read_to_string(dir.join(DAMAGED)).unwrap(), "{\n  \"Theme\": \"cof");
        // the next save doesn't push the damaged file over the good backup
        let third = Settings { theme: "abyss".into(), ..first.clone() };
        assert!(write_to(&dir, &serde_json::to_string_pretty(&third).unwrap()));
        assert_eq!((load_from(&dir), try_read(&dir.join(BACKUP))), (third, Some(first)));

        // both gone bad: the defaults, and the damaged file still kept
        write_settings(&dir, "");
        fs::write(dir.join(BACKUP), "nope").unwrap();
        assert_eq!(load_from(&dir), Settings::default());
        assert_eq!(fs::read_to_string(dir.join(DAMAGED)).unwrap(), "");
    }

    #[test]
    fn saves_in_the_data_folder_newest_last_then_seals() {
        // (the only test that uses the real save path: its stamps and its seal are the process's)
        let _ = crate::test_dir("settings-save");
        let mut s = Settings { language: "ar".into(), ..Default::default() };
        assert!(s.save_now());
        assert_eq!(Settings::load().language, "ar");
        let text = fs::read_to_string(crate::paths::data(FILE)).unwrap();
        assert!(text.starts_with("{\n  \"MinimalWhenIdle\": true,\n  \"EcoOnBattery\": false,\n  \"PageOrder\": [],\n  \"PinnedPages\": null,"), "indented, in C#'s order");

        // an older copy never lands after a newer one
        let old = s.snapshot().unwrap();
        s.language = "fr".into();
        assert!(s.save_now());
        assert!(!commit(&old.0, old.1));
        assert_eq!(Settings::load().language, "fr");

        // a burst of background saves: the newest is what's on the disk
        for size in 40..=100 {
            s.body_opacity = size;
            s.save();
        }
        for _ in 0..200 {
            if !lock(&QUEUE).writing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(Settings::load().body_opacity, 100);

        let timeout = std::time::Duration::from_secs(5);
        // Simulate the disk being busy while the user saves again.
        let disk = lock(&DISK);
        let receipts: Vec<_> = (81..=85).map(|v| {
            s.body_opacity = v;
            s.save_tracked()
        }).collect();
        drop(disk);
        for rx in receipts { assert_eq!(rx.recv_timeout(timeout), Ok(true)); }
        assert_eq!(Settings::load().body_opacity, 85);
        s.body_opacity = 91;
        assert_eq!(s.save_tracked().recv_timeout(timeout), Ok(true));
        assert_eq!(Settings::load().body_opacity, 91);

        s.theme = "neon".into();
        assert!(s.save_and_seal());
        s.theme = "mono".into();
        assert!(!s.save_now());
        assert_eq!(s.save_tracked().recv_timeout(timeout), Ok(false));
        s.save();
        assert_eq!(Settings::load().theme, "neon");
    }

    /// This PC's own Pixo 2 settings, when there are some: read whole, and written back with nothing lost.
    #[test]
    fn reads_this_pcs_pixo2_settings() {
        let Ok(text) = fs::read(crate::paths::legacy_data_dir().join(FILE)) else { return };
        let settings = parse(&text).expect("Pixo 2's settings.json parses");
        let theirs: Value = serde_json::from_slice(text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text)).unwrap();
        let ours = serde_json::to_value(&settings).unwrap();
        let same = |a: &Value, b: &Value| a == b || matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if x == y);
        let mut unknown = Vec::new();
        for (name, value) in theirs.as_object().unwrap() {
            match ours.get(name) {
                // (the upgrades: the old neon names)
                Some(_) if name == "Theme" || name == "Neon" => {}
                Some(kept) if name == "HiddenPages" => {
                    let mut expected = value.as_array().unwrap().clone();
                    if !expected.contains(&json!(AUDIO_PAGE_ID)) {
                        expected.push(json!(AUDIO_PAGE_ID));
                    }
                    assert_eq!(kept, &Value::Array(expected));
                }
                Some(kept) => assert!(same(kept, value), "{name} changed on the way through"),
                None => unknown.push(name.as_str()),
            }
        }
        unknown.retain(|name| *name != "Cyberpunk");
        assert!(unknown.is_empty(), "settings in the file that Pixo 3 doesn't know: {unknown:?}");
    }
}
